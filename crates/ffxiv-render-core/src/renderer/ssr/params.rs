use bytemuck::cast_slice;
use glam::Mat4;

use crate::renderer::camera::write_mat4_rows;

/// Packs the 80-byte (`5 * float4`) `g_ReflectionParameter` CB for `Reflection*.shcd`.
pub fn pack_general_reflection_param(
    w: f32,
    h: f32,
    mip_level: u32,
    power_scale: f32,
    roughness_threshold: f32,
    enable_adjust_spec_mask: bool,
) -> [u8; 80] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let rows: [[f32; 4]; 5] = [
        [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h],
        [16.0, 32.0, 1.0 / 16.0, 0.5],
        [
            0.0,
            power_scale,
            f32::from_bits(mip_level),
            roughness_threshold,
        ],
        [1.0, 1.0, 0.0, 0.0],
        [
            0.0,
            0.0,
            if enable_adjust_spec_mask { 1.0 } else { 0.0 },
            0.0,
        ],
    ];
    let mut out = [0u8; 80];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 144-byte (`9 * float4`) `g_ReflectionParameter` CB for `WaterReflection*.shcd` and
/// `WaterRaytracing*.shcd`.
pub fn pack_water_reflection_param(
    full_w: f32,
    full_h: f32,
    half_w: f32,
    half_h: f32,
    base_mip: u32,
) -> [u8; 144] {
    let fw = full_w.max(1.0);
    let fh = full_h.max(1.0);
    let hw = half_w.max(1.0);
    let hh = half_h.max(1.0);
    let inv_fw = 1.0 / fw;
    let inv_fh = 1.0 / fh;
    let inv_hw = 1.0 / hw;
    let inv_hh = 1.0 / hh;

    // 8 symmetric half-weights for offsets [1, 3, 5, 7, 9, 11, 13, 15], sigma = 3.5 -> sum = 0.5.
    let offsets = [1.0f32, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0];
    let sigma = 3.5f32;
    let two_sigma2 = 2.0 * sigma * sigma;
    let mut w = [0.0f32; 8];
    let mut sum = 0.0f32;
    for (i, &x) in offsets.iter().enumerate() {
        let g = (-x * x / two_sigma2).exp();
        w[i] = g;
        sum += g;
    }
    let norm = 0.5 / sum;
    for wi in &mut w {
        *wi *= norm;
    }

    let rows: [[f32; 4]; 9] = [
        [inv_hw, inv_hh, 0.5 * inv_hw, 0.5 * inv_hh],
        [inv_fw, inv_fh, 0.5 * inv_fw, 0.5 * inv_fh],
        [inv_fw, inv_fh, 0.5 * inv_fw, 0.5 * inv_fh],
        [0.0; 4],
        [0.0, 0.0, 1.0, 0.0],
        [w[0], w[1], w[2], w[3]],
        [w[4], w[5], w[6], w[7]],
        [1.0, 1.0, 0.0, 0.0],
        [f32::from_bits(base_mip), 0.0, 0.0, 0.0],
    ];
    let mut out = [0u8; 144];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 48-byte (`3 * float4`) `g_ScreenParameter` CB expected by raytracing shaders.
pub fn pack_screen_param(w: f32, h: f32) -> [u8; 48] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let rows: [[f32; 4]; 3] = [
        [w, h, inv_w, inv_h],
        [w, h, inv_w, inv_h],
        [1.0, 1.0, 1.0, 1.0],
    ];
    let mut out = [0u8; 48];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs transposed 3x4 `(view * world)` rows into the 64-byte `g_InstanceParameter` CB
/// expected by `WaterReflectionVS.shcd`.
pub fn pack_water_instance_matrix(view: Mat4, world: Mat4) -> [u8; 64] {
    let mut rows = [[0.0f32; 4]; 4];
    write_mat4_rows(&mut rows, 0, view * world, 3);
    rows[3] = [1.0, 1.0, 1.0, 1.0];
    let mut out = [0u8; 64];
    out.copy_from_slice(cast_slice(&rows));
    out
}
