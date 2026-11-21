use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Foundation::RECT;

use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::renderer::camera::{Camera, write_mat4_rows};
use crate::renderer::omni_shadow::compute_flat_window_ray;
use crate::scene::{SceneLight, SceneLightShape};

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
pub fn pack_water_parameter(w: f32, h: f32, elapsed_sec: f32) -> [u8; 304] {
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
    rows[7] = [1.0 / 64.0, 1.0 / 64.0, 64.0, 64.0]; // m_NoiseSize
    rows[13] = [1.0, 1.0, 1.0, 1.0]; // m_Roughness
    rows[15] = [1.0, 1.0, 1.0, 1.0]; // m_Misc
    rows[16] = [0.28, 1.0, 1.0, 0.04]; // m_UnderCausticsParam
    rows[17] = [0.28, 1.0, 0.5, 0.03]; // m_UpperCausticsParam
    rows[18] = [1.0, 1.0, 1.0, 1.0]; // m_DynamicViewportResolution
    let mut out = [0u8; 304];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(super) fn pack_local_light_param(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    inv_cam_view: Mat4,
    vol_wvp: Mat4,
    scale: f32,
    shadow_fade: f32,
) -> [u8; 400] {
    let mut rows = [[0.0f32; 4]; 25];
    let pos_view = (view * Vec4::from((light.position, 1.0))).truncate();
    let mut world_dir = light.direction;

    let diff = [
        light.color_linear[0] * light.intensity * scale,
        light.color_linear[1] * light.intensity * scale,
        light.color_linear[2] * light.intensity * scale,
        0.0,
    ];
    let spec = if light.specular_enabled {
        diff
    } else {
        [0.0; 4]
    };

    let inner_deg = light.spot_angle_deg.clamp(1.0, 178.0);
    let outer_deg =
        (inner_deg + light.spot_cone_falloff_deg.max(0.5)).clamp(inner_deg + 0.5, 179.0);
    let cos_inner_spot = (inner_deg * 0.5).to_radians().cos();
    let cos_outer_spot = (outer_deg * 0.5).to_radians().cos().min(cos_inner_spot - 1e-4);
    let inv_range_sq = 1.0 / (light.effective_range * light.effective_range).max(0.01);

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
        let (ray_local, wd) = compute_flat_window_ray(light, eval_env);
        world_dir = wd;
        rows[7] = [4.0, 4.0, 0.0, 0.0];
        rows[8] = [
            0.5 / light.plane_extents[0].max(0.25),
            0.5 / light.plane_extents[1].max(0.25),
            0.0,
            0.0,
        ];
        rows[9] = [ray_local.x, ray_local.y, ray_local.z, 0.0];
        let plane_inv = (view * plane_world).inverse();
        write_mat4_rows(&mut rows, 10, plane_inv, 3);
    }

    let dir_view = (view * Vec4::from((world_dir, 0.0)))
        .truncate()
        .normalize_or(Vec3::NEG_Y);

    rows[0] = [pos_view.x, pos_view.y, pos_view.z, 0.0];
    rows[1] = [dir_view.x, dir_view.y, dir_view.z, 0.0];
    rows[2] = diff;
    rows[3] = spec;
    rows[4] = [cos_inner_spot, cos_outer_spot, inv_range_sq, light.attenuation_scale];
    rows[5] = [10000.0, 10000.0, light.effective_range, 10000.0];
    rows[6] = [-10000.0; 4];

    // m_WorldViewInversMatrix (`cb2[13..15]`): view-space -> world-relative-to-light-position
    let view_to_light_local = Mat4::from_translation(-light.position) * inv_cam_view;
    write_mat4_rows(&mut rows, 13, view_to_light_local, 3);

    // m_WorldViewProjectionMatrix (`cb0[20..23]` in `VS[2]`): transforms 3D light volume mesh vertices
    write_mat4_rows(&mut rows, 20, vol_wvp, 4);

    // m_LightFadeValueStatic (`cb2[24].x`): `lerp(shadow, 1.0, fade)`
    rows[24] = [shadow_fade, 0.0, 0.0, 0.0];

    let mut out = [0u8; 400];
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
    key_dir: Vec3,
    bounds_min: Vec3,
    bounds_max: Vec3,
    territory_id: u16,
) -> (Vec3, f32, f32, f32, u8) {
    if territory_id == 0 {
        let center = 0.5 * (bounds_min + bounds_max);
        let radius = ((bounds_max - bounds_min).length() * 0.65).clamp(1.2, 16.0);
        (center, radius, 8.0, 20.0, 0)
    } else {
        let f_xz = camera.pos + camera.forward() * 6.5;
        let (focus_y, y_ceil, band) = if camera.pos.y < -0.5 {
            (-4.5, -1.6, 0u8)
        } else if camera.pos.y < 6.8 {
            (2.0, 4.6, 1u8)
        } else {
            (9.0, 12.0, 2u8)
        };
        let focus = Vec3::new(f_xz.x, focus_y, f_xz.z);
        // Place near plane just below ceiling height y_ceil so overhead ceiling/roof slabs clip out.
        let dist = ((y_ceil - focus.y) / key_dir.y.max(0.2)).max(2.0);
        (focus, 16.0, dist, dist + 14.0, band)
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

pub(super) fn pack_ambient_param_array(
    zone_env: &ZoneEnvironment,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    level_scale: f32,
    has_cubemap: bool,
) -> [u8; 12352] {
    let mut out = [0u8; 12352];
    let mut prefix = [[0.0f32; 4]; 16];
    // `bg_composite.shpk` natively multiplies ambient/sky SH by GBuffer `m_SkyVisibility`,
    // while night `ambient_attenuation` (2.0 in `genv_h1i0.envb`) dims ambient indirect bounce.
    let night_atten = 1.0 / (1.0 + 0.28 * eval_env.ambient_attenuation.max(0.0));
    let scale = eval_env.ambient_scale * night_atten;

    let sh_view = |sh: [f32; 4], add_l0: f32| -> [f32; 4] {
        let d = (view * Vec4::new(sh[0], sh[1], sh[2], 0.0)).truncate();
        [
            d.x * scale,
            d.y * scale,
            d.z * scale,
            (sh[3] * scale + add_l0).max(0.0),
        ]
    };

    let extra = [
        eval_env.extra_ambient_rgb[0] * eval_env.extra_ambient_intensity,
        eval_env.extra_ambient_rgb[1] * eval_env.extra_ambient_intensity,
        eval_env.extra_ambient_rgb[2] * eval_env.extra_ambient_intensity,
    ];
    prefix[0] = [f32::from_bits(1), 1.0, 0.0, 0.0];
    prefix[1] = sh_view(zone_env.sky_sh_r, extra[0] * 0.16);
    prefix[2] = sh_view(zone_env.sky_sh_g, extra[1] * 0.16);
    prefix[3] = sh_view(zone_env.sky_sh_b, extra[2] * 0.16);
    prefix[4] = sh_view(zone_env.ambient_sh_r, 0.012 + extra[0] * 0.07);
    prefix[5] = sh_view(zone_env.ambient_sh_g, 0.012 + extra[1] * 0.07);
    prefix[6] = sh_view(zone_env.ambient_sh_b, 0.012 + extra[2] * 0.07);

    prefix[7] = [0.0, 0.0, 0.0, 1.0];
    prefix[8] = [0.0, 1.0, 0.0, 1.0];
    prefix[9] = if has_cubemap {
        [
            eval_env.reflection_intensity
                * (0.25 + 0.75 * level_scale)
                * (0.55 + 0.45 * eval_env.daylight_factor),
            0.0,
            1.0,
            0.0,
        ]
    } else {
        [0.0, 1.0, 0.0, 0.0]
    };
    prefix[10] = [1.0, 0.0, 0.0, 0.0];
    prefix[11] = [0.0, 1.0, 0.0, 0.0];
    prefix[12] = [0.0, 0.0, 1.0, 0.0];
    prefix[13] = [1.0, 1.0, 1.0, 1.0];
    prefix[14] = [1.0, 1.0, -10000.0, 0.0];
    prefix[15] = [1.0, 1.0, 0.0, 0.0];

    out[..256].copy_from_slice(cast_slice(&prefix));
    out
}
