use std::borrow::Cow;

use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::housing_scene::ids::{HouseSize, HousingDistrict};

use super::UiLanguage;

pub fn role_label(lang: UiLanguage, role: CatalogRole) -> &'static str {
    let key = match role {
        CatalogRole::Structure => "role.structure",
        CatalogRole::WindowsDrapes => "role.windows_drapes",
        CatalogRole::Lighting => "role.lighting",
        CatalogRole::SeatingBeds => "role.seating_beds",
        CatalogRole::TablesStorage => "role.tables_storage",
        CatalogRole::NatureGreenery => "role.nature_greenery",
        CatalogRole::WallFabric => "role.wall_fabric",
        CatalogRole::FoodProps => "role.food_props",
        CatalogRole::FunctionalNpc => "role.functional_npc",
        CatalogRole::YardStructure => "role.yard_structure",
        CatalogRole::YardFlora => "role.yard_flora",
        CatalogRole::YardWaterStone => "role.yard_water_stone",
        CatalogRole::YardLighting => "role.yard_lighting",
        CatalogRole::YardSeatingDining => "role.yard_seating_dining",
        CatalogRole::YardDecor => "role.yard_decor",
        CatalogRole::YardUtility => "role.yard_utility",
    };
    lang.t(key)
}

pub fn catalog_sort_label(lang: UiLanguage, sort: CatalogSort) -> &'static str {
    let key = match sort {
        CatalogSort::PatchNewest => "catalog_sort.patch_newest",
        CatalogSort::GameDefault => "catalog_sort.game_default",
        CatalogSort::PatchOldest => "catalog_sort.patch_oldest",
    };
    lang.t(key)
}

pub fn placement_filter_label(lang: UiLanguage, cat: Option<PlacementCategory>) -> &'static str {
    let key = match cat {
        None => "placement_filter.all",
        Some(PlacementCategory::Floor) => "placement_filter.floor",
        Some(PlacementCategory::Table) => "placement_filter.table",
        Some(PlacementCategory::Tabletop) => "placement_filter.tabletop",
        Some(PlacementCategory::WallMounted) => "placement_filter.wall_mounted",
        Some(PlacementCategory::Rug) => "placement_filter.rug",
        Some(PlacementCategory::OutdoorFurnishing) => "placement_filter.outdoor_furnishing",
    };
    lang.t(key)
}

pub fn special_filter_label(lang: UiLanguage, filter: Option<SpecialFilter>) -> &'static str {
    let key = match filter {
        None => "special_filter.all",
        Some(SpecialFilter::AnySpecial) => "special_filter.any_special",
        Some(SpecialFilter::InteractiveSwitch) => "special_filter.interactive_switch",
        Some(SpecialFilter::Aquarium) => "special_filter.aquarium",
        Some(SpecialFilter::MaterialSlot) => "special_filter.material_slot",
        Some(SpecialFilter::Vase) => "special_filter.vase",
        Some(SpecialFilter::PictureFrame) => "special_filter.picture_frame",
        Some(SpecialFilter::BlankPartition) => "special_filter.blank_partition",
        Some(SpecialFilter::AnglersCanvas) => "special_filter.anglers_canvas",
        Some(SpecialFilter::Food) => "special_filter.food",
        Some(SpecialFilter::NpcPermit) => "special_filter.npc_permit",
        Some(SpecialFilter::Orchestrion) => "special_filter.orchestrion",
    };
    lang.t(key)
}

pub fn district_label(lang: UiLanguage, district: HousingDistrict) -> &'static str {
    let key = match district {
        HousingDistrict::Mist => "district.mist",
        HousingDistrict::LavenderBeds => "district.lavender_beds",
        HousingDistrict::Goblet => "district.goblet",
        HousingDistrict::Shirogane => "district.shirogane",
        HousingDistrict::Empyreum => "district.empyreum",
    };
    lang.t(key)
}

pub fn house_size_label(lang: UiLanguage, size: HouseSize) -> &'static str {
    let key = match size {
        HouseSize::Small => "house_size.small",
        HouseSize::Medium => "house_size.medium",
        HouseSize::Large => "house_size.large",
        HouseSize::Apartment => "house_size.apartment",
        HouseSize::FcRoom => "house_size.fc_room",
    };
    lang.t(key)
}

pub fn shade_group_label(lang: UiLanguage, shade: u8) -> &'static str {
    let key = match shade {
        2 => "shade_group.white_gray_black",
        4 => "shade_group.red",
        5 => "shade_group.brown",
        6 => "shade_group.yellow",
        7 => "shade_group.green",
        8 => "shade_group.blue",
        9 => "shade_group.purple",
        10 => "shade_group.special_metallic",
        _ => "shade_group.other",
    };
    lang.t(key)
}

const HISTORY_LABEL_KEYS: &[(&str, &str)] = &[
    ("Place furniture", "history.place_furniture"),
    ("Delete furniture", "history.delete_furniture"),
    ("Paste furniture", "history.paste_furniture"),
    ("Place custom design", "history.place_custom_design"),
    ("Move furniture", "history.move_furniture"),
    ("Rotate furniture", "history.rotate_furniture"),
    ("Align furniture", "history.align_furniture"),
    ("Distribute furniture", "history.distribute_furniture"),
    ("Mirror furniture", "history.mirror_furniture"),
    ("Dye furniture", "history.dye_furniture"),
    ("Group furniture", "history.group_furniture"),
    ("Merge into group", "history.merge_group"),
    ("Ungroup furniture", "history.ungroup_furniture"),
    ("Remove from group", "history.detach_from_group"),
    ("Update item state", "history.update_item_state"),
    (
        "Change interior fixtures",
        "history.change_interior_fixtures",
    ),
    (
        "Change exterior fixtures",
        "history.change_exterior_fixtures",
    ),
    (
        "Change exterior entrance",
        "history.change_exterior_entrance",
    ),
    (
        "Change exterior surroundings",
        "history.change_exterior_surroundings",
    ),
    (
        "Change house size and reset layout",
        "history.change_house_size_and_reset_layout",
    ),
    ("Change house layout", "history.change_house_layout"),
    ("Adjust atmosphere", "history.adjust_atmosphere"),
    ("Toggle visibility", "history.toggle_visibility"),
    ("Hide items", "history.hide_items"),
    ("Show items", "history.show_items"),
    ("Toggle lock", "history.toggle_lock"),
    ("Lock items", "history.lock_items"),
    ("Unlock items", "history.unlock_items"),
    ("Unhide all", "history.unhide_all"),
    ("Disable VFX", "history.disable_vfx"),
    ("Enable VFX", "history.enable_vfx"),
    ("Ungroup", "history.ungroup"),
    ("Toggle group visibility", "history.toggle_group_visibility"),
    ("Toggle group lock", "history.toggle_group_lock"),
    ("Set transform", "history.set_transform"),
    ("Drop to floor", "history.drop_to_floor"),
    ("Auto-attach to wall", "history.auto_attach_to_wall"),
    ("Transform furniture", "history.transform_furniture"),
    ("Transform selection", "history.transform_selection"),
];

/// Localizes canonical English `UndoHistory` command labels for UI tooltips while keeping
/// the underlying transaction labels unchanged. Falls back to `label` for unknown strings.
pub fn localize_history_label<'a>(lang: UiLanguage, label: &'a str) -> Cow<'a, str> {
    if let Some(&(_, key)) = HISTORY_LABEL_KEYS
        .iter()
        .find(|&&(canonical, _)| canonical == label)
    {
        return Cow::Borrowed(lang.t(key));
    }
    Cow::Borrowed(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localize_history_label_covers_all_canonical_labels_in_all_languages() {
        for &(canonical, key) in HISTORY_LABEL_KEYS {
            assert_eq!(localize_history_label(UiLanguage::En, canonical), canonical);
            for lang in UiLanguage::ALL {
                let localized = localize_history_label(lang, canonical);
                assert!(!localized.is_empty(), "{key} empty in {lang:?}");
                assert_ne!(
                    localized.as_ref(),
                    key,
                    "{key} fell back to raw key in {lang:?}"
                );
            }
        }
        assert_eq!(
            localize_history_label(UiLanguage::Ko, "Place furniture"),
            "가구 배치"
        );
        assert_eq!(
            localize_history_label(UiLanguage::Ja, "Place furniture"),
            "家具を配置"
        );
    }

    #[test]
    fn localize_history_label_preserves_unknown_labels() {
        let custom = "Custom test command";
        for lang in UiLanguage::ALL {
            assert_eq!(localize_history_label(lang, custom), custom);
        }
    }
}
