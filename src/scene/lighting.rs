use std::collections::HashMap;

use glam::{Mat4, Vec3, Vec4};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{LightInstanceObject, LightShape};
use physis::lgb::Lgb;

use super::builder::LayerAction;
use super::ids::{FixtureSlot, SceneOwner};
use super::{LightFalloffType, SceneLight, SceneLightShape};
use crate::assets::env::{ZoneEnvironment, load_zone_environment};
use crate::assets::{GameAssets, normalize_path};
use crate::db::StoredHouseInterior;

fn read_i32_le(data: &[u8], off: usize) -> Option<i32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(b))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn collect_layer_light_flags(data: &[u8], layer_off: usize, out: &mut HashMap<u32, [u8; 4]>) {
    let Some(obj_rel) = read_i32_le(data, layer_off + 8) else {
        return;
    };
    let Some(obj_cnt) = read_i32_le(data, layer_off + 12) else {
        return;
    };
    let Some(obj_base) = layer_off.checked_add_signed(obj_rel as isize) else {
        return;
    };
    for k in 0..obj_cnt.max(0) as usize {
        let Some(rel) = read_i32_le(data, obj_base + k * 4) else {
            break;
        };
        let Some(obj) = obj_base.checked_add_signed(rel as isize) else {
            continue;
        };
        if obj + 0x58 <= data.len()
            && read_i32_le(data, obj) == Some(3)
            && let Some(inst_id) = read_u32_le(data, obj + 4)
        {
            out.insert(
                inst_id,
                [
                    data[obj + 0x54],
                    data[obj + 0x55],
                    data[obj + 0x56],
                    data[obj + 0x57],
                ],
            );
        }
    }
}

/// Extracts raw `PostColor4B` (`+0x54..+0x57` on `FileLayerGroupInstanceLight`) keyed by
/// `instance_id` from `.lgb` (`LGB1`) and `.sgb` (`SGB1`) buffers, recovering flags skipped by `physis`.
pub(super) fn extract_light_post_color_flags(file_bytes: &[u8]) -> HashMap<u32, [u8; 4]> {
    let mut out = HashMap::new();
    let Some(magic) = file_bytes.get(0..4) else {
        return out;
    };
    if magic == b"SGB1" {
        let scn = 12usize;
        if file_bytes.get(scn..scn + 4) != Some(b"SCN1") {
            return out;
        }
        let Some(off_lg) = read_i32_le(file_bytes, scn + 8) else {
            return out;
        };
        let Some(num_lg) = read_i32_le(file_bytes, scn + 12) else {
            return out;
        };
        let Some(lg_arr) = (scn + 8).checked_add_signed(off_lg as isize) else {
            return out;
        };
        for g in 0..num_lg.max(0) as usize {
            let lg = lg_arr + g * 16;
            let (Some(loff_start), Some(loff_cnt)) = (
                read_i32_le(file_bytes, lg + 8),
                read_i32_le(file_bytes, lg + 12),
            ) else {
                break;
            };
            let Some(arr) = lg.checked_add_signed(loff_start as isize) else {
                continue;
            };
            for i in 0..loff_cnt.max(0) as usize {
                let Some(loff) = read_i32_le(file_bytes, arr + i * 4) else {
                    break;
                };
                if let Some(layer_off) = arr.checked_add_signed(loff as isize) {
                    collect_layer_light_flags(file_bytes, layer_off, &mut out);
                }
            }
        }
    } else if magic == b"LGB1" {
        let mut pos = 12usize;
        while pos + 24 <= file_bytes.len() {
            if file_bytes.get(pos..pos + 4) == Some(b"LGP1") {
                let csz = read_i32_le(file_bytes, pos + 4).unwrap_or(0);
                let arr = pos + 24;
                let cnt = read_i32_le(file_bytes, pos + 20).unwrap_or(0);
                for i in 0..cnt.max(0) as usize {
                    if let Some(loff) = read_i32_le(file_bytes, arr + i * 4)
                        && let Some(layer_off) = arr.checked_add_signed(loff as isize)
                    {
                        collect_layer_light_flags(file_bytes, layer_off, &mut out);
                    }
                }
                pos += csz.max(8) as usize;
            } else {
                pos += 1;
            }
        }
    }
    out
}

pub(super) fn is_chandelier_layer(layer_name: &str) -> bool {
    matches!(layer_name, "BG_008" | "BG_012" | "BG_013" | "BG_014")
}

#[derive(Clone, Copy, Debug, Default)]
pub struct InteriorOverrides {
    pub window_style: Option<u16>,
    pub window_stain: Option<u8>,
    pub door_style: Option<u16>,
    pub door_stain: Option<u8>,
}

pub(super) fn classify_interior_layer_slot(layer_name: &str) -> Option<FixtureSlot> {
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

pub(super) fn classify_interior_bgpart_slot(mdl_path: &str) -> Option<FixtureSlot> {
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

fn fixture_action_for_slot(
    assets: &GameAssets,
    slot: FixtureSlot,
    interior: &StoredHouseInterior,
) -> LayerAction {
    let mtrl_action = |fixture_id: u32, expected_cat: u8| -> LayerAction {
        if fixture_id == 0 {
            return LayerAction::None;
        }
        assets
            .interior_fixture_mtrl(fixture_id, expected_cat)
            .map_or(LayerAction::None, LayerAction::OverrideBgChangeMtrl)
    };
    let chandelier_action = |fixture_id: u32| -> LayerAction {
        if fixture_id == 0 {
            return LayerAction::None;
        }
        assets
            .interior_chandelier_sgb(fixture_id)
            .map_or(LayerAction::None, LayerAction::ReplaceChandelierSgb)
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
            LayerAction::None
        }
    }
}

pub(super) fn classify_interior_bgpart_path(
    assets: &GameAssets,
    mdl_path: &str,
    interior: &StoredHouseInterior,
) -> Option<LayerAction> {
    classify_interior_bgpart_slot(mdl_path)
        .map(|slot| fixture_action_for_slot(assets, slot, interior))
}

pub(super) fn classify_interior_layer(
    assets: &GameAssets,
    layer_name: &str,
    interior: &StoredHouseInterior,
) -> LayerAction {
    classify_interior_layer_slot(layer_name).map_or(LayerAction::None, |slot| {
        fixture_action_for_slot(assets, slot, interior)
    })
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
        Ok(lgb) => load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes),
        Err(_) => ZoneEnvironment::default(),
    }
}

pub(super) fn convert_light(
    light: &LightInstanceObject,
    world: Mat4,
    from_furniture: bool,
    owner_furniture_id: Option<u32>,
    is_chandelier: bool,
    post_color: [u8; 4],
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

    let falloff_type = if light.attenuation <= 1.2 {
        LightFalloffType::Linear
    } else if light.attenuation <= 2.2 {
        LightFalloffType::Quadratic
    } else {
        LightFalloffType::Cubic
    };
    let p = (falloff_type as i32) + 1;
    let range_rate = light.range.max(1.0);
    // Retail `0x1407995C0..0x140799631` & `0x14026B0B0..0x14026B1E3`:
    // `Light.Color = ((u8_rgb / 255.0) * intensity)^2` (intensity IS squared with RGB!)
    let color_linear = [
        ((light.color.red as f32 / 255.0) * light.color.intensity).powi(2),
        ((light.color.green as f32 / 255.0) * light.color.intensity).powi(2),
        ((light.color.blue as f32 / 255.0) * light.color.intensity).powi(2),
    ];
    let attenuation_scale = 1.0 / range_rate;
    let max_rgb = color_linear[0]
        .max(color_linear[1])
        .max(color_linear[2])
        .max(1e-4);
    let v = max_rgb / (range_rate * (5.0 / 255.0));
    let effective_range = v.powf(1.0 / p as f32).clamp(0.5, 64.0);

    let texture_path = {
        let s = normalize_path(&light.texture_path.value);
        if s.is_empty() { None } else { Some(s) }
    };
    let follows_directional_light = shape == SceneLightShape::Flat && (post_color[0] != 0);
    let ssao_omnishadows = post_color[1] != 0;
    let plane_extents = [c0.length().max(0.01), c1.length().max(0.01)];

    Some(SceneLight {
        shape,
        position: pos,
        direction,
        world,
        root_world: world,
        world_scale,
        base_color_linear: color_linear,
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
        owner: SceneOwner::Shell,
        owner_furniture_id,
        is_chandelier,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path,
        follows_directional_light,
        ssao_omnishadows,
        shadow_plane_near: if light.shadow_plane_near.is_finite() {
            light.shadow_plane_near
        } else {
            0.1
        },
        plane_extents,
        clip_bounds: Default::default(),
    })
}
