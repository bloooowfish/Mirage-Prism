use physis::lgb::Lgb;
use physis::{Platform, ReadableFile};

use super::ids::{FixtureSlot, SceneOwner};
use crate::assets::GameAssets;
use crate::assets::env::{ZoneEnvironment, ZoneWeatherPreset, load_zone_environment};
use crate::db::StoredHouseInterior;
use crate::housing_assets::HousingAssetTables;
use crate::scene::LayerPolicy;

pub(crate) fn is_chandelier_layer(layer_name: &str) -> bool {
    matches!(layer_name, "BG_008" | "BG_012" | "BG_013" | "BG_014")
}

#[derive(Clone, Copy, Debug, Default)]
pub struct InteriorOverrides {
    pub window_style: Option<u16>,
    pub window_stain: Option<u8>,
    pub door_style: Option<u16>,
    pub door_stain: Option<u8>,
}

impl InteriorOverrides {
    pub(crate) fn apply_to(&self, interior: &mut StoredHouseInterior, is_apartment: bool) {
        if is_apartment {
            // Foundation sends these four fields cleared on the apartment interior packet.
            interior.window_style = 0;
            interior.door_style = 0;
            interior.window_stain = 0;
            interior.door_stain = 0;
        }
        interior.window_style = self.window_style.unwrap_or(interior.window_style);
        interior.door_style = self.door_style.unwrap_or(interior.door_style);
        if let Some(stain) = self.window_stain.filter(|id| *id != u8::MAX) {
            interior.window_stain = stain;
        }
        if let Some(stain) = self.door_stain.filter(|id| *id != u8::MAX) {
            interior.door_stain = stain;
        }
    }
}

pub(crate) fn classify_interior_layer_slot(layer_name: &str) -> Option<FixtureSlot> {
    match layer_name {
        "BG_006" => Some(FixtureSlot::GroundFloor),
        "BG_015" => Some(FixtureSlot::GroundWalls),
        "BG_016" => Some(FixtureSlot::TopFloor),
        "BG_017" => Some(FixtureSlot::TopWalls),
        "BG_010" => Some(FixtureSlot::CellarFloor),
        "BG_011" => Some(FixtureSlot::CellarWalls),
        "BG_008" => Some(FixtureSlot::GrandChandelier),
        "BG_012" => Some(FixtureSlot::CellarChandelier),
        "BG_013" => Some(FixtureSlot::GroundChandelier),
        "BG_014" => Some(FixtureSlot::TopChandelier),
        _ => None,
    }
}

pub(crate) fn classify_interior_bgpart_slot(mdl_path: &str) -> Option<FixtureSlot> {
    let lower = mdl_path.to_ascii_lowercase();
    if lower.contains("_f1_fl_") {
        Some(FixtureSlot::GroundFloor)
    } else if lower.contains("_f1_wl_") {
        Some(FixtureSlot::GroundWalls)
    } else if lower.contains("_f2_fl_") {
        Some(FixtureSlot::TopFloor)
    } else if lower.contains("_f2_wl_") {
        Some(FixtureSlot::TopWalls)
    } else if lower.contains("_b1_fl_") {
        Some(FixtureSlot::CellarFloor)
    } else if lower.contains("_b1_wl_") {
        Some(FixtureSlot::CellarWalls)
    } else {
        None
    }
}

pub(crate) enum InteriorLayerAction {
    None,
    OverrideBgChangeMtrl(String),
    ReplaceChandelierSgb(String),
}

fn fixture_action_for_slot(
    housing: &HousingAssetTables,
    slot: FixtureSlot,
    interior: &StoredHouseInterior,
) -> InteriorLayerAction {
    let mtrl_action = |fixture_id: u32, expected_cat: u8| -> InteriorLayerAction {
        if fixture_id == 0 {
            return InteriorLayerAction::None;
        }
        housing
            .interior_fixture_mtrl(fixture_id, expected_cat)
            .map_or(
                InteriorLayerAction::None,
                InteriorLayerAction::OverrideBgChangeMtrl,
            )
    };
    let chandelier_action = |fixture_id: u32| -> InteriorLayerAction {
        if fixture_id == 0 {
            return InteriorLayerAction::None;
        }
        housing.interior_chandelier_sgb(fixture_id).map_or(
            InteriorLayerAction::None,
            InteriorLayerAction::ReplaceChandelierSgb,
        )
    };
    // Expected category in HousingInterior: 9 = Walls, 10 = Floor, 11 = Chandelier
    match slot {
        FixtureSlot::GroundFloor => mtrl_action(interior.ground_floor, 10),
        FixtureSlot::GroundWalls => mtrl_action(interior.ground_walls, 9),
        FixtureSlot::TopFloor => mtrl_action(interior.top_floor, 10),
        FixtureSlot::TopWalls => mtrl_action(interior.top_walls, 9),
        FixtureSlot::CellarFloor => mtrl_action(interior.cellar_floor, 10),
        FixtureSlot::CellarWalls => mtrl_action(interior.cellar_walls, 9),
        FixtureSlot::GrandChandelier => chandelier_action(interior.grand_chandelier),
        FixtureSlot::CellarChandelier => chandelier_action(interior.cellar_chandelier),
        FixtureSlot::GroundChandelier => chandelier_action(interior.ground_chandelier),
        FixtureSlot::TopChandelier => chandelier_action(interior.top_chandelier),
        FixtureSlot::InteriorWindow | FixtureSlot::InteriorDoor | FixtureSlot::Exterior(_) => {
            InteriorLayerAction::None
        }
    }
}

pub(crate) fn classify_interior_bgpart_path(
    housing: &HousingAssetTables,
    mdl_path: &str,
    interior: &StoredHouseInterior,
) -> Option<InteriorLayerAction> {
    classify_interior_bgpart_slot(mdl_path)
        .map(|slot| fixture_action_for_slot(housing, slot, interior))
}

pub(crate) fn classify_interior_layer_policy(
    housing: &HousingAssetTables,
    layer_name: &str,
    interior: &StoredHouseInterior,
) -> LayerPolicy {
    let slot = classify_interior_layer_slot(layer_name);
    let owner = slot
        .map_or(SceneOwner::Shell, SceneOwner::Fixture)
        .to_owner_tag();
    let action = slot.map_or(InteriorLayerAction::None, |s| {
        fixture_action_for_slot(housing, s, interior)
    });
    let (bg_change_mtrl_override, shared_group_override) = match action {
        InteriorLayerAction::None => (None, None),
        InteriorLayerAction::OverrideBgChangeMtrl(mtrl) => (Some(mtrl), None),
        InteriorLayerAction::ReplaceChandelierSgb(sgb) => (None, Some(sgb)),
    };
    LayerPolicy {
        owner,
        is_chandelier: is_chandelier_layer(layer_name),
        bg_change_mtrl_override,
        shared_group_override,
    }
}

fn fallback_indoor_housing_env() -> ZoneEnvironment {
    ZoneEnvironment {
        is_indoor_housing: true,
        active: ZoneWeatherPreset {
            weather_id: 2,
            // Warm interior defaults matching territory 1251 (h1i3 / evl10854176.amb)
            ambient_sh_r: [-0.000359, -0.127460, 0.000236, 0.363627],
            ambient_sh_g: [-0.000308, -0.112590, 0.000156, 0.276368],
            ambient_sh_b: [-0.000214, -0.096126, 0.000086, 0.197175],
            ..ZoneWeatherPreset::default()
        },
        ..ZoneEnvironment::default()
    }
}

pub(crate) fn load_default_interior_env(assets: &mut GameAssets) -> ZoneEnvironment {
    let Some(bg_name) = assets.territory_bg.get(&1251).cloned() else {
        return fallback_indoor_housing_env();
    };
    let lgb_path = format!(
        "bg/{}/bg.lgb",
        bg_name
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .unwrap_or(bg_name.as_str())
    );
    let Some(lgb_bytes) = assets.try_read_bytes(&lgb_path) else {
        return fallback_indoor_housing_env();
    };
    match Lgb::from_existing(Platform::Win32, &lgb_bytes) {
        Ok(lgb) => load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes),
        Err(_) => fallback_indoor_housing_env(),
    }
}
