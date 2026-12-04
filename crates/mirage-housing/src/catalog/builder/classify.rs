use crate::assets::exd_fast::ExhLang;
use crate::catalog::types::{
    FixtureSlotKind, PlacementCategory, SgbSwitchSpec, SpecialBehavior, SwitchPolarity,
};
use crate::housing_scene::ids::ZoneScope;

use super::sheets::{RawFurnitureRow, RawYardRow};

const CUSTOM_TALK_INTERACTIVE_SWITCH: u32 = 721_037;

pub(super) struct RawFurnitureSpec {
    pub(super) domain: ZoneScope,
    pub(super) catalog_id: u16,
    pub(super) item_id: u32,
    pub(super) model_key: u16,
    pub(super) category: PlacementCategory,
    pub(super) special: SpecialBehavior,
    pub(super) pile_limit_id: u8,
    pub(super) destroy_on_removal: bool,
    pub(super) allow_storeroom: bool,
}

pub(super) fn classify_indoor_special(raw: &RawFurnitureRow) -> SpecialBehavior {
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

pub(super) fn classify_yard_special(raw: &RawYardRow) -> SpecialBehavior {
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

fn is_door_furniture_name(name: &str, lang: ExhLang) -> bool {
    if lang != ExhLang::En {
        return false;
    }
    let lc = name.trim().to_ascii_lowercase();
    lc.ends_with(" door") || lc.ends_with(" gate")
}

pub(super) fn refine_door_switch_polarity(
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

pub(super) fn exterior_kind_from_category(category: u8) -> Option<FixtureSlotKind> {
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

pub(super) fn no_color_label(lang: ExhLang) -> &'static str {
    match lang {
        ExhLang::Ko => "염색 안 함",
        ExhLang::Ja => "染色なし",
        ExhLang::De => "Ungefärbt",
        ExhLang::Fr => "Sans teinture",
        _ => "No Color",
    }
}

pub(super) const fn domain_order(domain: ZoneScope) -> u8 {
    match domain {
        ZoneScope::Interior => 0,
        ZoneScope::Exterior => 1,
    }
}

pub(super) const fn fixture_kind_order(kind: FixtureSlotKind) -> u8 {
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
