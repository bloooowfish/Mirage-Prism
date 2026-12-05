use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};

use super::DOF_COC_LUT_RANGE;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::write_mat4_rows;

pub(in crate::posteffect) struct DofCocLutCall<'a> {
    pub post_vs: &'a ID3D11VertexShader,
    pub ds_disabled: &'a ID3D11DepthStencilState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub cam_near: f32,
    pub cam_far: f32,
    pub focus_dist: f32,
    pub aperture_fstop: f32,
}

pub(in crate::posteffect) struct DofPassFrame<'a> {
    pub post_vs: &'a ID3D11VertexShader,
    pub cb_common_tex: &'a ID3D11Buffer,
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub hdr_srv: &'a ID3D11ShaderResourceView,
    pub view_pos_srv: &'a ID3D11ShaderResourceView,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub depth_prev_srv: &'a ID3D11ShaderResourceView,
    pub velocity_srv: &'a ID3D11ShaderResourceView,
    /// `None` until a DoF frame has created the mask.
    pub dof_mask_srv: Option<&'a ID3D11ShaderResourceView>,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub bs_rgb_only: &'a ID3D11BlendState,
    pub prev_proj_inv: Mat4,
    pub cam_near: f32,
    pub cam_far: f32,
    pub focus_dist: f32,
    pub aperture_fstop: f32,
    pub depth_prev_valid: bool,
    pub enable_taa: bool,
}

pub(in crate::posteffect) struct GodraysPassFrame<'a> {
    pub post_vs: &'a ID3D11VertexShader,
    pub cb_common_tex: &'a ID3D11Buffer,
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub bright_q_srv: &'a ID3D11ShaderResourceView,
    pub view_depth_srv: &'a ID3D11ShaderResourceView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub env: &'a EvaluatedEnv,
    pub view: Mat4,
    pub proj: Mat4,
}

pub(in crate::posteffect) struct MotionBlurPassFrame<'a> {
    pub post_vs: &'a ID3D11VertexShader,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub src_srv: &'a ID3D11ShaderResourceView,
    pub dst_rtv: &'a ID3D11RenderTargetView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub cam_vel_mat: Mat4,
    pub strength: f32,
}

/// Packs the 192-byte (`12 * float4`) retail `cWeightSamplingParam` CB for DoF shaders.
#[expect(
    clippy::too_many_arguments,
    reason = "remediation: preserve the individual projection and focus inputs of the DoF shader ABI"
)]
pub fn pack_dof_weight_param(
    focus_dist: f32,
    aperture_fstop: f32,
    cam_near: f32,
    cam_far: f32,
    prev_proj_inv: Mat4,
    prev_weight: f32,
    w: f32,
    h: f32,
) -> [u8; 192] {
    let focus = focus_dist.clamp(0.2, 200.0);
    let ap = aperture_fstop.clamp(1.0, 16.0);
    let ap_scale = (16.0 / ap).clamp(1.2, 24.0);
    let max_far_coc = (2.8 / ap).clamp(0.15, 1.0);
    let coc_scale = max_far_coc / (ap_scale - 1.0).max(0.1);

    let near = cam_near.max(0.01);
    let far = cam_far.max(near + 1.0);
    let proj_43 = (near * far) / (far - near);

    let mut rows = [[0.0f32; 4]; 12];
    rows[0] = [focus, ap_scale, coc_scale, 0.0];
    rows[1] = [proj_43, 1.0, 1.0, 1.0];
    write_mat4_rows(&mut rows, 2, prev_proj_inv, 4);
    rows[6] = [prev_weight.clamp(0.0, 1.0), 0.10, 1.0, 1.0];
    rows[7] = [1.0, 1.0, 0.5 / w.max(1.0), 0.5 / h.max(1.0)];
    // effectMaskRate=1.0, flag=0u32, letterBoxUVRange=0.0, isCocManual=0u32
    rows[8] = [1.0, 0.0, 0.0, 0.0];
    rows[9] = [near, DOF_COC_LUT_RANGE, 0.0, 0.0];

    let mut out = [0u8; 192];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// 16-tap symmetric disc kernel UV offsets for `VSSampling16.shcd` (`cSamplingOffset[8]`).
pub fn dof_disc_offsets_16(inv_w: f32, inv_h: f32, radius_scale: f32) -> [[f32; 4]; 8] {
    let mut taps = [[0.0f32; 2]; 16];
    for (k, tap) in taps[0..4].iter_mut().enumerate() {
        let ang = (45.0 + 90.0 * k as f32).to_radians();
        let (s, c) = ang.sin_cos();
        *tap = [c * 1.1 * radius_scale, s * 1.1 * radius_scale];
    }
    for (k, tap) in taps[4..8].iter_mut().enumerate() {
        let ang = (90.0 * k as f32).to_radians();
        let (s, c) = ang.sin_cos();
        *tap = [c * 2.4 * radius_scale, s * 2.4 * radius_scale];
    }
    for (k, tap) in taps[8..16].iter_mut().enumerate() {
        let ang = (22.5 + 45.0 * k as f32).to_radians();
        let (s, c) = ang.sin_cos();
        *tap = [c * 3.6 * radius_scale, s * 3.6 * radius_scale];
    }
    std::array::from_fn(|i| {
        let a = taps[i * 2];
        let b = taps[i * 2 + 1];
        [a[0] * inv_w, a[1] * inv_h, b[0] * inv_w, b[1] * inv_h]
    })
}

/// 4-tap bilinear box offsets for `VSSampling4.shcd` (`DepthOfFieldBlurUpscale_Update.shcd`).
pub fn dof_upscale_offsets_4(inv_w: f32, inv_h: f32) -> [[f32; 4]; 2] {
    [
        [-0.5 * inv_w, -0.5 * inv_h, 0.5 * inv_w, -0.5 * inv_h],
        [-0.5 * inv_w, 0.5 * inv_h, 0.5 * inv_w, 0.5 * inv_h],
    ]
}

/// Retail `cRadialBlurParam` (`16B`): `[center_u, center_v, decay, step_len]`.
pub fn pack_radial_blur_param(center_uv: [f32; 2], decay: f32, step_len: f32) -> [f32; 4] {
    [center_uv[0], center_uv[1], decay, step_len]
}

/// Retail `cHaloParam` (`48B` = `3 * float4`) for `Halo.shcd`.
pub fn pack_halo_param(
    aspect: f32,
    sun_uv: [f32; 2],
    color_rgb: [f32; 3],
    intensity: f32,
) -> [[f32; 4]; 3] {
    [
        [aspect.max(0.1), 1.0, sun_uv[0], sun_uv[1]],
        [3.5, 0.25, 0.16, 0.5],
        [
            (color_rgb[0] * intensity).max(0.0),
            (color_rgb[1] * intensity).max(0.0),
            (color_rgb[2] * intensity).max(0.0),
            0.35,
        ],
    ]
}
