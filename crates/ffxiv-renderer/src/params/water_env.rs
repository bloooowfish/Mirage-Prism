use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};

use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::renderer::camera::write_mat4_rows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScissorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

fn init_water_rows(w: f32, h: f32, elapsed_sec: f32, ssr_enabled: bool) -> [[f32; 4]; 19] {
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
    rows[15] = [1.0, 1.0, 1.0, 1.0]; // m_Misc
    rows[18] = [1.0, 1.0, 1.0, 1.0]; // m_DynamicViewportResolution
    rows
}

/// Packs the 304-byte (`19 * float4`) `g_WaterParameter` constant buffer used by `water.shpk`.
#[cfg(test)]
pub fn pack_water_parameter(w: f32, h: f32, elapsed_sec: f32) -> [u8; 304] {
    pack_water_parameter_ex(w, h, elapsed_sec, false)
}

#[cfg(test)]
pub fn pack_water_parameter_ex(w: f32, h: f32, elapsed_sec: f32, ssr_enabled: bool) -> [u8; 304] {
    let mut rows = init_water_rows(w, h, elapsed_sec, ssr_enabled);
    rows[10] = [1.0, 1.0, 1.0, 1.0]; // m_WaveletAlpha
    rows[13] = [1.0, 1.0, 1.0, 1.0]; // m_Roughness
    rows[16] = [0.28, 1.0, 1.0, 0.04]; // m_UnderCausticsParam
    rows[17] = [0.28, 1.0, 0.5, 0.03]; // m_UpperCausticsParam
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
    let mut rows = init_water_rows(w, h, elapsed_sec, ssr_enabled);
    let wind_fac = (0.65 + 0.35 * eval_env.wind_strength).clamp(0.5, 1.5);
    rows[10] = [wind_fac, wind_fac, 1.0, 1.0]; // m_WaveletAlpha
    rows[13] = [
        1.0 + eval_env.wetness_0.clamp(0.0, 1.0) * 0.15,
        1.0,
        1.0,
        1.0,
    ]; // m_Roughness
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
    let env_lvl = (0.1 + 0.9 * level_scale).clamp(0.1, 1.0);
    let sun_tint = [
        eval_env.dir_light_color_sq[0].clamp(0.15, 1.5),
        eval_env.dir_light_color_sq[1].clamp(0.15, 1.5),
        eval_env.dir_light_color_sq[2].clamp(0.15, 1.5),
    ];
    let amb_luma =
        (eval_env.amb_sh_r[3] + eval_env.amb_sh_g[3] + eval_env.amb_sh_b[3]).clamp(0.15, 1.2);
    let upper_gain = (0.35 + 0.45 * eval_env.daylight_factor) * env_lvl * (0.6 + 0.4 * amb_luma);
    rows[16] = [0.28, 1.0, (0.75 + 0.55 * env_lvl).clamp(0.35, 1.4), 0.04]; // m_UnderCausticsParam
    rows[17] = [
        sun_tint[0] * upper_gain,
        sun_tint[1] * upper_gain,
        sun_tint[2] * upper_gain,
        0.03,
    ]; // m_UpperCausticsParam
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
        [
            wetness_0.clamp(0.0, 1.0),
            wetness_1.clamp(0.0, 1.0),
            0.0,
            0.0,
        ],
        [0.0; 4],
    ];
    let mut out = [0u8; 32];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 64-byte (`4 * float4`) `g_AmbientExtra` constant buffer (`cb_ambient_extra_water`)
/// consumed by `water.shpk` (`PS[2]/PS[5]/PS[6]`), matching retail `sub_140074D90:1146-1213` ->
/// `sub_1402705C0:375-404`:
/// - `row 0`: `[view_dir.x, view_dir.y, view_dir.z, 0.75 (Sun) | 0.25 (Moon)]`
/// - `row 1`: `[color.r, color.g, color.b, 6.0 (Sun) | 3.0 (Moon)]` (`[0; 3]` indoors)
/// - `row 2`: `[5.0, 1500.0, -4.0, -1499.0]` (Sun/indoor) or `[5.0, 750.0, -4.0, -749.0]` (Moon)
/// - `row 3`: `[1.0 - 0.5 * dir_world.y^2, 0.0, 0.0, 0.0]`
pub fn pack_ambient_extra_water(view: Mat4, eval_env: &EvaluatedEnv) -> [u8; 64] {
    let dir_world = eval_env.sun_dir.normalize_or(Vec3::Y);
    let dir_view = (view * Vec4::from((dir_world, 0.0)))
        .truncate()
        .normalize_or(Vec3::Y);
    let has_key_light = eval_env.key_light_intensity > 1e-6
        && eval_env.dir_light_color_sq.iter().any(|&c| c > 1e-9);
    // Retail keeps Sun specular parameters (v282 = 1) with zeroed color when neither sun nor moon
    // emits light (e.g., indoor housing where sun = moon = 0).
    let use_sun = eval_env.is_day || !has_key_light;
    let color = if has_key_light {
        [
            eval_env.dir_light_color_sq[0].max(0.0),
            eval_env.dir_light_color_sq[1].max(0.0),
            eval_env.dir_light_color_sq[2].max(0.0),
        ]
    } else {
        [0.0; 3]
    };
    let rows: [[f32; 4]; 4] = [
        [
            dir_view.x,
            dir_view.y,
            dir_view.z,
            if use_sun { 0.75 } else { 0.25 },
        ],
        [
            color[0],
            color[1],
            color[2],
            if use_sun { 6.0 } else { 3.0 },
        ],
        if use_sun {
            [5.0, 1500.0, -4.0, -1499.0]
        } else {
            [5.0, 750.0, -4.0, -749.0]
        },
        [1.0 - 0.5 * dir_world.y * dir_world.y, 0.0, 0.0, 0.0],
    ];
    let mut out = [0u8; 64];
    out.copy_from_slice(cast_slice(&rows));
    out
}

const SH_C0: f32 = 0.886_227;
const SH_C1: f32 = 1.023_328;
const INV_SQRT_4_PI_NORM: f32 = std::f32::consts::FRAC_2_SQRT_PI;
const SH_AVG_L1_DIV: f32 = 1.954412;

#[derive(Clone, Copy)]
pub(super) struct AmbientShaderLight {
    pub(super) rgb: ([f32; 4], [f32; 4], [f32; 4]),
    pub(super) scale: f32,
    pub(super) fixed_color: Option<[f32; 3]>,
}

pub(super) fn ambient_sh_for_zone(
    zone: &ZoneEnvironment,
    env: &EvaluatedEnv,
    view: Mat4,
    level: f32,
) -> AmbientShaderLight {
    let fixed = zone.lvb_environment.map_or(
        zone.is_indoor_housing && env.extra_ambient_intensity > 1e-4,
        |g| g.fixed_ambient,
    );
    if !fixed {
        return AmbientShaderLight {
            rgb: (env.amb_sh_r, env.amb_sh_g, env.amb_sh_b),
            scale: env.ambient_scale.powi(2) * level,
            fixed_color: None,
        };
    }

    let dir = view
        .inverse()
        .transform_vector3(Vec3::Z)
        .normalize_or(Vec3::Z);
    let w = env.extra_ambient_weight.clamp(0.0, 1.0);
    let c = env
        .extra_ambient_rgb
        .map(|v| (v * env.extra_ambient_intensity.powi(2) * level).max(0.0));
    let [r, g, b] = c.map(|v| {
        let l1 = dir * (v * w * SH_AVG_L1_DIV);
        [l1.x, l1.y, l1.z, v * INV_SQRT_4_PI_NORM]
    });
    let average = fixed_sh_average(dir, w);
    AmbientShaderLight {
        rgb: (r, g, b),
        scale: 1.0,
        fixed_color: Some(c.map(|v| v * average)),
    }
}

/// Cardinal-axis evaluation of the retail SH9 matrix (0x140086970). Mixed quadratic
/// terms vanish on these axes; the diagonal L2 terms still affect the weighted mean.
fn fixed_sh_average(dir: Vec3, weight: f32) -> f32 {
    let l2_z = 1.261_566 * (3.0 * dir.z * dir.z - 1.0) * weight;
    let l2_xy = 2.185_097 * (dir.x * dir.x - dir.y * dir.y) * weight;
    let center = SH_C0 * INV_SQRT_4_PI_NORM - 0.247_708 * l2_z;
    let diagonal = Vec3::new(0.429_043 * l2_xy, -0.511_664 * l2_xy, 0.743_125 * l2_z);
    let linear = dir * (SH_C1 * SH_AVG_L1_DIV * weight);
    let positive = center + diagonal + linear;
    let negative = center + diagonal - linear;
    let sum = (positive + negative).element_sum();
    if sum > 0.0 {
        (positive.length_squared() + negative.length_squared()) / sum
    } else {
        0.0
    }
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

pub(super) fn build_ambient_sky_header(
    _zone_env: &ZoneEnvironment,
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
    let mut sky_r = sh_to_view_vec(
        view,
        eval_env.sky_sh_r,
        amb_scale_sq * env_level,
        extra_sq[0],
    );
    let mut sky_g = sh_to_view_vec(
        view,
        eval_env.sky_sh_g,
        amb_scale_sq * env_level,
        extra_sq[1],
    );
    let mut sky_b = sh_to_view_vec(
        view,
        eval_env.sky_sh_b,
        amb_scale_sq * env_level,
        extra_sq[2],
    );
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

pub(super) fn build_ambient_light_param_rows(
    sh: AmbientShaderLight,
    eval_env: &EvaluatedEnv,
    view: Mat4,
    sky_vis_sh_l0: f32,
    has_cubemap: bool,
    env_location_index: u32,
    bake_light_rate: f32,
) -> [[f32; 4]; 6] {
    let sh_rgb = sh.rgb;
    let sh_scale = sh.scale;
    let mut amb_r = sh_to_view_vec(view, sh_rgb.0, sh_scale, 0.0);
    let mut amb_g = sh_to_view_vec(view, sh_rgb.1, sh_scale, 0.0);
    let mut amb_b = sh_to_view_vec(view, sh_rgb.2, sh_scale, 0.0);
    let amb_recip = [amb_r, amb_g, amb_b]
        .into_iter()
        .map(|row| row.into_iter().map(f32::abs).sum::<f32>())
        .fold(1.0, f32::max);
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
    let [r, g, b] = sh
        .fixed_color
        .unwrap_or_else(|| [sh_avg(sh_rgb.0), sh_avg(sh_rgb.1), sh_avg(sh_rgb.2)]);
    let color_row = [r, g, b, amb_recip];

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

pub(super) struct AmbientVolumeBounds {
    pub(super) inv_matrix: Mat4,
    pub(super) inv_range: [f32; 3],
    pub(super) priority: f32,
    pub(super) shape: u32,
}

pub(super) fn write_ambient_volume(
    rows: &mut [[f32; 4]; 772],
    slot: usize,
    param_rows: [[f32; 4]; 6],
    bounds: Option<AmbientVolumeBounds>,
    ssao_mask: f32,
) {
    let AmbientVolumeBounds {
        inv_matrix,
        inv_range,
        priority,
        shape,
    } = bounds.unwrap_or(AmbientVolumeBounds {
        inv_matrix: Mat4::IDENTITY,
        inv_range: [1.0; 3],
        priority: -10000.0,
        shape: 0,
    });
    let base = 4 + slot * 12;
    rows[base..base + 6].copy_from_slice(&param_rows);

    write_mat4_rows(rows, base + 6, inv_matrix, 3);
    rows[base + 9] = [inv_range[0], inv_range[1], inv_range[2], inv_range[0]];
    rows[base + 10] = [inv_range[1], inv_range[2], priority, f32::from_bits(shape)];
    rows[base + 11] = [1.0, ssao_mask, 0.0, 0.0];
}
