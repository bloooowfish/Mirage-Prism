use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;

use crate::assets::exd_fast::{ExhLang, read_sheet_rows};
use crate::assets::{FastSqPack, SqPackReaderPool};
use crate::catalog::employment_npc::{EmploymentNpcRaceOption, load_employment_npc_catalog};
use crate::catalog::types::{HousingPileLimitRow, RenovationEntry, renovation_row_size};
use crate::housing_scene::ids::HouseSize;

use super::lang_sources::{LangSources, overlay_stain_names};

pub(super) struct RawFurnitureRow {
    pub(super) catalog_id: u16,
    pub(super) model_key: u16,
    pub(super) category: u8,
    pub(super) usage_type: u8,
    pub(super) usage_param: u32,
    /// `HousingFurniture` column 5 (row offset `0x11`): serves as both Aquarium tier (`1..=4`)
    /// when `usage_type == 13` and `HousingPileLimit` row ID (`0..=5`) in retail 7.58.
    pub(super) pile_limit_id: u8,
    pub(super) custom_talk: u32,
    pub(super) item_id: u32,
    pub(super) destroy_on_removal: bool,
    pub(super) allow_storeroom: bool,
}

pub(super) struct RawYardRow {
    pub(super) catalog_id: u16,
    pub(super) model_key: u16,
    pub(super) category: u8,
    pub(super) usage_type: u8,
    pub(super) usage_param: u32,
    pub(super) custom_talk: u32,
    pub(super) item_id: u32,
    pub(super) destroy_on_removal: bool,
    pub(super) allow_storeroom: bool,
}

pub(super) struct RawInteriorFixture {
    pub(super) row_id: u32,
    pub(super) category: u8,
}

pub(super) struct RawExteriorFixture {
    pub(super) row_id: u32,
    pub(super) category: u8,
    pub(super) housing_size: u8,
}

pub(super) struct RawUnitedExterior {
    pub(super) row_id: u32,
    pub(super) plot_size: u8,
    pub(super) part_ids: [u32; 8],
}

pub(super) struct RawPreset {
    pub(super) preset_id: u32,
    pub(super) place_name_id: u16,
    pub(super) housing_size: u8,
    pub(super) exterior_items: [u32; 4],
    pub(super) interior_items: [u32; 10],
}

pub(super) struct RawAquariumFish {
    pub(super) fish_id: u32,
    pub(super) water_kind: u8,
    pub(super) size: u8,
    pub(super) item_id: u32,
    pub(super) model_key: u16,
}

pub(super) struct RawVaseFlower {
    pub(super) row_id: u16,
    pub(super) sub_id: u16,
    pub(super) flower_kind: u8,
    pub(super) color_idx: u8,
    pub(super) item_id: u32,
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

pub(super) struct RawSheets {
    pub(super) furniture: Vec<RawFurnitureRow>,
    pub(super) yard_objects: Vec<RawYardRow>,
    pub(super) interior_fixtures: Vec<RawInteriorFixture>,
    pub(super) exterior_fixtures: Vec<RawExteriorFixture>,
    pub(super) united_exteriors: Vec<RawUnitedExterior>,
    pub(super) presets: Vec<RawPreset>,
    pub(super) aquarium_fish: Vec<RawAquariumFish>,
    pub(super) aquarium_waters: Vec<(u8, String)>,
    pub(super) vase_ranges: HashMap<u8, (u16, u16)>,
    pub(super) vase_flowers: Vec<RawVaseFlower>,
    pub(super) picture_images: HashMap<u32, u32>,
    pub(super) renovations: Vec<RenovationEntry>,
    pub(super) stains: Vec<RawStain>,
    pub(super) alias_stain_names: HashMap<u8, String>,
    pub(super) pile_limits: Vec<HousingPileLimitRow>,
    pub(super) employment_npc_lists: HashMap<u32, Vec<EmploymentNpcRaceOption>>,
}

pub(super) fn read_raw_sheets(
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

pub(super) fn collect_explicit_item_ids(raw: &RawSheets) -> HashSet<u32> {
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
