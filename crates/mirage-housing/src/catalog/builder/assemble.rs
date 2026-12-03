use std::collections::HashMap;

use crate::assets::exd_fast::ExhLang;
use crate::catalog::item_reader::RawItemRow;
use crate::catalog::search::{
    extract_hangul_chosung, fold_text, infer_furniture_sub_tags_for_langs, sort_stains,
};
use crate::catalog::sgb_scan::SgbLightFlags;
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{
    AquariumFishCatalogEntry, AquariumTrimEntry, DistrictDefaultPreset, FixtureEntry,
    FixtureSlotKind, FurnitureEntry, MaterialChoiceEntry, PlacementCategory, StainEntry,
};
use crate::housing_scene::ids::ZoneScope;

use super::classify::{
    RawFurnitureSpec, classify_indoor_special, classify_yard_special, domain_order,
    exterior_kind_from_category, fixture_kind_order, no_color_label, refine_door_switch_polarity,
};
use super::lang_sources::ItemLookup;
use super::sheets::{
    RawAquariumFish, RawExteriorFixture, RawFurnitureRow, RawInteriorFixture, RawPreset, RawStain,
    RawUnitedExterior, RawVaseFlower, RawYardRow,
};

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

pub(super) fn build_furniture_entries(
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

pub(super) fn build_fixture_entries(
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

pub(super) fn build_stains(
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

pub(super) fn build_aquarium_fish(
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

pub(super) fn build_aquarium_trims(lookup: &ItemLookup<'_>) -> Vec<AquariumTrimEntry> {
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

pub(super) fn build_material_choices(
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

pub(super) fn build_presets(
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
