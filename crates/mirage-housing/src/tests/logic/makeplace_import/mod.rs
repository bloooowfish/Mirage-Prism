mod custom_designs_and_reexport;
mod layout_interchange;

use crate::assets::exd_fast::ExhLang;
use crate::catalog::HousingCatalog;
use crate::catalog::search::{extract_hangul_chosung, fold_text, infer_furniture_sub_tags};
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};

pub(super) struct FurnitureSpec<'a> {
    pub(super) catalog_id: u16,
    pub(super) item_id: u32,
    pub(super) name: &'a str,
    pub(super) alias: &'a str,
    pub(super) category: PlacementCategory,
    pub(super) special: SpecialBehavior,
    pub(super) dye_count: u8,
    pub(super) sort_key: u16,
}

pub(super) fn make_furniture(spec: FurnitureSpec<'_>) -> FurnitureEntry {
    let domain = spec.category.scope();
    let role_mask = classify_furniture_roles(&RoleClassifyInput {
        domain,
        catalog_id: spec.catalog_id,
        category: spec.category,
        special: spec.special,
        has_sgb_light: false,
        has_lightshaft: false,
        name: spec.name,
        name_lang: ExhLang::None,
        alias_name: spec.alias,
        alias_lang: (!spec.alias.is_empty()).then_some(ExhLang::None),
    });
    FurnitureEntry {
        domain,
        catalog_id: spec.catalog_id,
        item_id: spec.item_id,
        model_key: spec.catalog_id,
        category: spec.category,
        sub_tags: infer_furniture_sub_tags(spec.name, spec.alias, spec.special),
        role_mask,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: spec.special,
        pile_limit_id: 0,
        dye_count: spec.dye_count,
        destroy_on_removal: matches!(spec.special, SpecialBehavior::Food),
        allow_storeroom: !matches!(spec.special, SpecialBehavior::NpcPermit { .. }),
        icon_id: 50_000 + u32::from(spec.catalog_id),
        sort_key: spec.sort_key,
        name: spec.name.to_owned(),
        description: format!("Description for {}", spec.name),
        alias_name: spec.alias.to_owned(),
        name_folded: fold_text(spec.name),
        alias_folded: fold_text(spec.alias),
        chosung: extract_hangul_chosung(spec.name),
    }
}

pub(super) fn catalog() -> HousingCatalog {
    let furniture = [
        (1, 101, "Chair", PlacementCategory::Floor),
        (2, 102, "Tree", PlacementCategory::OutdoorFurnishing),
        (3, 28901, "Wooden Loft", PlacementCategory::Floor),
        (4, 31002, "Mounted Vase", PlacementCategory::Floor),
        (5, 6600, "Aetheryte", PlacementCategory::OutdoorFurnishing),
    ]
    .map(|(catalog_id, item_id, name, category)| {
        make_furniture(FurnitureSpec {
            catalog_id,
            item_id,
            name,
            category,
            alias: "",
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 1,
        })
    });
    HousingCatalog::from_furniture_and_pile_limits(furniture.to_vec(), vec![])
}
