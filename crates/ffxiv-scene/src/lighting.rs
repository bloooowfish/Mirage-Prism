use std::collections::HashMap;

use glam::{Mat4, Vec3, Vec4};
use physis::layer::{LightInstanceObject, LightShape};

use super::{LightFalloffType, OwnerTag, SceneLight, SceneLightShape};
use crate::assets::sgb_raw::{for_each_layer_object_offset, for_each_layer_offset_with};
use crate::assets::{normalize_path, read_i32, read_u32};

fn collect_layer_light_flags(data: &[u8], layer_off: usize, out: &mut HashMap<u32, [u8; 4]>) {
    for_each_layer_object_offset(data, layer_off, |obj| {
        if obj + 0x58 <= data.len()
            && read_i32(data, obj).ok() == Some(3)
            && let Ok(inst_id) = read_u32(data, obj + 4)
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
    });
}

/// Extracts raw `PostColor4B` (`+0x54..+0x57` on `FileLayerGroupInstanceLight`) keyed by
/// `instance_id` from `.lgb` (`LGB1`) and `.sgb` (`SGB1`) buffers, recovering flags skipped by `physis`.
pub fn extract_light_post_color_flags(file_bytes: &[u8]) -> HashMap<u32, [u8; 4]> {
    let mut out = HashMap::new();
    for_each_layer_offset_with(file_bytes, false, |layer_off| {
        collect_layer_light_flags(file_bytes, layer_off, &mut out);
    });
    out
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
        char_shadow_enabled: light.enable_character_shadows,
        from_furniture,
        owner: OwnerTag::WORLD,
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
