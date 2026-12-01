use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;

use crate::assets::exd_fast::{ExhLang, detect_available_languages, read_sheet_rows};
use crate::assets::{FastSqPack, SqPackReaderPool};
use crate::catalog::employment_npc::{EmploymentNpcRaceOption, load_employment_npc_catalog};
use crate::catalog::item_reader::{RawItemRow, read_housing_items_parallel};
use crate::catalog::search::{
    extract_hangul_chosung, fold_text, infer_furniture_sub_tags_for_langs, sort_stains,
};
use crate::catalog::sgb_scan::{SgbLightFlags, scan_furniture_sgbs_parallel};
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{
    AquariumFishCatalogEntry, AquariumTrimEntry, DistrictDefaultPreset, FixtureEntry,
    FixtureSlotKind, FurnitureEntry, HousingPileLimitRow, MaterialChoiceEntry, PlacementCategory,
    RenovationEntry, SgbSwitchSpec, SpecialBehavior, StainEntry, SwitchPolarity,
    renovation_row_size,
};
use crate::catalog::{HousingCatalog, select_alias_language, select_default_language};
use crate::housing_scene::ids::{HouseSize, ZoneScope};

const CUSTOM_TALK_INTERACTIVE_SWITCH: u32 = 721_037;

struct RawFurnitureRow {
    catalog_id: u16,
    model_key: u16,
    category: u8,
    usage_type: u8,
    usage_param: u32,
    /// `HousingFurniture` column 5 (row offset `0x11`): serves as both Aquarium tier (`1..=4`)
    /// when `usage_type == 13` and `HousingPileLimit` row ID (`0..=5`) in retail 7.58.
    pile_limit_id: u8,
    custom_talk: u32,
    item_id: u32,
    destroy_on_removal: bool,
    allow_storeroom: bool,
}

struct RawYardRow {
    catalog_id: u16,
    model_key: u16,
    category: u8,
    usage_type: u8,
    usage_param: u32,
    custom_talk: u32,
    item_id: u32,
    destroy_on_removal: bool,
    allow_storeroom: bool,
}

struct RawInteriorFixture {
    row_id: u32,
    category: u8,
}

struct RawExteriorFixture {
    row_id: u32,
    category: u8,
    housing_size: u8,
}

struct RawUnitedExterior {
    row_id: u32,
    plot_size: u8,
    part_ids: [u32; 8],
}

struct RawPreset {
    preset_id: u32,
    place_name_id: u16,
    housing_size: u8,
    exterior_items: [u32; 4],
    interior_items: [u32; 10],
}

struct RawAquariumFish {
    fish_id: u32,
    water_kind: u8,
    size: u8,
    item_id: u32,
    model_key: u16,
}

struct RawVaseFlower {
    row_id: u16,
    sub_id: u16,
    flower_kind: u8,
    color_idx: u8,
    item_id: u32,
}

pub struct RawStain {
    pub id: u8,
    pub color: u32,
    pub shade: u8,
    pub sub_order: u8,
    pub item_id: u32,
    pub name: String,
    pub is_metallic: bool,
    pub is_housing_applicable: bool,
}

struct RawSheets {
    furniture: Vec<RawFurnitureRow>,
    yard_objects: Vec<RawYardRow>,
    interior_fixtures: Vec<RawInteriorFixture>,
    exterior_fixtures: Vec<RawExteriorFixture>,
    united_exteriors: Vec<RawUnitedExterior>,
    presets: Vec<RawPreset>,
    aquarium_fish: Vec<RawAquariumFish>,
    aquarium_waters: Vec<(u8, String)>,
    vase_ranges: HashMap<u8, (u16, u16)>,
    vase_flowers: Vec<RawVaseFlower>,
    picture_images: HashMap<u32, u32>,
    renovations: Vec<RenovationEntry>,
    stains: Vec<RawStain>,
    alias_stain_names: HashMap<u8, String>,
    pile_limits: Vec<HousingPileLimitRow>,
    employment_npc_lists: HashMap<u32, Vec<EmploymentNpcRaceOption>>,
}

struct ItemLookup<'a> {
    primary: &'a HashMap<u32, RawItemRow>,
    alias: Option<&'a HashMap<u32, RawItemRow>>,
    active_lang: ExhLang,
    alias_lang: Option<ExhLang>,
}

impl<'a> ItemLookup<'a> {
    fn alias_name(&self, item_id: u32) -> String {
        self.alias
            .and_then(|map| map.get(&item_id))
            .map(|row| row.name.trim().to_owned())
            .unwrap_or_default()
    }
}

struct ExtraLangSource<'a> {
    fast: &'a Arc<FastSqPack>,
    langs: Vec<ExhLang>,
}

struct LangSources<'a> {
    primary: &'a Arc<FastSqPack>,
    primary_langs: Vec<ExhLang>,
    primary_fallback: ExhLang,
    extras: Vec<ExtraLangSource<'a>>,
    merged_langs: Vec<ExhLang>,
}

impl<'a> LangSources<'a> {
    fn discover(primary: &'a Arc<FastSqPack>, extra_packs: &'a [Arc<FastSqPack>]) -> Self {
        let mut pool = primary.new_reader_pool();
        let primary_langs = detect_available_languages(primary, &mut pool);
        let primary_fallback = if primary_langs.contains(&ExhLang::En) {
            ExhLang::En
        } else {
            primary_langs.first().copied().unwrap_or(ExhLang::None)
        };
        let mut extras = Vec::with_capacity(extra_packs.len());
        let mut per_extra_langs = Vec::with_capacity(extra_packs.len());
        for ext in extra_packs {
            let mut ext_pool = ext.new_reader_pool();
            let langs = detect_available_languages(ext, &mut ext_pool);
            per_extra_langs.push(langs.clone());
            extras.push(ExtraLangSource { fast: ext, langs });
        }
        let merged_langs = merge_available_languages(&primary_langs, &per_extra_langs);
        Self {
            primary,
            primary_langs,
            primary_fallback,
            extras,
            merged_langs,
        }
    }

    fn source_for(&self, lang: ExhLang) -> Option<&'a Arc<FastSqPack>> {
        if self.primary_langs.contains(&lang) {
            return Some(self.primary);
        }
        self.extras
            .iter()
            .find(|ext| ext.langs.contains(&lang))
            .map(|ext| ext.fast)
    }

    fn uses_primary(&self, lang: ExhLang) -> bool {
        self.primary_langs.is_empty() || self.primary_langs.contains(&lang)
    }
}

/// Merges primary and extra client languages in canonical display order without duplicates.
pub fn merge_available_languages(primary: &[ExhLang], extras: &[Vec<ExhLang>]) -> Vec<ExhLang> {
    const ORDER: [ExhLang; 7] = [
        ExhLang::Ja,
        ExhLang::En,
        ExhLang::De,
        ExhLang::Fr,
        ExhLang::Ko,
        ExhLang::Chs,
        ExhLang::Tc,
    ];
    ORDER
        .into_iter()
        .filter(|lang| primary.contains(lang) || extras.iter().any(|list| list.contains(lang)))
        .collect()
}

/// Overlays non-empty localized item names/descriptions onto primary structural item rows.
pub fn overlay_item_names(
    base: &mut HashMap<u32, RawItemRow>,
    localized: &HashMap<u32, RawItemRow>,
) {
    for (id, loc) in localized {
        if let Some(target) = base.get_mut(id) {
            let name = loc.name.trim();
            if !name.is_empty() {
                target.name = name.to_owned();
            }
            let desc = loc.description.trim();
            if !desc.is_empty() {
                target.description = desc.to_owned();
            }
        }
    }
}

/// Overlays non-empty localized stain names onto primary stain rows by stain ID.
pub fn overlay_stain_names(base: &mut [RawStain], localized: &HashMap<u8, String>) {
    for row in base {
        if let Some(name) = localized.get(&row.id)
            && !name.trim().is_empty()
        {
            row.name = name.trim().to_owned();
        }
    }
}

pub(crate) fn build_catalog_from_sqpack(
    fast: &Arc<FastSqPack>,
    requested_lang: Option<ExhLang>,
) -> Result<HousingCatalog> {
    build_catalog_from_sqpack_with_extras(fast, &[], requested_lang)
}

pub(crate) fn build_catalog_from_sqpack_with_extras(
    fast: &Arc<FastSqPack>,
    extras: &[Arc<FastSqPack>],
    requested_lang: Option<ExhLang>,
) -> Result<HousingCatalog> {
    let sources = LangSources::discover(fast, extras);
    let available_langs = sources.merged_langs.clone();
    let active_lang = match requested_lang {
        Some(lang) if available_langs.is_empty() || available_langs.contains(&lang) => lang,
        _ => select_default_language(&available_langs),
    };
    let alias_lang = select_alias_language(active_lang, &available_langs);

    let mut pool = fast.new_reader_pool();
    let raw = read_raw_sheets(&sources, &mut pool, active_lang, alias_lang)?;
    let explicit_ids = collect_explicit_item_ids(&raw);

    let primary_text_lang = if sources.uses_primary(active_lang) {
        active_lang
    } else {
        sources.primary_fallback
    };
    let mut primary_items = read_housing_items_parallel(fast, primary_text_lang, &explicit_ids)?;
    if !sources.uses_primary(active_lang)
        && let Some(ext_fast) = sources.source_for(active_lang)
        && let Ok(ext_items) = read_housing_items_parallel(ext_fast, active_lang, &explicit_ids)
    {
        overlay_item_names(&mut primary_items, &ext_items);
    }

    let alias_items = alias_lang.and_then(|lang| {
        let src = sources.source_for(lang).unwrap_or(fast);
        read_housing_items_parallel(src, lang, &explicit_ids).ok()
    });

    let lookup = ItemLookup {
        primary: &primary_items,
        alias: alias_items.as_ref(),
        active_lang,
        alias_lang,
    };

    let sgb_targets: Vec<(ZoneScope, u16)> = raw
        .furniture
        .iter()
        .map(|row| (ZoneScope::Interior, row.model_key))
        .chain(
            raw.yard_objects
                .iter()
                .map(|row| (ZoneScope::Exterior, row.model_key)),
        )
        .collect();
    let sgb_flags = scan_furniture_sgbs_parallel(fast, &sgb_targets);

    let furniture = build_furniture_entries(&raw.furniture, &raw.yard_objects, &lookup, &sgb_flags);
    let mut furniture_index = HashMap::with_capacity(furniture.len());
    for (idx, entry) in furniture.iter().enumerate() {
        furniture_index.insert((entry.domain, entry.catalog_id), idx);
    }

    let fixtures = build_fixture_entries(
        &raw.interior_fixtures,
        &raw.exterior_fixtures,
        &raw.united_exteriors,
        &lookup,
    );

    let (stains, stain_index) =
        build_stains(&raw.stains, &raw.alias_stain_names, active_lang, alias_lang);
    let aquarium_fish = build_aquarium_fish(&raw.aquarium_fish, &lookup);
    let aquarium_trims = build_aquarium_trims(&lookup);
    let material_choices = build_material_choices(&raw.vase_flowers, &raw.picture_images, &lookup);
    let presets = build_presets(&raw.presets, &primary_items);

    Ok(HousingCatalog {
        active_lang,
        alias_lang,
        available_langs,
        furniture,
        fixtures,
        stains,
        aquarium_fish,
        aquarium_waters: raw.aquarium_waters,
        aquarium_trims,
        material_choices,
        renovations: raw.renovations,
        presets,
        pile_limits: raw.pile_limits,
        employment_npc_lists: raw.employment_npc_lists,
        furniture_index,
        stain_index,
        vase_ranges: raw.vase_ranges,
    })
}

fn read_raw_sheets(
    sources: &LangSources<'_>,
    pool: &mut SqPackReaderPool,
    active_lang: ExhLang,
    alias_lang: Option<ExhLang>,
) -> Result<RawSheets> {
    let fast = sources.primary;
    let primary_text_lang = if sources.uses_primary(active_lang) {
        active_lang
    } else {
        sources.primary_fallback
    };
    let ext_source = (!sources.uses_primary(active_lang))
        .then(|| sources.source_for(active_lang))
        .flatten();
    let furniture = read_furniture_sheet(fast, pool)?;
    let yard_objects = read_yard_sheet(fast, pool)?;
    let interior_fixtures = read_interior_fixtures_sheet(fast, pool)?;
    let exterior_fixtures = read_exterior_fixtures_sheet(fast, pool)?;
    let united_exteriors = read_united_exteriors_sheet(fast, pool)?;
    let presets = read_presets_sheet(fast, pool, primary_text_lang)?;
    let aquarium_fish = read_aquarium_fish_sheet(fast, pool)?;
    let aquarium_waters =
        read_aquarium_waters_with_extra(fast, pool, ext_source, primary_text_lang, active_lang)?;
    let vase_ranges = read_vase_sheet(fast, pool)?;
    let vase_flowers = read_vase_flower_sheet(fast, pool)?;
    let picture_images = read_picture_sheet(fast, pool)?;
    let renovations =
        read_renovation_with_extra(fast, pool, ext_source, primary_text_lang, active_lang)?;
    let (stains, alias_stain_names) = read_stain_sheets_with_extra(
        sources,
        pool,
        ext_source,
        primary_text_lang,
        active_lang,
        alias_lang,
    )?;
    let pile_limits = read_pile_limit_sheet(fast, pool)?;
    let employment_npc_lists =
        load_employment_npc_catalog(fast, pool, ext_source, primary_text_lang, active_lang)
            .unwrap_or_default();

    Ok(RawSheets {
        furniture,
        yard_objects,
        interior_fixtures,
        exterior_fixtures,
        united_exteriors,
        presets,
        aquarium_fish,
        aquarium_waters,
        vase_ranges,
        vase_flowers,
        picture_images,
        renovations,
        stains,
        alias_stain_names,
        pile_limits,
        employment_npc_lists,
    })
}

fn read_furniture_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawFurnitureRow>> {
    let mut rows = Vec::with_capacity(1800);
    read_sheet_rows(
        fast,
        pool,
        "HousingFurniture",
        ExhLang::None,
        |row_id, r| {
            let model_key = r.u16(0);
            let item_id = r.u32(7);
            if model_key == 0 || item_id == 0 {
                return;
            }
            rows.push(RawFurnitureRow {
                catalog_id: (row_id & 0xFFFF) as u16,
                model_key,
                category: r.u8(1),
                usage_type: r.u8(2),
                usage_param: r.u32(3),
                pile_limit_id: r.u8(5),
                custom_talk: r.u32(6),
                item_id,
                destroy_on_removal: r.bool_flag(8),
                allow_storeroom: r.bool_flag(13),
            });
        },
    )?;
    Ok(rows)
}

fn read_yard_sheet(fast: &FastSqPack, pool: &mut SqPackReaderPool) -> Result<Vec<RawYardRow>> {
    let mut rows = Vec::with_capacity(400);
    read_sheet_rows(
        fast,
        pool,
        "HousingYardObject",
        ExhLang::None,
        |row_id, r| {
            let model_key = r.u16(0);
            let item_id = r.u32(6);
            if model_key == 0 || item_id == 0 {
                return;
            }
            rows.push(RawYardRow {
                catalog_id: (row_id & 0xFFFF) as u16,
                model_key,
                category: r.u8(1),
                usage_type: r.u8(2),
                usage_param: r.u32(3),
                custom_talk: r.u32(5),
                item_id,
                destroy_on_removal: r.bool_flag(7),
                allow_storeroom: r.bool_flag(12),
            });
        },
    )?;
    Ok(rows)
}

fn read_interior_fixtures_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawInteriorFixture>> {
    let mut rows = Vec::with_capacity(192);
    read_sheet_rows(fast, pool, "HousingInterior", ExhLang::None, |row_id, r| {
        let model_key = r.u8(0);
        let category = r.u8(1);
        if model_key > 0 && matches!(category, 9..=11) {
            rows.push(RawInteriorFixture { row_id, category });
        }
    })?;
    Ok(rows)
}

fn read_exterior_fixtures_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawExteriorFixture>> {
    let mut rows = Vec::with_capacity(512);
    read_sheet_rows(fast, pool, "HousingExterior", ExhLang::None, |row_id, r| {
        let model = r.u8(0);
        let category = r.u8(1);
        if !matches!(category, 1..=8) {
            return;
        }
        let place_name = r.u16(2);
        let housing_size = r.u8(3);
        let model_path = r.string(4);
        let is_valid_procedural = model > 0
            && matches!(place_name, 20 | 22 | 23 | 24 | 2402 | 25 | 3712)
            && matches!(housing_size, 0 | 1 | 2 | 254);
        if !model_path.is_empty() || is_valid_procedural {
            rows.push(RawExteriorFixture {
                row_id,
                category,
                housing_size,
            });
        }
    })?;
    Ok(rows)
}

fn read_united_exteriors_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawUnitedExterior>> {
    let mut rows = Vec::with_capacity(64);
    read_sheet_rows(
        fast,
        pool,
        "HousingUnitedExterior",
        ExhLang::None,
        |row_id, r| {
            let plot_size = r.u8(0);
            let mut part_ids = [0u32; 8];
            for (idx, slot) in part_ids.iter_mut().enumerate() {
                *slot = r.u32(idx + 1);
            }
            if part_ids.iter().any(|&id| id > 0) {
                rows.push(RawUnitedExterior {
                    row_id,
                    plot_size,
                    part_ids,
                });
            }
        },
    )?;
    rows.sort_by_key(|u| u.row_id);
    Ok(rows)
}

fn read_presets_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    active_lang: ExhLang,
) -> Result<Vec<RawPreset>> {
    let mut rows = Vec::with_capacity(64);
    read_sheet_rows(fast, pool, "HousingPreset", active_lang, |row_id, r| {
        let place_name_id = r.u16(8);
        let housing_size = r.u8(9);
        let mut exterior_items = [0u32; 4];
        for (i, slot) in exterior_items.iter_mut().enumerate() {
            *slot = r.u32(10 + i);
        }
        let mut interior_items = [0u32; 10];
        for (i, slot) in interior_items.iter_mut().enumerate() {
            *slot = r.u32(14 + i);
        }
        if place_name_id > 0
            || exterior_items.iter().any(|&id| id > 0)
            || interior_items.iter().any(|&id| id > 0)
        {
            rows.push(RawPreset {
                preset_id: row_id,
                place_name_id,
                housing_size,
                exterior_items,
                interior_items,
            });
        }
    })?;
    rows.sort_by_key(|p| p.preset_id);
    Ok(rows)
}

fn read_aquarium_fish_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawAquariumFish>> {
    let mut rows = Vec::with_capacity(270);
    read_sheet_rows(fast, pool, "AquariumFish", ExhLang::None, |row_id, r| {
        let water_kind = r.u8(0);
        let size = r.u8(1);
        let item_id = r.u32(2);
        let model_key = r.u16(3);
        if model_key > 0 && size > 0 && item_id > 0 {
            rows.push(RawAquariumFish {
                fish_id: row_id,
                water_kind,
                size,
                item_id,
                model_key,
            });
        }
    })?;
    Ok(rows)
}

fn read_aquarium_waters_with_extra(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    ext_source: Option<&Arc<FastSqPack>>,
    primary_lang: ExhLang,
    active_lang: ExhLang,
) -> Result<Vec<(u8, String)>> {
    let mut rows = read_aquarium_waters_sheet(fast, pool, primary_lang)?;
    if let Some(ext) = ext_source {
        let mut ext_pool = ext.new_reader_pool();
        if let Ok(ext_rows) = read_aquarium_waters_sheet(ext, &mut ext_pool, active_lang) {
            let ext_map: HashMap<u8, String> = ext_rows.into_iter().collect();
            for (id, name) in &mut rows {
                if let Some(ext_name) = ext_map.get(id)
                    && !ext_name.is_empty()
                {
                    *name = ext_name.clone();
                }
            }
        }
    }
    Ok(rows)
}

fn read_aquarium_waters_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    active_lang: ExhLang,
) -> Result<Vec<(u8, String)>> {
    let mut rows = Vec::with_capacity(4);
    read_sheet_rows(fast, pool, "AquariumWater", active_lang, |row_id, r| {
        let Ok(id) = u8::try_from(row_id) else {
            return;
        };
        let name = r.string(1).trim().to_owned();
        if id > 0 && !name.is_empty() {
            rows.push((id, name));
        }
    })?;
    rows.sort_by_key(|&(id, _)| id);
    Ok(rows)
}

fn read_vase_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<HashMap<u8, (u16, u16)>> {
    let mut ranges = HashMap::with_capacity(8);
    read_sheet_rows(fast, pool, "Vase", ExhLang::None, |row_id, r| {
        let Ok(kind) = u8::try_from(row_id) else {
            return;
        };
        let Ok(start) = u16::try_from(r.u32(0)) else {
            return;
        };
        let Ok(end) = u16::try_from(r.u32(1)) else {
            return;
        };
        if kind > 0 && end > 0 && end >= start {
            ranges.insert(kind, (start, end));
        }
    })?;
    Ok(ranges)
}

fn read_vase_flower_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<RawVaseFlower>> {
    let mut rows = Vec::with_capacity(2500);
    read_sheet_rows(fast, pool, "VaseFlower", ExhLang::None, |row_id, r| {
        let Ok(id) = u16::try_from(row_id) else {
            return;
        };
        let sub_id = r.u16(0);
        let item_id = r.u32(3);
        if id > 0 && sub_id > 0 && item_id > 0 {
            rows.push(RawVaseFlower {
                row_id: id,
                sub_id,
                flower_kind: r.u8(1),
                color_idx: r.u8(2),
                item_id,
            });
        }
    })?;
    Ok(rows)
}

fn read_picture_sheet(fast: &FastSqPack, pool: &mut SqPackReaderPool) -> Result<HashMap<u32, u32>> {
    let mut images = HashMap::with_capacity(400);
    read_sheet_rows(fast, pool, "Picture", ExhLang::None, |row_id, r| {
        if row_id == 0 {
            return;
        }
        let img = r.i32(0);
        if let Ok(icon_id) = u32::try_from(img)
            && icon_id > 0
        {
            images.insert(row_id, icon_id);
        }
    })?;
    Ok(images)
}

fn renovation_size_from_bg(bg: &str) -> Option<HouseSize> {
    let trimmed = bg.trim_end_matches('/');
    let level_seg = trimmed.rsplit('/').next()?;
    if level_seg.ends_with("i1") {
        Some(HouseSize::Small)
    } else if level_seg.ends_with("i2") {
        Some(HouseSize::Medium)
    } else if level_seg.ends_with("i3") {
        Some(HouseSize::Large)
    } else {
        None
    }
}

fn read_renovation_with_extra(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    ext_source: Option<&Arc<FastSqPack>>,
    primary_lang: ExhLang,
    active_lang: ExhLang,
) -> Result<Vec<RenovationEntry>> {
    let mut rows = read_renovation_sheet(fast, pool, primary_lang)?;
    if let Some(ext) = ext_source {
        let mut ext_pool = ext.new_reader_pool();
        let mut ext_text: HashMap<u16, (String, String)> = HashMap::new();
        if read_sheet_rows(
            ext,
            &mut ext_pool,
            "HousingRenovation",
            active_lang,
            |id, r| {
                if let Ok(rid) = u16::try_from(id) {
                    ext_text.insert(
                        rid,
                        (r.string(2).trim().to_owned(), r.string(3).trim().to_owned()),
                    );
                }
            },
        )
        .is_ok()
        {
            for entry in &mut rows {
                if let Some((name, desc)) = ext_text.get(&entry.row_id) {
                    if !name.is_empty() {
                        entry.name = name.clone();
                    }
                    if !desc.is_empty() {
                        entry.description = desc.clone();
                    }
                }
            }
        }
    }
    Ok(rows)
}

fn read_renovation_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    active_lang: ExhLang,
) -> Result<Vec<RenovationEntry>> {
    let mut territory_sizes: HashMap<u16, HouseSize> = HashMap::new();
    let _ = read_sheet_rows(fast, pool, "TerritoryType", ExhLang::None, |row_id, r| {
        if let Ok(tid) = u16::try_from(row_id)
            && let Some(sz) = renovation_size_from_bg(&r.string(1))
        {
            territory_sizes.insert(tid, sz);
        }
    });

    let mut rows = Vec::with_capacity(24);
    read_sheet_rows(fast, pool, "HousingRenovation", active_lang, |row_id, r| {
        let Ok(id) = u16::try_from(row_id) else {
            return;
        };
        let territory_id = r.u16(0);
        let name = r.string(2).trim().to_owned();
        if id == 0 || territory_id == 0 || name.is_empty() {
            return;
        }
        let icon_id = u32::try_from(r.i32(1)).unwrap_or(0);
        let description = r.string(3).trim().to_owned();
        let house_size = territory_sizes
            .get(&territory_id)
            .copied()
            .or_else(|| renovation_row_size(id));
        rows.push(RenovationEntry {
            row_id: id,
            territory_id,
            house_size,
            icon_id,
            name,
            description,
        });
    })?;
    rows.sort_by_key(|e| e.row_id);
    Ok(rows)
}

fn read_stain_sheets_with_extra(
    sources: &LangSources<'_>,
    pool: &mut SqPackReaderPool,
    ext_source: Option<&Arc<FastSqPack>>,
    primary_lang: ExhLang,
    active_lang: ExhLang,
    alias_lang: Option<ExhLang>,
) -> Result<(Vec<RawStain>, HashMap<u8, String>)> {
    let fast = sources.primary;
    let mut primary = Vec::with_capacity(130);
    read_sheet_rows(fast, pool, "Stain", primary_lang, |row_id, r| {
        let Ok(id) = u8::try_from(row_id) else {
            return;
        };
        primary.push(RawStain {
            id,
            color: r.u32(0),
            shade: r.u8(1),
            sub_order: r.u8(2),
            item_id: r.u32(3),
            name: r.string(6).trim().to_owned(),
            is_metallic: r.bool_flag(7),
            is_housing_applicable: r.bool_flag(8),
        });
    })?;

    if let Some(ext) = ext_source {
        let mut ext_pool = ext.new_reader_pool();
        let mut ext_names = HashMap::new();
        if read_sheet_rows(ext, &mut ext_pool, "Stain", active_lang, |row_id, r| {
            if let Ok(id) = u8::try_from(row_id) {
                let name = r.string(6).trim().to_owned();
                if !name.is_empty() {
                    ext_names.insert(id, name);
                }
            }
        })
        .is_ok()
        {
            overlay_stain_names(&mut primary, &ext_names);
        }
    }

    let mut alias_names = HashMap::new();
    if let Some(lang) = alias_lang {
        let alias_fast = sources.source_for(lang).unwrap_or(fast);
        let mut alias_pool = alias_fast.new_reader_pool();
        let _ = read_sheet_rows(alias_fast, &mut alias_pool, "Stain", lang, |row_id, r| {
            if let Ok(id) = u8::try_from(row_id) {
                let name = r.string(6).trim().to_owned();
                if !name.is_empty() {
                    alias_names.insert(id, name);
                }
            }
        });
    }
    Ok((primary, alias_names))
}

fn read_pile_limit_sheet(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<Vec<HousingPileLimitRow>> {
    let mut rows = Vec::with_capacity(8);
    let Ok(_) = read_sheet_rows(
        fast,
        pool,
        "HousingPileLimit",
        ExhLang::None,
        |row_id, r| {
            let Ok(id) = u8::try_from(row_id) else {
                return;
            };
            rows.push(HousingPileLimitRow {
                id,
                width_cm: r.u16(0),
                depth_cm: r.u16(1),
                height_cm: r.u16(2),
                compat: [
                    r.bool_flag(3),
                    r.bool_flag(4),
                    r.bool_flag(5),
                    r.bool_flag(6),
                    r.bool_flag(7),
                ],
            });
        },
    ) else {
        return Ok(rows);
    };
    rows.sort_by_key(|row| row.id);
    Ok(rows)
}

fn collect_explicit_item_ids(raw: &RawSheets) -> HashSet<u32> {
    let mut ids = HashSet::with_capacity(6000);
    for f in &raw.furniture {
        ids.insert(f.item_id);
    }
    for y in &raw.yard_objects {
        ids.insert(y.item_id);
    }
    for fish in &raw.aquarium_fish {
        ids.insert(fish.item_id);
    }
    for vf in &raw.vase_flowers {
        ids.insert(vf.item_id);
    }
    for preset in &raw.presets {
        for &id in preset
            .exterior_items
            .iter()
            .chain(preset.interior_items.iter())
        {
            if id > 0 {
                ids.insert(id);
            }
        }
    }
    ids
}

fn classify_indoor_special(raw: &RawFurnitureRow) -> SpecialBehavior {
    match raw.usage_type {
        3 => SpecialBehavior::NpcPermit {
            npc_list_id: raw.usage_param,
        },
        4 => SpecialBehavior::CraftingFacility {
            class_param: raw.usage_param,
        },
        7 => SpecialBehavior::Food,
        8 => SpecialBehavior::AetherialWheel {
            grade: raw.usage_param as u8,
        },
        9 => SpecialBehavior::TripleTriad,
        10 => SpecialBehavior::Orchestrion,
        11 => SpecialBehavior::Flowerpot,
        12 => SpecialBehavior::MaterialSlot {
            vase_kind: raw.usage_param as u8,
        },
        13 => SpecialBehavior::Aquarium {
            tier: if raw.pile_limit_id > 0 {
                raw.pile_limit_id
            } else {
                raw.usage_param as u8
            },
        },
        14 => SpecialBehavior::MessageBook,
        15 => SpecialBehavior::Mannequin,
        0 if raw.custom_talk == CUSTOM_TALK_INTERACTIVE_SWITCH => {
            SpecialBehavior::InteractiveSwitch
        }
        _ => SpecialBehavior::None,
    }
}

fn classify_yard_special(raw: &RawYardRow) -> SpecialBehavior {
    match raw.usage_type {
        2 => SpecialBehavior::GardenPatch,
        5 => SpecialBehavior::ChocoboStable,
        14 => SpecialBehavior::MessageBook,
        16 => SpecialBehavior::StrikingDummy {
            training_doll_id: raw.usage_param,
        },
        0 if raw.custom_talk == CUSTOM_TALK_INTERACTIVE_SWITCH => {
            SpecialBehavior::InteractiveSwitch
        }
        _ => SpecialBehavior::None,
    }
}

struct RawFurnitureSpec {
    domain: ZoneScope,
    catalog_id: u16,
    item_id: u32,
    model_key: u16,
    category: PlacementCategory,
    special: SpecialBehavior,
    pile_limit_id: u8,
    destroy_on_removal: bool,
    allow_storeroom: bool,
}

fn is_door_furniture_name(name: &str, lang: ExhLang) -> bool {
    if lang != ExhLang::En {
        return false;
    }
    let lc = name.trim().to_ascii_lowercase();
    lc.ends_with(" door") || lc.ends_with(" gate")
}

fn refine_door_switch_polarity(
    spec: &RawFurnitureSpec,
    name: &str,
    active_lang: ExhLang,
    alias_name: &str,
    alias_lang: Option<ExhLang>,
    mut sw: SgbSwitchSpec,
) -> SgbSwitchSpec {
    if sw.alt_count != 1 || sw.polarity != SwitchPolarity::Toggle {
        return sw;
    }
    let is_retail_timeline_door = matches!(
        (spec.domain, spec.model_key),
        (ZoneScope::Interior, 974 | 1143)
    );
    let is_en_door = is_door_furniture_name(name, active_lang)
        || alias_lang.is_some_and(|lang| is_door_furniture_name(alias_name, lang));
    if is_retail_timeline_door || is_en_door {
        sw.polarity = SwitchPolarity::ClosedToOpen;
    }
    sw
}

fn build_single_furniture_entry(
    spec: RawFurnitureSpec,
    lookup: &ItemLookup<'_>,
    sgb_flags: &HashMap<(ZoneScope, u16), SgbLightFlags>,
) -> Option<FurnitureEntry> {
    let item = lookup.primary.get(&spec.item_id)?;
    let name = item.name.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let alias_name = lookup.alias_name(spec.item_id);
    let flags = sgb_flags
        .get(&(spec.domain, spec.model_key))
        .copied()
        .unwrap_or_default();
    let sgb_switch = refine_door_switch_polarity(
        &spec,
        &name,
        lookup.active_lang,
        &alias_name,
        lookup.alias_lang,
        flags.sgb_switch,
    );
    let sub_tags = infer_furniture_sub_tags_for_langs(
        &name,
        lookup.active_lang,
        &alias_name,
        lookup.alias_lang,
        spec.special,
    );
    let role_mask = classify_furniture_roles(&RoleClassifyInput {
        domain: spec.domain,
        catalog_id: spec.catalog_id,
        category: spec.category,
        special: spec.special,
        has_sgb_light: flags.has_sgb_light,
        has_lightshaft: flags.has_lightshaft,
        name: &name,
        name_lang: lookup.active_lang,
        alias_name: &alias_name,
        alias_lang: lookup.alias_lang,
    });
    let name_folded = fold_text(&name);
    let alias_folded = fold_text(&alias_name);
    let chosung = extract_hangul_chosung(&name);
    Some(FurnitureEntry {
        domain: spec.domain,
        catalog_id: spec.catalog_id,
        item_id: spec.item_id,
        model_key: spec.model_key,
        category: spec.category,
        sub_tags,
        role_mask,
        has_sgb_light: flags.has_sgb_light,
        has_lightshaft: flags.has_lightshaft,
        has_vfx: flags.has_vfx,
        sgb_switch,
        special: spec.special,
        pile_limit_id: spec.pile_limit_id,
        dye_count: item.dye_count,
        destroy_on_removal: spec.destroy_on_removal,
        allow_storeroom: spec.allow_storeroom,
        icon_id: item.icon_id,
        sort_key: item.subcategory_sort,
        name,
        description: item.description.trim().to_owned(),
        alias_name,
        name_folded,
        alias_folded,
        chosung,
    })
}

fn build_furniture_entries(
    indoor: &[RawFurnitureRow],
    yard: &[RawYardRow],
    lookup: &ItemLookup<'_>,
    sgb_flags: &HashMap<(ZoneScope, u16), SgbLightFlags>,
) -> Vec<FurnitureEntry> {
    let mut entries = Vec::with_capacity(indoor.len() + yard.len());

    for raw in indoor {
        let spec = RawFurnitureSpec {
            domain: ZoneScope::Interior,
            catalog_id: raw.catalog_id,
            item_id: raw.item_id,
            model_key: raw.model_key,
            category: PlacementCategory::from_housing_item_category(raw.category)
                .unwrap_or(PlacementCategory::Floor),
            special: classify_indoor_special(raw),
            pile_limit_id: raw.pile_limit_id,
            destroy_on_removal: raw.destroy_on_removal,
            allow_storeroom: raw.allow_storeroom,
        };
        if let Some(entry) = build_single_furniture_entry(spec, lookup, sgb_flags) {
            entries.push(entry);
        }
    }

    for raw in yard {
        let spec = RawFurnitureSpec {
            domain: ZoneScope::Exterior,
            catalog_id: raw.catalog_id,
            item_id: raw.item_id,
            model_key: raw.model_key,
            category: PlacementCategory::from_housing_item_category(raw.category)
                .unwrap_or(PlacementCategory::OutdoorFurnishing),
            special: classify_yard_special(raw),
            pile_limit_id: 0,
            destroy_on_removal: raw.destroy_on_removal,
            allow_storeroom: raw.allow_storeroom,
        };
        if let Some(entry) = build_single_furniture_entry(spec, lookup, sgb_flags) {
            entries.push(entry);
        }
    }

    entries.sort_by_key(|e| (domain_order(e.domain), e.sort_key, e.catalog_id));
    entries
}

fn build_fixture_entries(
    interior: &[RawInteriorFixture],
    exterior: &[RawExteriorFixture],
    united: &[RawUnitedExterior],
    lookup: &ItemLookup<'_>,
) -> Vec<FixtureEntry> {
    let mut interior_items: HashMap<(u8, u32), &RawItemRow> = HashMap::new();
    let mut exterior_items: HashMap<u32, &RawItemRow> = HashMap::new();
    let mut united_items: HashMap<u32, &RawItemRow> = HashMap::new();

    for item in lookup.primary.values() {
        if item.filter_group != 14 || item.additional_data == 0 || item.name.trim().is_empty() {
            continue;
        }
        if matches!(item.ui_category, 73..=75) {
            interior_items
                .entry((item.ui_category, item.additional_data))
                .and_modify(|cur| {
                    if item.id < cur.id {
                        *cur = item;
                    }
                })
                .or_insert(item);
        } else if (0x50000..=0x5FFFF).contains(&item.additional_data) {
            united_items
                .entry(item.additional_data)
                .and_modify(|cur| {
                    if item.id < cur.id {
                        *cur = item;
                    }
                })
                .or_insert(item);
        } else if matches!(item.ui_category, 65..=72) {
            // Join guard: HousingExterior row IDs have no high-word prefix and collide with
            // Orchestrion Rolls / Meals unless restricted to FilterGroup=14 & ItemUICategory 65..=72.
            exterior_items
                .entry(item.additional_data)
                .and_modify(|cur| {
                    if item.id < cur.id {
                        *cur = item;
                    }
                })
                .or_insert(item);
        }
    }

    let mut fixtures = Vec::with_capacity(interior.len() + exterior.len() + united.len() + 68);
    append_interior_fixtures(interior, &interior_items, lookup, &mut fixtures);
    append_exterior_fixtures(exterior, &exterior_items, lookup, &mut fixtures);
    append_united_fixtures(united, &united_items, lookup, &mut fixtures);

    fixtures.sort_by_key(|f| {
        (
            domain_order(f.domain),
            fixture_kind_order(f.kind),
            f.fixture_id,
        )
    });
    fixtures
}

fn append_interior_fixtures(
    interior: &[RawInteriorFixture],
    interior_items: &HashMap<(u8, u32), &RawItemRow>,
    lookup: &ItemLookup<'_>,
    out: &mut Vec<FixtureEntry>,
) {
    for raw in interior {
        let (ui_cat, kind) = match raw.category {
            9 => (73, FixtureSlotKind::InteriorWall),
            10 => (74, FixtureSlotKind::InteriorFloor),
            11 => (75, FixtureSlotKind::Chandelier),
            _ => continue,
        };
        let Some(&item) = interior_items.get(&(ui_cat, raw.row_id)) else {
            continue;
        };
        let name = item.name.trim().to_owned();
        let alias_name = lookup.alias_name(item.id);
        out.push(make_fixture_entry(
            ZoneScope::Interior,
            kind,
            raw.row_id,
            item,
            None,
            name,
            alias_name,
        ));
    }
}

fn append_exterior_fixtures(
    exterior: &[RawExteriorFixture],
    exterior_items: &HashMap<u32, &RawItemRow>,
    lookup: &ItemLookup<'_>,
    out: &mut Vec<FixtureEntry>,
) {
    for raw in exterior {
        let Some(&item) = exterior_items.get(&raw.row_id) else {
            continue;
        };
        let plot_size = (raw.housing_size <= 2).then_some(raw.housing_size);
        let name = item.name.trim().to_owned();
        let alias_name = lookup.alias_name(item.id);

        if raw.category == 3 {
            out.push(make_fixture_entry(
                ZoneScope::Interior,
                FixtureSlotKind::InteriorWindow,
                raw.row_id,
                item,
                None,
                name.clone(),
                alias_name.clone(),
            ));
        } else if raw.category == 4 {
            out.push(make_fixture_entry(
                ZoneScope::Interior,
                FixtureSlotKind::InteriorDoor,
                raw.row_id,
                item,
                None,
                name.clone(),
                alias_name.clone(),
            ));
        }

        let Some(ext_kind) = exterior_kind_from_category(raw.category) else {
            continue;
        };
        out.push(make_fixture_entry(
            ZoneScope::Exterior,
            ext_kind,
            raw.row_id,
            item,
            plot_size,
            name,
            alias_name,
        ));
    }
}

fn append_united_fixtures(
    united: &[RawUnitedExterior],
    united_items: &HashMap<u32, &RawItemRow>,
    lookup: &ItemLookup<'_>,
    out: &mut Vec<FixtureEntry>,
) {
    for raw in united {
        let Some(&item) = united_items.get(&raw.row_id) else {
            continue;
        };
        let name = item.name.trim().to_owned();
        let alias_name = lookup.alias_name(item.id);
        let plot_size = (raw.plot_size <= 2).then_some(raw.plot_size);
        let mut entry = make_fixture_entry(
            ZoneScope::Exterior,
            FixtureSlotKind::UnitedExterior,
            raw.row_id,
            item,
            plot_size,
            name,
            alias_name,
        );
        entry.united_part_ids = Some(raw.part_ids);
        out.push(entry);
    }
}

fn make_fixture_entry(
    domain: ZoneScope,
    kind: FixtureSlotKind,
    fixture_id: u32,
    item: &RawItemRow,
    plot_size: Option<u8>,
    name: String,
    alias_name: String,
) -> FixtureEntry {
    let name_folded = fold_text(&name);
    let alias_folded = fold_text(&alias_name);
    let chosung = extract_hangul_chosung(&name);
    FixtureEntry {
        domain,
        kind,
        fixture_id,
        item_id: item.id,
        plot_size,
        united_part_ids: None,
        dye_count: item.dye_count,
        icon_id: item.icon_id,
        name,
        alias_name,
        name_folded,
        alias_folded,
        chosung,
    }
}

fn exterior_kind_from_category(category: u8) -> Option<FixtureSlotKind> {
    match category {
        1 => Some(FixtureSlotKind::Roof),
        2 => Some(FixtureSlotKind::ExteriorWall),
        3 => Some(FixtureSlotKind::ExteriorWindow),
        4 => Some(FixtureSlotKind::ExteriorDoor),
        5 => Some(FixtureSlotKind::RoofDeco),
        6 => Some(FixtureSlotKind::WallDeco),
        7 => Some(FixtureSlotKind::Placard),
        8 => Some(FixtureSlotKind::Fence),
        _ => None,
    }
}

fn no_color_label(lang: ExhLang) -> &'static str {
    match lang {
        ExhLang::Ko => "염색 없음",
        ExhLang::Ja => "染色なし",
        ExhLang::De => "Ungefärbt",
        ExhLang::Fr => "Sans teinture",
        _ => "No Color",
    }
}

fn make_no_color_stain(
    raw_name: &str,
    alias_names: &HashMap<u8, String>,
    active_lang: ExhLang,
    alias_lang: Option<ExhLang>,
) -> StainEntry {
    let name = if raw_name.is_empty() {
        no_color_label(active_lang).to_owned()
    } else {
        raw_name.to_owned()
    };
    let alias_name = alias_lang
        .map(|lang| {
            alias_names
                .get(&0)
                .cloned()
                .unwrap_or_else(|| no_color_label(lang).to_owned())
        })
        .unwrap_or_default();
    let name_folded = fold_text(&name);
    let alias_folded = fold_text(&alias_name);
    let chosung = extract_hangul_chosung(&name);
    StainEntry {
        id: 0,
        shade: 0,
        sub_order: 0,
        item_id: 0,
        srgb: [255, 255, 255],
        linear_rgb: [1.0, 1.0, 1.0],
        is_metallic: false,
        is_housing_applicable: true,
        name,
        alias_name,
        name_folded,
        alias_folded,
        chosung,
    }
}

fn build_stains(
    raw_stains: &[RawStain],
    alias_names: &HashMap<u8, String>,
    active_lang: ExhLang,
    alias_lang: Option<ExhLang>,
) -> (Vec<StainEntry>, [Option<u16>; 256]) {
    let mut stains = Vec::with_capacity(112);
    let mut saw_zero = false;

    for raw in raw_stains {
        if raw.id == 0 {
            saw_zero = true;
            stains.push(make_no_color_stain(
                &raw.name,
                alias_names,
                active_lang,
                alias_lang,
            ));
            continue;
        }
        if !raw.is_housing_applicable || raw.name.is_empty() {
            continue;
        }

        let r = ((raw.color >> 16) & 0xFF) as u8;
        let g = ((raw.color >> 8) & 0xFF) as u8;
        let b = (raw.color & 0xFF) as u8;
        let rf = f32::from(r) / 255.0;
        let gf = f32::from(g) / 255.0;
        let bf = f32::from(b) / 255.0;
        let alias_name = alias_names.get(&raw.id).cloned().unwrap_or_default();
        let name_folded = fold_text(&raw.name);
        let alias_folded = fold_text(&alias_name);
        let chosung = extract_hangul_chosung(&raw.name);
        stains.push(StainEntry {
            id: raw.id,
            shade: raw.shade,
            sub_order: raw.sub_order,
            item_id: raw.item_id,
            srgb: [r, g, b],
            linear_rgb: [rf * rf, gf * gf, bf * bf],
            is_metallic: raw.is_metallic,
            is_housing_applicable: raw.is_housing_applicable,
            name: raw.name.clone(),
            alias_name,
            name_folded,
            alias_folded,
            chosung,
        });
    }

    if !saw_zero {
        stains.push(make_no_color_stain(
            "",
            alias_names,
            active_lang,
            alias_lang,
        ));
    }

    sort_stains(&mut stains);
    let mut index = [None; 256];
    for (idx, stain) in stains.iter().enumerate() {
        if let Ok(slot) = u16::try_from(idx) {
            index[usize::from(stain.id)] = Some(slot);
        }
    }
    (stains, index)
}

fn build_aquarium_fish(
    raw_fish: &[RawAquariumFish],
    lookup: &ItemLookup<'_>,
) -> Vec<AquariumFishCatalogEntry> {
    let mut out = Vec::with_capacity(raw_fish.len());
    for raw in raw_fish {
        let Some(item) = lookup.primary.get(&raw.item_id) else {
            continue;
        };
        let name = item.name.trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let alias_name = lookup.alias_name(raw.item_id);
        let name_folded = fold_text(&name);
        let alias_folded = fold_text(&alias_name);
        let chosung = extract_hangul_chosung(&name);
        out.push(AquariumFishCatalogEntry {
            fish_id: raw.fish_id,
            item_id: raw.item_id,
            water_kind: raw.water_kind,
            size: raw.size,
            model_key: raw.model_key,
            icon_id: item.icon_id,
            name,
            alias_name,
            name_folded,
            alias_folded,
            chosung,
        });
    }
    out.sort_by_key(|f| (f.water_kind, f.size, f.fish_id));
    out
}

fn build_aquarium_trims(lookup: &ItemLookup<'_>) -> Vec<AquariumTrimEntry> {
    let mut trims = Vec::with_capacity(8);
    for item in lookup.primary.values() {
        if item.filter_group != 33 || item.additional_data == 0 {
            continue;
        }
        let Ok(trim_id) = u8::try_from(item.additional_data) else {
            continue;
        };
        let name = item.name.trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let alias_name = lookup.alias_name(item.id);
        let name_folded = fold_text(&name);
        let alias_folded = fold_text(&alias_name);
        let chosung = extract_hangul_chosung(&name);
        trims.push(AquariumTrimEntry {
            trim_id,
            item_id: item.id,
            icon_id: item.icon_id,
            name,
            alias_name,
            name_folded,
            alias_folded,
            chosung,
        });
    }
    trims.sort_by_key(|t| (t.trim_id, t.item_id));
    trims
}

fn build_material_choices(
    raw_flowers: &[RawVaseFlower],
    picture_images: &HashMap<u32, u32>,
    lookup: &ItemLookup<'_>,
) -> Vec<MaterialChoiceEntry> {
    let mut choices = Vec::with_capacity(raw_flowers.len());
    for raw in raw_flowers {
        let Some(item) = lookup.primary.get(&raw.item_id) else {
            continue;
        };
        let name = item.name.trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let alias_name = lookup.alias_name(raw.item_id);
        let name_folded = fold_text(&name);
        let alias_folded = fold_text(&alias_name);
        let chosung = extract_hangul_chosung(&name);
        let preview_picture_icon_id = if item.filter_group == 34 {
            picture_images
                .get(&item.additional_data)
                .or_else(|| picture_images.get(&u32::from(raw.sub_id)))
                .copied()
        } else {
            None
        };
        choices.push(MaterialChoiceEntry {
            vase_flower_row_id: raw.row_id,
            sub_id: raw.sub_id,
            flower_kind: raw.flower_kind,
            color_idx: raw.color_idx,
            item_id: raw.item_id,
            icon_id: item.icon_id,
            preview_picture_icon_id,
            name,
            alias_name,
            name_folded,
            alias_folded,
            chosung,
        });
    }
    choices.sort_by_key(|c| c.vase_flower_row_id);
    choices
}

fn build_presets(
    raw_presets: &[RawPreset],
    items: &HashMap<u32, RawItemRow>,
) -> Vec<DistrictDefaultPreset> {
    let resolve = |item_id: u32| -> u32 {
        if item_id == 0 {
            return 0;
        }
        items.get(&item_id).map_or(0, |it| it.additional_data)
    };
    raw_presets
        .iter()
        .map(|raw| DistrictDefaultPreset {
            preset_id: raw.preset_id,
            place_name_id: raw.place_name_id,
            housing_size: raw.housing_size,
            exterior_items: raw.exterior_items,
            interior_items: raw.interior_items,
            exterior_fixtures: raw.exterior_items.map(resolve),
            interior_fixtures: raw.interior_items.map(resolve),
        })
        .collect()
}

const fn domain_order(domain: ZoneScope) -> u8 {
    match domain {
        ZoneScope::Interior => 0,
        ZoneScope::Exterior => 1,
    }
}

const fn fixture_kind_order(kind: FixtureSlotKind) -> u8 {
    match kind {
        FixtureSlotKind::InteriorWall => 0,
        FixtureSlotKind::InteriorFloor => 1,
        FixtureSlotKind::Chandelier => 2,
        FixtureSlotKind::InteriorWindow => 3,
        FixtureSlotKind::InteriorDoor => 4,
        FixtureSlotKind::Roof => 5,
        FixtureSlotKind::ExteriorWall => 6,
        FixtureSlotKind::ExteriorWindow => 7,
        FixtureSlotKind::ExteriorDoor => 8,
        FixtureSlotKind::RoofDeco => 9,
        FixtureSlotKind::WallDeco => 10,
        FixtureSlotKind::Placard => 11,
        FixtureSlotKind::Fence => 12,
        FixtureSlotKind::UnitedExterior => 13,
    }
}
