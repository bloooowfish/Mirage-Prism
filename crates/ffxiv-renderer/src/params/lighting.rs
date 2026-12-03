use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};

use super::water_env::{
    AmbientShaderLight, AmbientVolumeBounds, ScissorRect, ambient_sh_for_zone,
    build_ambient_light_param_rows, build_ambient_sky_header, write_ambient_volume,
};
use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::omni_shadow::compute_plane_skew;
use crate::scene::{SceneLight, SceneLightShape};

/// Packs the 272-byte `g_DecalParameter` constant buffer used by `bgdecal.shpk` (`0x140296050`).
#[cfg(test)]
pub fn pack_decal_parameter(world: Mat4, view: Mat4, proj: Mat4) -> [u8; 272] {
    pack_decal_parameter_ex(
        world,
        view,
        proj,
        [0.0, 1.0, 1.0, 0.5],
        [1.0, 1.0, 1.0, 128.0],
        [0.0; 4],
    )
}

pub fn pack_decal_parameter_ex(
    world: Mat4,
    view: Mat4,
    proj: Mat4,
    param: [f32; 4],
    mat0: [f32; 4],
    mat1: [f32; 4],
) -> [u8; 272] {
    let mut rows = [[0.0f32; 4]; 17];
    let mv = view * world;
    let inv_mv = mv.inverse();
    let mvp = proj * mv;
    let inv_mvp = mvp.inverse();
    write_mat4_rows(&mut rows, 0, mv, 3);
    write_mat4_rows(&mut rows, 3, inv_mv, 3);
    write_mat4_rows(&mut rows, 6, mvp, 4);
    write_mat4_rows(&mut rows, 10, inv_mvp, 4);
    rows[14] = param; // m_Param: x=U offset, y=U scale (1.0), z=dither alpha, w=alpha clip
    rows[15] = mat0; // m_Material0: xyz=diffuse/spec tint, w=shaderType
    rows[16] = mat1; // m_Material1: xyz=emissive RGB, w=emissive param
    let mut out = [0u8; 272];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(crate) fn pack_directional_light_param(
    dir_view: Vec3,
    diffuse: [f32; 3],
    specular: [f32; 3],
) -> [u8; 400] {
    let mut rows = [[0.0f32; 4]; 25];
    rows[1] = [dir_view.x, dir_view.y, dir_view.z, 0.0];
    rows[2] = [diffuse[0], diffuse[1], diffuse[2], 0.0];
    rows[3] = [specular[0], specular[1], specular[2], 0.0];
    rows[4] = [0.0, 0.0, 1.0, 0.0];
    rows[5] = [10000.0; 4];
    rows[6] = [-10000.0; 4];

    for base in [13usize, 17, 21] {
        rows[base] = [1.0, 0.0, 0.0, 0.0];
        rows[base + 1] = [0.0, 1.0, 0.0, 0.0];
        rows[base + 2] = [0.0, 0.0, 1.0, 0.0];
        rows[base + 3] = [0.0, 0.0, 0.0, 1.0];
    }

    let mut out = [0u8; 400];
    out.copy_from_slice(cast_slice(&rows));
    out
}

#[derive(Clone, Copy)]
pub struct LocalLightPackCamera {
    pub view: Mat4,
    pub inv_cam_view: Mat4,
    pub vol_wvp: Mat4,
}

#[cfg(test)]
pub fn pack_local_light_param(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    inv_cam_view: Mat4,
    vol_wvp: Mat4,
    scale: f32,
    shadow_fade: f32,
) -> [u8; 400] {
    pack_local_light_param_with_slot(
        light,
        eval_env,
        &LocalLightPackCamera {
            view,
            inv_cam_view,
            vol_wvp,
        },
        scale,
        shadow_fade,
        None,
    )
}

fn pack_flat_light_rows(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    diff: &mut [f32; 4],
    rows: &mut [[f32; 4]; 25],
) -> Vec3 {
    let px = light.world.x_axis.truncate().normalize_or(Vec3::X);
    let py = light.world.y_axis.truncate().normalize_or(Vec3::Y);
    let pz = light.world.z_axis.truncate().normalize_or(Vec3::Z);
    let plane_world = Mat4::from_cols(
        px.extend(0.0),
        py.extend(0.0),
        pz.extend(0.0),
        light.position.extend(1.0),
    );
    let (ray_local, world_dir, incidence_cos, m_world_skew) = compute_plane_skew(light, eval_env);
    if light.follows_directional_light {
        for (c, d) in diff[..3].iter_mut().enumerate() {
            *d *= eval_env.dir_light_color_sq[c] * incidence_cos;
        }
    }
    let sx = light.plane_extents[0].max(0.01);
    let sy = light.plane_extents[1].max(0.01);
    let f = (light.spot_cone_falloff_deg / 50.0).max(0.0001);
    let diag = sx.hypot(sy);
    rows[7] = [diag / f, diag / f, 0.0, 0.0];
    rows[8] = [1.0 / (sx + 2.0 * f), 1.0 / (sy + 2.0 * f), 0.0, 0.0];
    rows[9] = [ray_local.x, ray_local.y, ray_local.z, 0.0];
    let plane_inv = (view * plane_world).inverse();
    write_mat4_rows(rows, 10, plane_inv, 3);
    let m_box = Mat4::from_translation(light.position)
        * Mat4::from_mat3(m_world_skew)
        * Mat4::from_scale(Vec3::new(sx + 2.0 * f, sy + 2.0 * f, light.effective_range));
    let box_inv = (view * m_box).inverse();
    write_mat4_rows(rows, 13, box_inv, 3);
    world_dir
}

pub fn pack_local_light_param_with_slot(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
    camera: &LocalLightPackCamera,
    scale: f32,
    shadow_fade: f32,
    tier0_slot: Option<usize>,
) -> [u8; 400] {
    let LocalLightPackCamera {
        view,
        inv_cam_view,
        vol_wvp,
    } = *camera;
    let mut rows = [[0.0f32; 4]; 25];
    let pos_view = (view * Vec4::from((light.position, 1.0))).truncate();
    let mut world_dir = light.direction;

    let mut diff = [
        light.color_linear[0] * scale,
        light.color_linear[1] * scale,
        light.color_linear[2] * scale,
        0.0,
    ];

    let inner_deg = light.spot_angle_deg.clamp(1.0, 170.0);
    let outer_deg =
        (light.spot_angle_deg + light.spot_cone_falloff_deg.max(0.0)).clamp(inner_deg, 175.0);
    let cos_inner_spot = (inner_deg * 0.5).to_radians().cos();
    let cos_outer_spot = (outer_deg * 0.5)
        .to_radians()
        .cos()
        .min(cos_inner_spot - 1e-4);
    let inv_range_sq = 1.0 / (light.effective_range * light.effective_range).max(0.01);

    let mut line_endpoints: Option<(Vec3, Vec3, f32)> = None;

    if light.shape == SceneLightShape::Flat {
        world_dir = pack_flat_light_rows(light, eval_env, view, &mut diff, &mut rows);
    } else if light.shape == SceneLightShape::Line {
        let sx = light.plane_extents[0].max(0.01);
        let axis_x = light.world.x_axis.truncate().normalize_or(Vec3::X);
        let p0_view = (view * Vec4::from((light.position - axis_x * (0.5 * sx), 1.0))).truncate();
        let p1_view = (view * Vec4::from((light.position + axis_x * (0.5 * sx), 1.0))).truncate();
        let d_view = p1_view - p0_view;
        let inv_d_len_sq = 1.0 / d_view.length_squared().max(1e-6);
        line_endpoints = Some((p0_view, d_view, inv_d_len_sq));

        // Shadow index cube lookup in `linelighting.shpk` reads `cb2[16..18]` (`m_LightMapMatrix`).
        let view_to_light_local = Mat4::from_translation(-light.position) * inv_cam_view;
        write_mat4_rows(&mut rows, 13, view_to_light_local, 3);
        write_mat4_rows(&mut rows, 16, view_to_light_local, 4);
    } else {
        // m_WorldViewInversMatrix (`cb2[13..15]`): view-space -> world-relative-to-light-position
        let view_to_light_local = Mat4::from_translation(-light.position) * inv_cam_view;
        write_mat4_rows(&mut rows, 13, view_to_light_local, 3);
    }

    let spec = if light.specular_enabled {
        let g = eval_env.local_specular_gain_sq;
        [diff[0] * g, diff[1] * g, diff[2] * g, 0.0]
    } else {
        [0.0; 4]
    };

    if let Some((p0_view, d_view, inv_d_len_sq)) = line_endpoints {
        rows[0] = [p0_view.x, p0_view.y, p0_view.z, 0.0];
        rows[1] = [d_view.x, d_view.y, d_view.z, 0.0];
        rows[4] = [inv_d_len_sq, 0.0, inv_range_sq, light.attenuation_scale];
        // `linelighting VS[0]` clamps unit cube vertices to `[cb0[5].xyz, cb0[6].xyz]`.
        rows[5] = [-10000.0; 4];
        rows[6] = [10000.0; 4];
    } else {
        let dir_view = (view * Vec4::from((world_dir, 0.0)))
            .truncate()
            .normalize_or(Vec3::NEG_Y);
        rows[0] = [pos_view.x, pos_view.y, pos_view.z, 0.0];
        rows[1] = [dir_view.x, dir_view.y, dir_view.z, 0.0];
        rows[4] = [
            cos_inner_spot,
            cos_outer_spot,
            inv_range_sq,
            light.attenuation_scale,
        ];
        rows[5] = [
            10000.0,
            10000.0,
            light.effective_range,
            if light.shape == SceneLightShape::Flat {
                1.0
            } else {
                10000.0
            },
        ];
        rows[6] = [-10000.0; 4];
    }
    if light.shape == SceneLightShape::Flat {
        // 0x1402d0530..548. Plane PS rejects ray lengths beyond the authored local +Z bound.
        rows[5][2] = light.clip_bounds.max.z;
        rows[5][3] = light.clip_bounds.max.z / light.effective_range;
    }
    rows[2] = diff;
    rows[3] = spec;

    if light.shape != SceneLightShape::Flat
        && let Some(slot) = tier0_slot
        && slot < 4
    {
        rows[8][slot] = 1.0;
    }

    // m_WorldViewProjectionMatrix (`cb0[20..23]` in volume VS): transforms 3D light volume mesh vertices
    write_mat4_rows(&mut rows, 20, vol_wvp, 4);

    // m_LightFadeValueStatic (`cb2[24].x`): `lerp(shadow, 1.0, fade)`
    rows[24] = [shadow_fade, 0.0, 0.0, 0.0];

    let mut out = [0u8; 400];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs 96B (`3 * { float4 dir_view; float4 color_sq; }`) `g_FakeSpecularParam` for `directionallighting.shpk` PS[3/6/9].
pub fn pack_fake_specular_param(
    dirs_world: &[[f32; 3]; 3],
    colors_sq: &[[f32; 3]; 3],
    view: Mat4,
) -> [u8; 96] {
    let mut rows = [[0.0f32; 4]; 6];
    for i in 0..3 {
        let w = Vec3::from(dirs_world[i]);
        let dv = -(view * Vec4::from((w, 0.0)))
            .truncate()
            .normalize_or(Vec3::Y);
        rows[i * 2] = [dv.x, dv.y, dv.z, 0.0];
        rows[i * 2 + 1] = [colors_sq[i][0], colors_sq[i][1], colors_sq[i][2], 0.0];
    }
    let mut out = [0u8; 96];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(crate) fn compute_light_scissor(
    pos_view: Vec3,
    range: f32,
    proj: Mat4,
    near: f32,
    width: u32,
    height: u32,
) -> Option<ScissorRect> {
    if pos_view.z - range > -near {
        return None;
    }
    if pos_view.z + range >= -(near + 0.05) {
        return Some(ScissorRect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        });
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sx in [-range, range] {
        for sy in [-range, range] {
            for sz in [-range, range] {
                let p = pos_view + Vec3::new(sx, sy, sz);
                let clip = proj * Vec4::from((p, 1.0));
                if clip.w > 1e-4 {
                    let nx = clip.x / clip.w;
                    let ny = clip.y / clip.w;
                    min_x = min_x.min(nx);
                    max_x = max_x.max(nx);
                    min_y = min_y.min(ny);
                    max_y = max_y.max(ny);
                }
            }
        }
    }
    if !min_x.is_finite() || max_x < -1.0 || min_x > 1.0 || max_y < -1.0 || min_y > 1.0 {
        return None;
    }

    let w = width as f32;
    let h = height as f32;
    let left = ((min_x * 0.5 + 0.5) * w).floor().clamp(0.0, w) as i32;
    let right = ((max_x * 0.5 + 0.5) * w).ceil().clamp(0.0, w) as i32;
    let top = ((0.5 - max_y * 0.5) * h).floor().clamp(0.0, h) as i32;
    let bottom = ((0.5 - min_y * 0.5) * h).ceil().clamp(0.0, h) as i32;
    if right <= left || bottom <= top {
        return None;
    }
    Some(ScissorRect {
        left,
        top,
        right,
        bottom,
    })
}

#[cfg(test)]
pub fn pack_ambient_param_array(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    has_cubemap: bool,
) -> [u8; 12352] {
    pack_ambient_param_array_with_loc(zone_env, eval_env, view, level_scale, has_cubemap, 0)
}

/// Packs the 160-byte (`10 * float4`) `g_AmbientParam` (`AMBIENT_LIGHT`) used by forward shaders
/// such as `water.shpk PS[2]/PS[5]/PS[6]`: `param[0..6]` (no array header) + `skySh[6..9]` + `[skyShRecipScale, envLocPrev, interpRate, invAmbScale]`.
pub fn pack_ambient_param_single(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    has_cubemap: bool,
    env_location_index: u32,
) -> [u8; 160] {
    let env_level = 0.1 + 0.9 * level_scale;
    let sh = ambient_sh_for_zone(zone_env, eval_env, view, env_level);
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };
    let param_rows = build_ambient_light_param_rows(
        sh,
        eval_env,
        view,
        zone_env.active.sky_vis_sh_l0,
        has_cubemap,
        env_location_index,
        bake_light_rate,
    );
    let sky_header = build_ambient_sky_header(zone_env, eval_env, view, level_scale, 1);
    let mut rows = [[0.0f32; 4]; 10];
    rows[0..6].copy_from_slice(&param_rows);
    rows[6..9].copy_from_slice(&sky_header[1..4]);
    rows[9] = [
        sky_header[0][1],
        env_location_index as f32,
        0.0,
        1.0 / eval_env.ambient_scale.max(0.01),
    ];
    let mut out = [0u8; 160];
    out.copy_from_slice(cast_slice(&rows));
    out
}

#[cfg(test)]
pub fn pack_ambient_param_array_with_loc(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    has_cubemap: bool,
    env_location_index: u32,
) -> [u8; 12352] {
    let env_level = 0.1 + 0.9 * level_scale;
    let sh = ambient_sh_for_zone(zone_env, eval_env, view, env_level);
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };
    let mut rows = [[0.0f32; 4]; 772];
    let header = build_ambient_sky_header(zone_env, eval_env, view, level_scale, 1);
    rows[0..4].copy_from_slice(&header);
    let params = build_ambient_light_param_rows(
        sh,
        eval_env,
        view,
        zone_env.active.sky_vis_sh_l0,
        has_cubemap,
        env_location_index,
        bake_light_rate,
    );
    write_ambient_volume(
        &mut rows,
        0,
        params,
        None,
        zone_env.lvb_environment.map_or(1.0, |g| g.ssao_mask),
    );
    let mut out = [0u8; 12352];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs multi-volume `g_AmbientParamArray` (`cb2` of `bg_composite.shpk PS[0]`):
/// up to 63 finite `EnvSpace` OBBs sorted by descending priority in slots `0..N-1`, plus the
/// global infinite fallback in slot `paramNum - 1` (`max 64` volumes total).
pub fn pack_ambient_param_array_multi(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    reflection_mapping: &crate::renderer::gpu_cache::EnvSlicePlan,
    default_env_location_index: u32,
    eorzea_hour: f32,
) -> [u8; 12352] {
    let mut finite: Vec<&crate::assets::env::ZoneEnvSpace> = zone_env
        .env_spaces
        .iter()
        .filter(|s| s.is_finite_volume())
        .collect();
    finite.sort_by(|a, b| b.sort_priority().total_cmp(&a.sort_priority()));
    finite.truncate(63);

    let env_level = 0.1 + 0.9 * level_scale;
    let global_sh = ambient_sh_for_zone(zone_env, eval_env, view, env_level);
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };

    let param_num = (finite.len() + 1) as u32;
    let mut rows = [[0.0f32; 4]; 772];
    let header = build_ambient_sky_header(zone_env, eval_env, view, level_scale, param_num);
    rows[0..4].copy_from_slice(&header);

    let inv_view = view.inverse();
    let day_time_sec = eorzea_hour.rem_euclid(24.0) * 3600.0;
    for (slot, sp) in finite.iter().enumerate() {
        let sh = if global_sh.fixed_color.is_none() && sp.has_baked_amb {
            AmbientShaderLight {
                rgb: sp.sample_amb_sh(day_time_sec),
                ..global_sh
            }
        } else {
            global_sh
        };
        let vis_l0 = if sp.has_baked_amb && sp.sky_vis_sh_l0 > 0.0 {
            sp.sky_vis_sh_l0
        } else {
            zone_env.active.sky_vis_sh_l0
        };
        let inv_mat = sp.obb_world_matrix().inverse() * inv_view;
        let he = sp.half_extents.abs().max(Vec3::splat(1e-3));
        let inv_range = |axis_he: f32| -> f32 {
            let fade_m = if sp.effective_range > 0.0 {
                sp.effective_range
            } else {
                axis_he * 0.15
            }
            .max(0.05);
            (axis_he / fade_m).clamp(1.0, 100.0)
        };
        let params = build_ambient_light_param_rows(
            sh,
            eval_env,
            view,
            vis_l0,
            reflection_mapping.has_cubemap(),
            reflection_mapping.physical(sp.env_map_slice),
            bake_light_rate,
        );
        let bounds = AmbientVolumeBounds {
            inv_matrix: inv_mat,
            inv_range: [inv_range(he.x), inv_range(he.y), inv_range(he.z)],
            priority: sp.sort_priority(),
            shape: sp.shape.max(1) as u32,
        };
        write_ambient_volume(&mut rows, slot, params, Some(bounds), sp.ssao_mask);
    }

    let params = build_ambient_light_param_rows(
        global_sh,
        eval_env,
        view,
        zone_env.active.sky_vis_sh_l0,
        reflection_mapping.has_cubemap(),
        reflection_mapping.physical(default_env_location_index),
        bake_light_rate,
    );
    write_ambient_volume(
        &mut rows,
        finite.len(),
        params,
        None,
        zone_env.lvb_environment.map_or(1.0, |g| g.ssao_mask),
    );
    let mut out = [0u8; 12352];
    out.copy_from_slice(cast_slice(&rows));
    out
}
