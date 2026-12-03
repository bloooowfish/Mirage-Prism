use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::Mat4;

use super::targets::ColorFilterDarkBlendCb;
use crate::assets::env::ColorFilterKey;
use crate::renderer::camera::write_mat4_rows;

pub const OUTPUT_LUT_PATHS: [&str; 3] = [
    "common/graphics/texture/-output_lut_d.tex",
    "common/graphics/texture/-output_lut_p.tex",
    "common/graphics/texture/-output_lut_t.tex",
];

/// Retail `EnvColorFilterParameters::IsActive` (`0x140086D50`).
pub fn is_color_filter_active(cf: &ColorFilterKey) -> bool {
    const EPS: f32 = 1e-4;
    cf.hue.abs() > EPS
        || cf.saturation.abs() > EPS
        || cf.brightness.abs() > EPS
        || cf.contrast.abs() > EPS
        || cf.strength.abs() > EPS
        || cf.sepia.abs() > EPS
        || cf.grayscale.abs() > EPS
        || cf.negative.abs() > EPS
        || cf.black_point.abs() > EPS
        || (cf.white_point - 1.0).abs() > EPS
        || cf.curve_mid.abs() > EPS
        || cf.curve_s.abs() > EPS
        || cf.dark_saturation.abs() > EPS
        || cf.dark_threshold.abs() > EPS
        || cf.dark_tint_strength.abs() > EPS
}

type Affine4x3 = [[f32; 3]; 4];

fn affine_identity() -> Affine4x3 {
    [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    ]
}

fn mul_affine4x3(a: Affine4x3, b: Affine4x3) -> Affine4x3 {
    let mut out = [[0.0f32; 3]; 4];
    for r in 0..4 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    for c in 0..3 {
        out[3][c] += b[3][c];
    }
    out
}

fn transpose_affine_to_cb(m: Affine4x3) -> [[f32; 4]; 3] {
    [
        [m[0][0], m[1][0], m[2][0], m[3][0]],
        [m[0][1], m[1][1], m[2][1], m[3][1]],
        [m[0][2], m[1][2], m[2][2], m[3][2]],
    ]
}

fn matrix_hue(hue_deg: f32) -> Affine4x3 {
    let t = hue_deg.to_radians();
    let (s, c) = t.sin_cos();
    let rt3_s = 3.0f32.sqrt() * s;
    let d = (1.0 + 2.0 * c) / 3.0;
    let p = (1.0 - c + rt3_s) / 3.0;
    let m = (1.0 - c - rt3_s) / 3.0;
    [[d, p, m], [m, d, p], [p, m, d], [0.0, 0.0, 0.0]]
}

fn matrix_sat(x: f32) -> Affine4x3 {
    let k = if x > 0.0 {
        1.0 - 1.0 / (1.001 - x.min(1.0))
    } else {
        -x
    };
    let d = 1.0 - 0.666_666_6 * k;
    let o = 0.333_333_34 * k;
    [[d, o, o], [o, d, o], [o, o, d], [0.0, 0.0, 0.0]]
}

fn matrix_bri(b: f32) -> Affine4x3 {
    let d = 1.0 - b.abs();
    let t = if b > 0.0 { b } else { 0.0 };
    [[d, 0.0, 0.0], [0.0, d, 0.0], [0.0, 0.0, d], [t, t, t]]
}

fn matrix_con(c: f32) -> Affine4x3 {
    let s = if c > 0.0 {
        1.0 / (1.0 - c).max(0.001)
    } else {
        1.0 + c
    };
    let t = -0.5 * s + 0.5;
    [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s], [t, t, t]]
}

fn matrix_tint(rgb: [f32; 3], w: f32) -> Affine4x3 {
    let inv = 1.0 - w;
    [
        [inv + w * rgb[0], w * rgb[1], w * rgb[2]],
        [w * rgb[0], inv + w * rgb[1], w * rgb[2]],
        [w * rgb[0], w * rgb[1], inv + w * rgb[2]],
        [0.0, 0.0, 0.0],
    ]
}

fn matrix_sepia(w: f32) -> Affine4x3 {
    const W3C_SEPIA: [[f32; 3]; 3] = [
        [0.393, 0.349, 0.272],
        [0.769, 0.686, 0.534],
        [0.189, 0.168, 0.131],
    ];
    let mut out = affine_identity();
    for r in 0..3 {
        for c in 0..3 {
            let id = if r == c { 1.0 } else { 0.0 };
            out[r][c] = id * (1.0 - w) + W3C_SEPIA[r][c] * w;
        }
    }
    out
}

fn matrix_mono(w: f32) -> Affine4x3 {
    const LUMA: [f32; 3] = [0.29891, 0.58661, 0.11448];
    let inv = 1.0 - w;
    let mut out = affine_identity();
    for (r, row) in out.iter_mut().take(3).enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            let id = if r == c { inv } else { 0.0 };
            *cell = id + w * LUMA[r];
        }
    }
    out
}

fn matrix_invert(w: f32) -> Affine4x3 {
    let d = 1.0 - 2.0 * w;
    [[d, 0.0, 0.0], [0.0, d, 0.0], [0.0, 0.0, d], [w, w, w]]
}

/// Retail `EnvColorFilterParameters::BuildMatrix` (`0x1400669A0`):
/// `((((((M_hue * M_sat) * M_bri) * M_con) * M_tint) * M_sepia) * M_mono) * M_invert`.
pub fn build_color_filter_matrix(cf: &ColorFilterKey) -> [[f32; 4]; 3] {
    let mut m = mul_affine4x3(matrix_hue(cf.hue), matrix_sat(cf.saturation));
    m = mul_affine4x3(m, matrix_bri(cf.brightness));
    m = mul_affine4x3(m, matrix_con(cf.contrast));
    m = mul_affine4x3(m, matrix_tint(cf.tint_rgb, cf.strength));
    m = mul_affine4x3(m, matrix_sepia(cf.sepia));
    m = mul_affine4x3(m, matrix_mono(cf.grayscale));
    m = mul_affine4x3(m, matrix_invert(cf.negative));
    transpose_affine_to_cb(m)
}

/// Retail `DarkMatrix` (`0x140066C20` / `0x1400773CA`):
/// `M_sat(dark_saturation) * M_tint(dark_tint_rgb, dark_tint_strength)`.
pub fn build_dark_filter_matrix(cf: &ColorFilterKey) -> [[f32; 4]; 3] {
    let m = mul_affine4x3(
        matrix_sat(cf.dark_saturation),
        matrix_tint(cf.dark_tint_rgb, cf.dark_tint_strength),
    );
    transpose_affine_to_cb(m)
}

/// Retail `PostEffectColorFilterDarkBlend::UpdateLut` (`0x14036D010`):
/// builds 256×1 `A8_UNORM` 4-step tone curve from `(p0=bp, p1=wp, p2=curve_mid, p3=curve_s)`.
pub fn generate_color_filter_lut(p0_in: f32, p1_in: f32, p2: f32, p3: f32) -> [u8; 256] {
    let (p0, p1) = if p1_in - p0_in < 0.01 {
        let mid = 0.5 * (p0_in + p1_in);
        (mid - 0.005, mid + 0.005)
    } else {
        (p0_in, p1_in)
    };
    let slope = 0.5 / (p1 - p0).max(0.01) + 0.5;
    let mut out = [0u8; 256];
    for (i, byte) in out.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        let x = if t < p0 {
            0.5 * t
        } else if t > p1 {
            0.5 * t + 0.5
        } else {
            (t - p0) * slope + 0.5 * p0
        };
        let dx = x - 0.5;
        let y = (x + p2 * ((0.5 - dx * dx).max(0.0).sqrt() - 0.5)).clamp(0.0, 1.0);
        let u = 2.0 * y - 1.0;
        let du = u.abs() - 0.5;
        let z = (y + p3 * u.signum() * ((0.5 - du * du).max(0.0).sqrt() - 0.5)).clamp(0.0, 1.0);
        *byte = (z * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
    out
}

pub(super) fn build_color_filter_dark_cb(cf: &ColorFilterKey) -> ColorFilterDarkBlendCb {
    ColorFilterDarkBlendCb {
        main_matrix: build_color_filter_matrix(cf),
        dark_matrix: build_dark_filter_matrix(cf),
        lut_param: [255.0 / 256.0, 0.5 / 256.0, 1.0, 0.0],
        dark_param: [cf.dark_threshold, cf.dark_range, cf.dark_tint_strength, 0.0],
    }
}

/// Parses a FFXIV 3D colorblindness LUT `.tex` (`R8G8B8X8` / `0x1451`, 16×16×16) into RGBA8 bytes.
pub fn parse_output_lut_3d_bgrx(bytes: &[u8]) -> Result<(u32, u32, u32, Vec<u8>)> {
    if bytes.len() < 80 {
        anyhow::bail!("3D LUT .tex too small: {} bytes", bytes.len());
    }
    let fmt = u32::from_le_bytes(bytes[4..8].try_into()?);
    if fmt != 0x1451 && fmt != 0x1450 {
        anyhow::bail!("Unexpected 3D LUT .tex format: 0x{fmt:X}");
    }
    let w = u32::from(u16::from_le_bytes(bytes[8..10].try_into()?));
    let h = u32::from(u16::from_le_bytes(bytes[10..12].try_into()?));
    let d = u32::from(u16::from_le_bytes(bytes[12..14].try_into()?)).max(1);
    let data_off = u32::from_le_bytes(bytes[28..32].try_into()?) as usize;
    let byte_len = (w as usize) * (h as usize) * (d as usize) * 4;
    let payload = bytes.get(data_off..data_off + byte_len).ok_or_else(|| {
        anyhow!("3D LUT .tex payload truncated (off={data_off}, need={byte_len})")
    })?;
    let mut rgba = Vec::with_capacity(byte_len);
    for px in payload.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Ok((w, h, d, rgba))
}

/// Retail `GlareSource.shcd` `cGlareParam` (`96B`): `prevProjToView`, `prevWeight`, `prevRangeScale`,
/// `uvToPrevUvRange`, `invPrevUvRange`, and `currentUvPixelRange`.
pub fn pack_glare_source_param(
    prev_proj_inv: Mat4,
    prev_weight: f32,
    prev_range_scale: f32,
    w: f32,
    h: f32,
) -> [u8; 96] {
    let mut rows = [[0.0f32; 4]; 6];
    write_mat4_rows(&mut rows, 0, prev_proj_inv, 4);
    rows[4] = [prev_weight, prev_range_scale.max(0.01), 1.0, 1.0];
    rows[5] = [1.0, 1.0, 1.0 - 0.5 / w.max(1.0), 1.0 - 0.5 / h.max(1.0)];
    let mut out = [0u8; 96];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Retail `Vignetting.shcd` `cVignettingParam` (`32B`): radial NDC distance scale + vignette RGB.
pub fn pack_vignetting_param(_w: f32, _h: f32, strength: f32) -> [[f32; 4]; 2] {
    [
        [1.0, 1.0, 0.55, 0.55 * strength.clamp(0.0, 2.0)],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Retail `ChromaticAberration.shcd` `g_ChromaticAberrationParameter` (`48B`) +
/// `g_ChromaticAberrationColors` (`96B`): radial RGB UV dispersion matrices (R outward, G identity, B inward).
pub fn pack_chromatic_aberration_params(strength: f32) -> ([u8; 48], [u8; 96]) {
    let s = strength.clamp(0.0, 1.0);
    let cb0_rows: [[f32; 4]; 3] = [
        [0.0, 0.0, 1.6, 0.0],
        [0.25, 0.25, 1.0, 1.0],
        [0.5, 0.5, 2.0, s],
    ];
    let shift = 0.008 * s;
    let cb1_rows: [[f32; 4]; 6] = [
        [1.0 + shift, 0.0, 0.0, 0.0],
        [0.0, 1.0 + shift, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [1.0 - shift, 0.0, 0.0, 0.0],
        [0.0, 1.0 - shift, 0.0, 0.0],
    ];
    let mut cb0 = [0u8; 48];
    cb0.copy_from_slice(cast_slice(&cb0_rows));
    let mut cb1 = [0u8; 96];
    cb1.copy_from_slice(cast_slice(&cb1_rows));
    (cb0, cb1)
}

/// Retail `ViewDepth.shcd` `cViewDepthFactor` (`16B`):
/// `d = 1.0 / (z * y + x)`, where `y = (far - near) / (near * far)` and `x = 1.0 / far`.
/// `w` is the sky distance threshold (`min(far, 6502.5) * 0.999`).
pub fn pack_view_depth_factor(cam_near: f32, cam_far: f32) -> [f32; 4] {
    let near = cam_near.max(0.01);
    let far = cam_far.max(near + 1.0);
    [
        1.0 / far,
        (far - near) / (near * far),
        0.0,
        far.min(6502.5) * 0.999,
    ]
}

/// Retail 1-frame-delayed `hdrScale` EMA (`0x140365BB0`):
/// `avgLumEma = 0.9 * prev + 0.1 * curLum`, `hdrScale = clamp(sqrt(avgLumEma) * 0.7, 0.1, 2.0)`,
/// `max_lum = 1.0 / max(0.1, hdrScale)`. Returns `(avg_lum_ema, hdr_scale, max_lum)`.
pub fn step_hdr_scale_ema(prev_ema: Option<f32>, cur_adapted_lum: f32) -> (f32, f32, f32) {
    let sample = cur_adapted_lum.clamp(0.01, 16.0);
    let ema = match prev_ema {
        Some(prev) => 0.9 * prev + 0.1 * sample,
        None => sample,
    };
    let hdr_scale = (ema.max(0.0).sqrt() * 0.7).clamp(0.1, 2.0);
    let max_lum = 1.0 / hdr_scale.max(0.1);
    (ema, hdr_scale, max_lum)
}
