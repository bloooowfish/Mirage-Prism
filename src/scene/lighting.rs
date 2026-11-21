use glam::{Mat4, Vec3, Vec4};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{LightInstanceObject, LightShape};
use physis::lgb::Lgb;

use super::builder::LayerAction;
use super::{LightFalloffType, SceneLight, SceneLightShape};
use crate::assets::env::{ZoneEnvironment, load_zone_environment};
use crate::assets::{GameAssets, normalize_path};
use crate::db::StoredHouseInterior;

pub(super) fn is_chandelier_layer(layer_name: &str) -> bool {
    matches!(layer_name, "BG_008" | "BG_012" | "BG_013" | "BG_014")
}

pub(super) fn classify_interior_layer(
    assets: &GameAssets,
    layer_name: &str,
    interior: &StoredHouseInterior,
) -> LayerAction {
    let mtrl_action = |fixture_id: u32, expected_cat: u8| -> LayerAction {
        if fixture_id == 0 {
            return LayerAction::None;
        }
        match assets.interior_fixture_mtrl(fixture_id, expected_cat) {
            Some(path) => LayerAction::OverrideBgChangeMtrl(path),
            None => LayerAction::None,
        }
    };
    let chandelier_action = |fixture_id: u32| -> LayerAction {
        if fixture_id == 0 {
            return LayerAction::None;
        }
        match assets.interior_chandelier_sgb(fixture_id) {
            Some(path) => LayerAction::ReplaceChandelierSgb(path),
            None => LayerAction::None,
        }
    };

    // Expected category in HousingInterior: 9 = Walls, 10 = Floor, 11 = Chandelier
    match layer_name {
        "BG_006" => mtrl_action(interior.ground_floor, 10),
        "BG_015" => mtrl_action(interior.ground_walls, 9),
        "BG_016" => mtrl_action(interior.top_floor, 10),
        "BG_017" => mtrl_action(interior.top_walls, 9),
        "BG_010" => mtrl_action(interior.cellar_floor, 10),
        "BG_011" => mtrl_action(interior.cellar_walls, 9),
        "BG_008" => chandelier_action(interior.grand_chandelier),
        "BG_012" => chandelier_action(interior.cellar_chandelier),
        "BG_013" => chandelier_action(interior.ground_chandelier),
        "BG_014" => chandelier_action(interior.top_chandelier),
        _ => LayerAction::None,
    }
}

pub(super) fn load_default_interior_env(assets: &mut GameAssets) -> ZoneEnvironment {
    let Some(bg_name) = assets.territory_bg.get(&1251).cloned() else {
        return ZoneEnvironment::default();
    };
    let lgb_path = format!(
        "bg/{}/bg.lgb",
        bg_name
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .unwrap_or(bg_name.as_str())
    );
    let Some(lgb_bytes) = assets.try_read_bytes(&lgb_path) else {
        return ZoneEnvironment::default();
    };
    match Lgb::from_existing(Platform::Win32, &lgb_bytes) {
        Ok(lgb) => load_zone_environment(assets, &bg_name, &lgb),
        Err(_) => ZoneEnvironment::default(),
    }
}

pub(super) fn convert_light(
    light: &LightInstanceObject,
    world: Mat4,
    from_furniture: bool,
    is_chandelier: bool,
) -> Option<SceneLight> {
    let shape = match light.shape {
        LightShape::Point => SceneLightShape::Point,
        LightShape::Spot => SceneLightShape::Spot,
        LightShape::Flat => SceneLightShape::Flat,
        LightShape::Line => SceneLightShape::Line,
        _ => return None,
    };
    if light.range <= 0.01 || light.color.intensity <= 0.001 {
        return None;
    }
    let pos = (world * Vec4::W).truncate();
    // Skip underground hidden lights (e.g. env_room around y=-15)
    if pos.y < -12.0 {
        return None;
    }

    let c0 = world.x_axis.truncate();
    let c1 = world.y_axis.truncate();
    let c2 = world.z_axis.truncate();
    let world_scale = ((c0.length() + c1.length() + c2.length()) / 3.0).max(0.1);
    let direction = (world * Vec4::Z).truncate().normalize_or(Vec3::NEG_Y);

    let falloff_type = if light.attenuation <= 1.5 {
        LightFalloffType::Linear
    } else if light.attenuation <= 2.5 {
        LightFalloffType::Quadratic
    } else {
        LightFalloffType::Cubic
    };
    let p = (falloff_type as i32) + 1;
    let range_rate = light.range.max(0.1);
    // Matches Render::Light::ComputeRange (0x26a4b0): c/255 squared for gamma-2.0 color,
    // attenuation_scale = world_scale^p / range_rate, threshold = 5/255 (~0.01960784)
    let color_linear = [
        (light.color.red as f32 / 255.0).powi(2),
        (light.color.green as f32 / 255.0).powi(2),
        (light.color.blue as f32 / 255.0).powi(2),
    ];
    let attenuation_scale = (world_scale.powi(p) / range_rate).max(1e-4);
    let max_rgb = color_linear[0]
        .max(color_linear[1])
        .max(color_linear[2])
        .max(0.01);
    let effective_range = ((max_rgb * light.color.intensity * attenuation_scale) / (5.0 / 255.0))
        .powf(1.0 / p as f32)
        .clamp(0.5, 36.0);

    let texture_path = {
        let s = normalize_path(&light.texture_path.value);
        if s.is_empty() { None } else { Some(s) }
    };
    let follows_directional_light =
        shape == SceneLightShape::Flat && (light.unk_bool || texture_path.is_some());
    let plane_extents = [c0.length().max(0.5), c1.length().max(0.5)];

    Some(SceneLight {
        shape,
        position: pos,
        direction,
        world,
        world_scale,
        color_linear,
        intensity: light.color.intensity,
        falloff_type,
        range_rate,
        effective_range,
        attenuation_scale,
        spot_angle_deg: light.spot_angle,
        spot_cone_falloff_deg: light.attenuation_cone_coefficient,
        flat_skew_rad: light.flat_light_skew_angle,
        specular_enabled: light.enable_specular_highlights,
        bg_shadow_enabled: light.enable_bg_part_shadows,
        from_furniture,
        is_chandelier,
        texture_path,
        follows_directional_light,
        plane_extents,
    })
}
