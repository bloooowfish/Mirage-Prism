use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11InputLayout, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use crate::renderer::camera::write_mat4_rows;

pub struct GeneralSsrFrame<'a> {
    pub full_w: f32,
    pub full_h: f32,
    pub comp_layout: &'a ID3D11InputLayout,
    pub comp_vb: &'a ID3D11Buffer,
    pub cb_camera: &'a ID3D11Buffer,
    pub spm_srv: &'a ID3D11ShaderResourceView,
    pub gbuf_srv: &'a [ID3D11ShaderResourceView; 5],
    pub hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub rs_cull_back: &'a ID3D11RasterizerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub bs_ssr_merge: &'a ID3D11BlendState,
}

/// Fullscreen triangle (`v0 = [ndc_x, ndc_y, uv_x, uv_y]`) for `WaterReflectionFirstBlur{X,Y}VS`
/// and `WaterReflectionBlurMergeVS`, which copy `v0.xy` to `SV_Position.xy` and read sample UVs
/// directly from `v0.zw`. Matches `native_passes::comp_vb` winding (`FrontCounterClockwise = true`).
pub const WATER_FS_TRIANGLE_VERTS: [f32; 12] = [
    -1.0, -1.0, 0.0, 1.0, 3.0, -1.0, 2.0, 1.0, -1.0, 3.0, 0.0, -1.0,
];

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

#[cfg(test)]
mod tests {
    mod logic {
        use super::super::{WATER_FS_TRIANGLE_VERTS, pack_water_reflection_param};
        use bytemuck::cast_slice;

        fn interp_uv(ndc_x: f32, ndc_y: f32) -> (f32, f32) {
            let v = WATER_FS_TRIANGLE_VERTS;
            // Barycentric coordinates on (-1,-1), (3,-1), (-1,3).
            let b1 = (ndc_x - v[0]) / (v[4] - v[0]);
            let b2 = (ndc_y - v[1]) / (v[9] - v[1]);
            let b0 = 1.0 - b1 - b2;
            let u = b0 * v[2] + b1 * v[6] + b2 * v[10];
            let tv = b0 * v[3] + b1 * v[7] + b2 * v[11];
            (u, tv)
        }

        #[test]
        fn water_fs_triangle_uv_matches_ndc_corners() {
            for ((ndc_x, ndc_y), (exp_u, exp_v)) in [
                ((-1.0, 1.0), (0.0, 0.0)),
                ((1.0, 1.0), (1.0, 0.0)),
                ((-1.0, -1.0), (0.0, 1.0)),
                ((1.0, -1.0), (1.0, 1.0)),
                ((0.0, 0.0), (0.5, 0.5)),
            ] {
                let (u, v) = interp_uv(ndc_x, ndc_y);
                assert!((u - exp_u).abs() < 1e-6, "u mismatch at ({ndc_x}, {ndc_y})");
                assert!((v - exp_v).abs() < 1e-6, "v mismatch at ({ndc_x}, {ndc_y})");
            }
        }

        #[test]
        fn water_reflection_param_weights_and_mip() {
            let bytes = pack_water_reflection_param(2560.0, 1440.0, 1280.0, 720.0, 1);
            let f: &[f32] = cast_slice(&bytes);
            let weight_sum: f32 = f[20..28].iter().sum();
            assert!((weight_sum - 0.5).abs() < 1e-6);
            assert!((f[0] - 1.0 / 1280.0).abs() < 1e-7);
            assert!((f[1] - 1.0 / 720.0).abs() < 1e-7);
            assert_eq!(f[32].to_bits(), 1u32);
        }
    }
}
