use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Foundation::RECT;

use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::renderer::camera::{Camera, write_mat4_rows};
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

pub(super) fn pack_directional_light_param(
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

/// Packs the 304-byte (`19 * float4`) `g_WaterParameter` constant buffer used by `water.shpk`.
#[cfg(test)]
pub fn pack_water_parameter(w: f32, h: f32, elapsed_sec: f32) -> [u8; 304] {
    pack_water_parameter_ex(w, h, elapsed_sec, false)
}

#[cfg(test)]
pub fn pack_water_parameter_ex(
    w: f32,
    h: f32,
    elapsed_sec: f32,
    ssr_enabled: bool,
) -> [u8; 304] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let mut rows = [[0.0f32; 4]; 19];
    rows[0] = [elapsed_sec, elapsed_sec, 0.0, 0.0]; // m_WavingParam
    rows[1] = [w, h, inv_w, inv_h]; // m_GBufferSize
    rows[2] = [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h]; // m_GBufferPixelSize
    rows[3] = [w, h, inv_w, inv_h]; // m_RenderTargetSize
    rows[4] = [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h]; // m_RenderTargetPixelSize
    rows[5] = [2.0 * inv_w, 2.0 * inv_h, inv_w, inv_h]; // m_HalfViewPositionPixelSize
    rows[6] = if ssr_enabled {
        [1.0, 1.0, 0.0, 0.0]
    } else {
        [0.0; 4]
    }; // m_RLRParam
    rows[7] = [1.0 / 128.0, 1.0 / 128.0, 128.0, 128.0]; // m_NoiseSize (-noise.tex 128x128)
    rows[10] = [1.0, 1.0, 1.0, 1.0]; // m_WaveletAlpha
    rows[13] = [1.0, 1.0, 1.0, 1.0]; // m_Roughness
    rows[15] = [1.0, 1.0, 1.0, 1.0]; // m_Misc
    rows[16] = [0.28, 1.0, 1.0, 0.04]; // m_UnderCausticsParam
    rows[17] = [0.28, 1.0, 0.5, 0.03]; // m_UpperCausticsParam
    rows[18] = [1.0, 1.0, 1.0, 1.0]; // m_DynamicViewportResolution
    let mut out = [0u8; 304];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs dynamic `g_WaterParameter` driven by `EvaluatedEnv` (time-of-day sunlight/ambient,
/// wind, wetness, fog) and interior `light_level` scale for `water.shpk` & `watercaustics.shpk`.
pub fn pack_water_parameter_dynamic(
    w: f32,
    h: f32,
    elapsed_sec: f32,
    ssr_enabled: bool,
    eval_env: &EvaluatedEnv,
    level_scale: f32,
) -> [u8; 304] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let mut rows = [[0.0f32; 4]; 19];
    rows[0] = [elapsed_sec, elapsed_sec, 0.0, 0.0]; // m_WavingParam
    rows[1] = [w, h, inv_w, inv_h]; // m_GBufferSize
    rows[2] = [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h]; // m_GBufferPixelSize
    rows[3] = [w, h, inv_w, inv_h]; // m_RenderTargetSize
    rows[4] = [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h]; // m_RenderTargetPixelSize
    rows[5] = [2.0 * inv_w, 2.0 * inv_h, inv_w, inv_h]; // m_HalfViewPositionPixelSize
    rows[6] = if ssr_enabled {
        [1.0, 1.0, 0.0, 0.0]
    } else {
        [0.0; 4]
    }; // m_RLRParam
    rows[7] = [1.0 / 128.0, 1.0 / 128.0, 128.0, 128.0]; // m_NoiseSize (-noise.tex 128x128)
    let wind_fac = (0.65 + 0.35 * eval_env.wind_strength).clamp(0.5, 1.5);
    rows[10] = [wind_fac, wind_fac, 1.0, 1.0]; // m_WaveletAlpha
    rows[13] = [1.0 + eval_env.wetness_0.clamp(0.0, 1.0) * 0.15, 1.0, 1.0, 1.0]; // m_Roughness
    rows[14] = [
        eval_env.fog.fog_color[0],
        eval_env.fog.fog_color[1],
        eval_env.fog.fog_color[2],
        if eval_env.fog_enabled {
            eval_env.fog.fog_intensity_0
        } else {
            0.0
        },
    ]; // m_FogColor
    rows[15] = [1.0, 1.0, 1.0, 1.0]; // m_Misc
    let env_lvl = (0.1 + 0.9 * level_scale).clamp(0.1, 1.0);
    let sun_tint = [
        eval_env.dir_light_color_sq[0].clamp(0.15, 1.5),
        eval_env.dir_light_color_sq[1].clamp(0.15, 1.5),
        eval_env.dir_light_color_sq[2].clamp(0.15, 1.5),
    ];
    let amb_luma = (eval_env.amb_sh_r[3] + eval_env.amb_sh_g[3] + eval_env.amb_sh_b[3])
        .clamp(0.15, 1.2);
    let upper_gain = (0.35 + 0.45 * eval_env.daylight_factor) * env_lvl * (0.6 + 0.4 * amb_luma);
    rows[16] = [0.28, 1.0, (0.75 + 0.55 * env_lvl).clamp(0.35, 1.4), 0.04]; // m_UnderCausticsParam
    rows[17] = [
        sun_tint[0] * upper_gain,
        sun_tint[1] * upper_gain,
        sun_tint[2] * upper_gain,
        0.03,
    ]; // m_UpperCausticsParam
    rows[18] = [1.0, 1.0, 1.0, 1.0]; // m_DynamicViewportResolution
    let mut out = [0u8; 304];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs 32-byte `g_CausticsMaterialParameter` (`cb1` of `watercaustics.shpk PS[1]`).
pub fn pack_caustics_material_param(
    refract_rgb: [f32; 3],
    bright_power: f32,
    dark_power: f32,
) -> [u8; 32] {
    let rows = [
        [
            refract_rgb[0].clamp(0.0, 2.0),
            refract_rgb[1].clamp(0.0, 2.0),
            refract_rgb[2].clamp(0.0, 2.0),
            bright_power.clamp(0.0, 2.0),
        ],
        [dark_power.clamp(0.0, 2.0), 0.0, 0.0, 0.0],
    ];
    let mut out = [0u8; 32];
    out.copy_from_slice(cast_slice(&rows));
    out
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
        view,
        inv_cam_view,
        vol_wvp,
        scale,
        shadow_fade,
        None,
    )
}

#[expect(clippy::too_many_arguments, reason = "remediation: preserve the local-light shader parameter packing inputs")]
pub fn pack_local_light_param_with_slot(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    inv_cam_view: Mat4,
    vol_wvp: Mat4,
    scale: f32,
    shadow_fade: f32,
    tier0_slot: Option<usize>,
) -> [u8; 400] {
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
    let cos_outer_spot = (outer_deg * 0.5).to_radians().cos().min(cos_inner_spot - 1e-4);
    let inv_range_sq = 1.0 / (light.effective_range * light.effective_range).max(0.01);

    let mut line_endpoints: Option<(Vec3, Vec3, f32)> = None;

    if light.shape == SceneLightShape::Flat {
        let px = light.world.x_axis.truncate().normalize_or(Vec3::X);
        let py = light.world.y_axis.truncate().normalize_or(Vec3::Y);
        let pz = light.world.z_axis.truncate().normalize_or(Vec3::Z);
        let plane_world = Mat4::from_cols(
            px.extend(0.0),
            py.extend(0.0),
            pz.extend(0.0),
            light.position.extend(1.0),
        );
        let (ray_local, wd, incidence_cos, m_world_skew) = compute_plane_skew(light, eval_env);
        world_dir = wd;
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
        write_mat4_rows(&mut rows, 10, plane_inv, 3);
        let m_box = Mat4::from_translation(light.position)
            * Mat4::from_mat3(m_world_skew)
            * Mat4::from_scale(Vec3::new(sx + 2.0 * f, sy + 2.0 * f, light.effective_range));
        let box_inv = (view * m_box).inverse();
        write_mat4_rows(&mut rows, 13, box_inv, 3);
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
        rows[4] = [cos_inner_spot, cos_outer_spot, inv_range_sq, light.attenuation_scale];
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
        let dv = -(view * Vec4::from((w, 0.0))).truncate().normalize_or(Vec3::Y);
        rows[i * 2] = [dv.x, dv.y, dv.z, 0.0];
        rows[i * 2 + 1] = [colors_sq[i][0], colors_sq[i][1], colors_sq[i][2], 0.0];
    }
    let mut out = [0u8; 96];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(super) fn pack_directional_shadow_param(shadow_from_view: Mat4) -> [u8; 128] {
    let mut rows = [[0.0f32; 4]; 8];
    write_mat4_rows(&mut rows, 0, shadow_from_view, 4);
    rows[4] = [0.0, 0.0, 0.0, 0.0];
    rows[5] = [0.0, 0.0, 0.0, 1.0];
    let mut out = [0u8; 128];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(super) fn compute_shadow_focus_and_band(
    camera: &Camera,
    _key_dir: Vec3,
    bounds_min: Vec3,
    bounds_max: Vec3,
    territory_id: u16,
) -> (Vec3, f32, f32, f32, u8) {
    if territory_id == 0 {
        let center = 0.5 * (bounds_min + bounds_max);
        let radius = ((bounds_max - bounds_min).length() * 0.65).clamp(1.2, 16.0);
        (center, radius, 8.0, 20.0, 0)
    } else {
        let focus = camera.pos + camera.forward() * 8.0;
        (focus, 20.0, 24.0, 56.0, 0)
    }
}

pub(super) fn compute_shadow_matrices_from_focus(
    focus: Vec3,
    ext: f32,
    eye_dist: f32,
    far_z: f32,
    key_dir: Vec3,
) -> (Mat4, Mat4) {
    let eye = focus + key_dir * eye_dist;
    let shadow_view = shadow_look_at_rh(eye, focus, Vec3::Z);
    let shadow_proj = shadow_ortho_rh(-ext, ext, -ext, ext, 0.25, far_z);
    (shadow_view, shadow_proj)
}

fn shadow_look_at_rh(eye: Vec3, focus: Vec3, up: Vec3) -> Mat4 {
    let f = (focus - eye).normalize_or(Vec3::NEG_Y);
    let ref_up = if f.cross(up).length_squared() < 1e-6 {
        Vec3::X
    } else {
        up
    };
    let s = f.cross(ref_up).normalize();
    let u = s.cross(f);
    Mat4::from_rows(
        Vec4::new(s.x, s.y, s.z, -s.dot(eye)),
        Vec4::new(u.x, u.y, u.z, -u.dot(eye)),
        Vec4::new(-f.x, -f.y, -f.z, f.dot(eye)),
        Vec4::new(0.0, 0.0, 0.0, 1.0),
    )
}

fn shadow_ortho_rh(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
    let inv_w = 1.0 / (right - left);
    let inv_h = 1.0 / (top - bottom);
    let inv_d = 1.0 / (far - near);
    Mat4::from_cols(
        Vec4::new(2.0 * inv_w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 * inv_h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -inv_d, 0.0),
        Vec4::new(
            -(right + left) * inv_w,
            -(top + bottom) * inv_h,
            -near * inv_d,
            1.0,
        ),
    )
}

pub(super) fn compute_light_scissor(
    pos_view: Vec3,
    range: f32,
    proj: Mat4,
    near: f32,
    width: u32,
    height: u32,
) -> Option<RECT> {
    if pos_view.z - range > -near {
        return None;
    }
    if pos_view.z + range >= -(near + 0.05) {
        return Some(RECT {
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
    Some(RECT {
        left,
        top,
        right,
        bottom,
    })
}

/// Packs the 48-byte `g_WavingParam` constant buffer (`bg.shpk VS #11`: `m_WindVector`, `m_UpVector`, `m_WavingParam`).
pub fn pack_waving_param(
    wind_dir_world: Vec3,
    wind_strength: f32,
    is_indoor: bool,
    view: Mat4,
    elapsed_sec: f32,
) -> [u8; 48] {
    let gust = 0.75 + 0.25 * (elapsed_sec * 0.7).sin();
    let wind_v = (view * Vec4::from((wind_dir_world.normalize_or(Vec3::X), 0.0)))
        .truncate()
        .normalize_or(Vec3::X)
        * gust;
    let up_v = (view * Vec4::new(0.0, 1.0, 0.0, 0.0))
        .truncate()
        .normalize_or(Vec3::Y);
    let amp = wind_strength.clamp(0.0, 3.0) * if is_indoor { 0.035 } else { 0.14 };
    let rows = [
        [wind_v.x, wind_v.y, wind_v.z, 0.0],
        [up_v.x, up_v.y, up_v.z, 0.0],
        [amp, amp * 1.25, 0.0, 0.0],
    ];
    let mut out = [0u8; 48];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 32-byte `g_WetnessParameter` constant buffer (`m_WorldWetnessParameter`).
pub fn pack_wetness_param(wetness_0: f32, wetness_1: f32) -> [u8; 32] {
    let rows = [
        [wetness_0.clamp(0.0, 1.0), wetness_1.clamp(0.0, 1.0), 0.0, 0.0],
        [0.0; 4],
    ];
    let mut out = [0u8; 32];
    out.copy_from_slice(cast_slice(&rows));
    out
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
    let use_indoor_override =
        zone_env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4;
    let (sh_rgb, sh_scale) = if use_indoor_override {
        (indoor_fixed_ambient_sh(eval_env, env_level), 1.0)
    } else {
        (
            (eval_env.amb_sh_r, eval_env.amb_sh_g, eval_env.amb_sh_b),
            eval_env.ambient_scale * eval_env.ambient_scale * env_level,
        )
    };
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };
    let param_rows = build_ambient_light_param_rows(
        sh_rgb,
        sh_scale,
        eval_env,
        view,
        zone_env.sky_vis_sh_l0,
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
    let use_indoor_override =
        zone_env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4;
    let (sh_rgb, sh_scale) = if use_indoor_override {
        (indoor_fixed_ambient_sh(eval_env, env_level), 1.0)
    } else {
        (
            (eval_env.amb_sh_r, eval_env.amb_sh_g, eval_env.amb_sh_b),
            eval_env.ambient_scale * eval_env.ambient_scale * env_level,
        )
    };
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };
    let mut rows = [[0.0f32; 4]; 772];
    let header = build_ambient_sky_header(zone_env, eval_env, view, level_scale, 1);
    rows[0..4].copy_from_slice(&header);
    write_ambient_volume(
        &mut rows,
        0,
        sh_rgb,
        sh_scale,
        eval_env,
        view,
        zone_env.sky_vis_sh_l0,
        has_cubemap,
        env_location_index,
        bake_light_rate,
        Mat4::IDENTITY,
        [1.0; 3],
        -10000.0,
        0,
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
    has_cubemap: bool,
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
    let use_indoor_override =
        zone_env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4;
    let indoor_sh = use_indoor_override.then(|| indoor_fixed_ambient_sh(eval_env, env_level));
    let non_override_scale = eval_env.ambient_scale * eval_env.ambient_scale * env_level;
    let bake_light_rate = if zone_env.is_indoor_housing { 0.0 } else { 1.0 };

    let param_num = (finite.len() + 1) as u32;
    let mut rows = [[0.0f32; 4]; 772];
    let header = build_ambient_sky_header(zone_env, eval_env, view, level_scale, param_num);
    rows[0..4].copy_from_slice(&header);

    let inv_view = view.inverse();
    let day_time_sec = eorzea_hour.rem_euclid(24.0) * 3600.0;
    for (slot, sp) in finite.iter().enumerate() {
        let (sh_pair, vol_scale) = if let Some(ish) = indoor_sh {
            (ish, 1.0)
        } else if sp.has_baked_amb {
            (sp.sample_amb_sh(day_time_sec), non_override_scale)
        } else {
            (
                (eval_env.amb_sh_r, eval_env.amb_sh_g, eval_env.amb_sh_b),
                non_override_scale,
            )
        };
        let vis_l0 = if sp.has_baked_amb && sp.sky_vis_sh_l0 > 0.0 {
            sp.sky_vis_sh_l0
        } else {
            zone_env.sky_vis_sh_l0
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
        write_ambient_volume(
            &mut rows,
            slot,
            sh_pair,
            vol_scale,
            eval_env,
            view,
            vis_l0,
            has_cubemap,
            sp.env_map_slice,
            bake_light_rate,
            inv_mat,
            [inv_range(he.x), inv_range(he.y), inv_range(he.z)],
            sp.sort_priority(),
            sp.shape.max(1) as u32,
        );
    }

    let (fb_sh, fb_scale) = match indoor_sh {
        Some(ish) => (ish, 1.0),
        None => (
            (eval_env.amb_sh_r, eval_env.amb_sh_g, eval_env.amb_sh_b),
            non_override_scale,
        ),
    };
    write_ambient_volume(
        &mut rows,
        finite.len(),
        fb_sh,
        fb_scale,
        eval_env,
        view,
        zone_env.sky_vis_sh_l0,
        has_cubemap,
        default_env_location_index,
        bake_light_rate,
        Mat4::IDENTITY,
        [1.0; 3],
        -10000.0,
        0,
    );

    let mut out = [0u8; 12352];
    out.copy_from_slice(cast_slice(&rows));
    out
}

const SH_C0: f32 = 0.886_227;
const SH_C1: f32 = 1.023_328;
const INV_SQRT_4_PI_NORM: f32 = std::f32::consts::FRAC_2_SQRT_PI;
const SH_AVG_L1_DIV: f32 = 1.954412;

/// Retail `EnvSimulator::Update` (`0x1400726ff..0x14007281e`) -> `AmbientSet::Evaluate` (`0x14006faf0..0x14006fbb2`):
/// when indoor fixed-ambient override (`EnvSim + 0x3A4 != 0`) is active, synthesize SH directly from
/// `extra_ambient_rgb * extra_ambient_intensity^2 * env_level` and bypass `.amb` and `ambient_scale^2`.
fn indoor_fixed_ambient_sh(eval_env: &EvaluatedEnv, env_level: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let extra_int_sq = eval_env.extra_ambient_intensity * eval_env.extra_ambient_intensity;
    let w = eval_env.extra_ambient_weight.clamp(0.0, 1.0);
    let dir = eval_env.sun_dir.normalize_or(Vec3::Y);
    let make_ch = |ch_rgb: f32| -> [f32; 4] {
        let c = (ch_rgb * extra_int_sq * env_level).max(0.0);
        let l0 = c * INV_SQRT_4_PI_NORM;
        let l1_mag = c * w * SH_AVG_L1_DIV;
        [dir.x * l1_mag, dir.y * l1_mag, dir.z * l1_mag, l0]
    };
    (
        make_ch(eval_env.extra_ambient_rgb[0]),
        make_ch(eval_env.extra_ambient_rgb[1]),
        make_ch(eval_env.extra_ambient_rgb[2]),
    )
}

fn sh_to_view_vec(view: Mat4, sh: [f32; 4], scale: f32, add_l0: f32) -> [f32; 4] {
    let d = (view * Vec4::new(sh[0], sh[1], sh[2], 0.0)).truncate();
    [
        d.x * scale * SH_C1,
        d.y * scale * SH_C1,
        d.z * scale * SH_C1,
        (sh[3] * scale + add_l0).max(0.0) * SH_C0,
    ]
}

fn max_sh_norm_3(a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> f32 {
    let n = |v: [f32; 4]| v[3].abs() + Vec3::new(v[0], v[1], v[2]).length();
    1.0f32.max(n(a)).max(n(b)).max(n(c))
}

fn build_ambient_sky_header(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    param_num: u32,
) -> [[f32; 4]; 4] {
    let amb_scale_sq = eval_env.ambient_scale * eval_env.ambient_scale;
    let env_level = 0.1 + 0.9 * level_scale;
    let extra_int_sq = eval_env.extra_ambient_intensity * eval_env.extra_ambient_intensity;
    let extra_sq = [
        eval_env.extra_ambient_rgb[0] * extra_int_sq * env_level,
        eval_env.extra_ambient_rgb[1] * extra_int_sq * env_level,
        eval_env.extra_ambient_rgb[2] * extra_int_sq * env_level,
    ];
    let mut sky_r = sh_to_view_vec(view, zone_env.sky_sh_r, amb_scale_sq * env_level, extra_sq[0]);
    let mut sky_g = sh_to_view_vec(view, zone_env.sky_sh_g, amb_scale_sq * env_level, extra_sq[1]);
    let mut sky_b = sh_to_view_vec(view, zone_env.sky_sh_b, amb_scale_sq * env_level, extra_sq[2]);
    let sky_recip = max_sh_norm_3(sky_r, sky_g, sky_b);
    for v in [&mut sky_r, &mut sky_g, &mut sky_b] {
        for x in v.iter_mut() {
            *x /= sky_recip;
        }
    }
    [
        [f32::from_bits(param_num), sky_recip, 0.0, 0.0],
        sky_r,
        sky_g,
        sky_b,
    ]
}

#[expect(clippy::too_many_arguments, reason = "remediation: group environment and reflection inputs for the ambient shader")]
fn build_ambient_light_param_rows(
    sh_rgb: ([f32; 4], [f32; 4], [f32; 4]),
    sh_scale: f32,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    sky_vis_sh_l0: f32,
    has_cubemap: bool,
    env_location_index: u32,
    bake_light_rate: f32,
) -> [[f32; 4]; 6] {
    let mut amb_r = sh_to_view_vec(view, sh_rgb.0, sh_scale, 0.0);
    let mut amb_g = sh_to_view_vec(view, sh_rgb.1, sh_scale, 0.0);
    let mut amb_b = sh_to_view_vec(view, sh_rgb.2, sh_scale, 0.0);
    let amb_recip = max_sh_norm_3(amb_r, amb_g, amb_b);
    for v in [&mut amb_r, &mut amb_g, &mut amb_b] {
        for x in v.iter_mut() {
            *x /= amb_recip;
        }
    }

    let sh_avg = |sh: [f32; 4]| -> f32 {
        ((sh[3] * sh_scale) / INV_SQRT_4_PI_NORM
            + (sh[0] + sh[1] + sh[2]) * sh_scale / SH_AVG_L1_DIV)
            .max(0.0)
    };
    let color_row = [sh_avg(sh_rgb.0), sh_avg(sh_rgb.1), sh_avg(sh_rgb.2), amb_recip];

    let slope = eval_env.ambient_attenuation * 0.001;
    let intercept = slope * eval_env.ambient_atten_param0 + 1.0;
    let atten_row = [slope, intercept, eval_env.ambient_atten_param1, 1.0];

    let x = 1.0f32;
    let lum = sky_vis_sh_l0 / INV_SQRT_4_PI_NORM;
    let refl_scale = if x > 0.001 {
        x / (x + (1.0 - x) * lum).max(1e-4)
    } else {
        x
    };
    let refl_offset = 1.0 - refl_scale;
    let loc_idx = env_location_index as f32;
    let refl_row = if has_cubemap {
        [refl_scale, refl_offset, bake_light_rate, loc_idx]
    } else {
        [0.0, 1.0, 0.0, loc_idx]
    };

    [amb_r, amb_g, amb_b, color_row, atten_row, refl_row]
}

#[expect(clippy::too_many_arguments, reason = "remediation: preserve the row, transform and scale inputs of the ambient volume ABI")]
fn write_ambient_volume(
    rows: &mut [[f32; 4]; 772],
    slot: usize,
    sh_rgb: ([f32; 4], [f32; 4], [f32; 4]),
    sh_scale: f32,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    sky_vis_sh_l0: f32,
    has_cubemap: bool,
    env_location_index: u32,
    bake_light_rate: f32,
    inv_matrix: Mat4,
    inv_range: [f32; 3],
    priority: f32,
    env_space_type: u32,
) {
    let base = 4 + slot * 12;
    let param_rows = build_ambient_light_param_rows(
        sh_rgb,
        sh_scale,
        eval_env,
        view,
        sky_vis_sh_l0,
        has_cubemap,
        env_location_index,
        bake_light_rate,
    );
    rows[base..base + 6].copy_from_slice(&param_rows);

    write_mat4_rows(rows, base + 6, inv_matrix, 3);
    rows[base + 9] = [inv_range[0], inv_range[1], inv_range[2], inv_range[0]];
    rows[base + 10] = [
        inv_range[1],
        inv_range[2],
        priority,
        f32::from_bits(env_space_type),
    ];
    rows[base + 11] = [1.0, 1.0, 0.0, 0.0];
}
