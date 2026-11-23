use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_ONE, D3D11_COLOR_WRITE_ENABLE_BLUE,
    D3D11_COLOR_WRITE_ENABLE_GREEN, D3D11_COLOR_WRITE_ENABLE_RED, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::core::s;

use super::resources::{create_blend, create_dyn_cb, create_rt, load_shcd_ps, load_shcd_vs, write_cb};
use crate::assets::GameAssets;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::gpu_cache::create_immutable_buffer;

pub const DOF_COC_LUT_RANGE: f32 = 100.0;

pub const DOF_SHCD_PATHS: [&str; 11] = [
    "shader/sm5/posteffect/DepthOfFieldCocLut_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldWeight_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldWeightManual_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldDownScale_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldDownScaleFar_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldDownScaleNearFar_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldDiscBlur_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldDiscBlurNear.shcd",
    "shader/sm5/posteffect/DepthOfFieldBlurUpscale_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldMergeFar_Update.shcd",
    "shader/sm5/posteffect/DepthOfFieldMergeNearFar_Update.shcd",
];

pub const CINEMATIC_SHCD_PATHS: [&str; 7] = [
    "shader/sm5/posteffect/CameraVelocity.shcd",
    "shader/sm5/posteffect/CameraSpeed.shcd",
    "shader/sm5/posteffect/CameraMotionBlur.shcd",
    "shader/sm5/posteffect/CameraMotionBlurMerge.shcd",
    "shader/sm5/posteffect/RadialBlur.shcd",
    "shader/sm5/posteffect/GodraysMerge.shcd",
    "shader/sm5/posteffect/Halo.shcd",
];

/// Packs the 192-byte (`12 * float4`) retail `cWeightSamplingParam` CB for DoF shaders.
#[expect(clippy::too_many_arguments, reason = "remediation: preserve the individual projection and focus inputs of the DoF shader ABI")]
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

struct CinematicTargets {
    width: u32,
    height: u32,
    half_w: u32,
    half_h: u32,
    q_w: u32,
    q_h: u32,
    dof_weight_rtv: ID3D11RenderTargetView,
    dof_weight_srv: ID3D11ShaderResourceView,
    dof_source_rtv: [ID3D11RenderTargetView; 2],
    dof_source_srv: [ID3D11ShaderResourceView; 2],
    dof_near1_rtv: ID3D11RenderTargetView,
    dof_near1_srv: ID3D11ShaderResourceView,
    dof_far1_rtv: ID3D11RenderTargetView,
    dof_far1_srv: ID3D11ShaderResourceView,
    dof_near2_up_rtv: ID3D11RenderTargetView,
    dof_near2_up_srv: ID3D11ShaderResourceView,
    dof_q_tmp_rtv: ID3D11RenderTargetView,
    dof_q_tmp_srv: ID3D11ShaderResourceView,
    dof_near2_rtv: ID3D11RenderTargetView,
    dof_near2_srv: ID3D11ShaderResourceView,
    dof_far2_rtv: ID3D11RenderTargetView,
    dof_far2_srv: ID3D11ShaderResourceView,
    mb_vel_rtv: ID3D11RenderTargetView,
    mb_vel_srv: ID3D11ShaderResourceView,
    mb_speed_rtv: ID3D11RenderTargetView,
    mb_speed_srv: ID3D11ShaderResourceView,
    mb_blur_rtv: ID3D11RenderTargetView,
    mb_blur_srv: ID3D11ShaderResourceView,
    godrays_a_rtv: ID3D11RenderTargetView,
    godrays_a_srv: ID3D11ShaderResourceView,
    godrays_b_rtv: ID3D11RenderTargetView,
    godrays_b_srv: ID3D11ShaderResourceView,
    halo_rtv: ID3D11RenderTargetView,
    halo_srv: ID3D11ShaderResourceView,
}

impl CinematicTargets {
    fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_w = (width / 2).max(16);
        let half_h = (height / 2).max(16);
        let q_w = (width / 4).max(16);
        let q_h = (height / 4).max(16);
        let f16 = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let u8 = DXGI_FORMAT_R8G8B8A8_UNORM;

        let (_, dof_weight_rtv, dof_weight_srv) = create_rt(device, width, height, f16)?;
        let (_, ds0_r, ds0_s) = create_rt(device, half_w, half_h, f16)?;
        let (_, ds1_r, ds1_s) = create_rt(device, half_w, half_h, f16)?;
        let (_, dof_near1_rtv, dof_near1_srv) = create_rt(device, half_w, half_h, f16)?;
        let (_, dof_far1_rtv, dof_far1_srv) = create_rt(device, half_w, half_h, f16)?;
        let (_, dof_near2_up_rtv, dof_near2_up_srv) = create_rt(device, half_w, half_h, f16)?;
        let (_, dof_q_tmp_rtv, dof_q_tmp_srv) = create_rt(device, q_w, q_h, f16)?;
        let (_, dof_near2_rtv, dof_near2_srv) = create_rt(device, q_w, q_h, f16)?;
        let (_, dof_far2_rtv, dof_far2_srv) = create_rt(device, q_w, q_h, f16)?;

        let (_, mb_vel_rtv, mb_vel_srv) = create_rt(device, half_w, half_h, f16)?;
        let (_, mb_speed_rtv, mb_speed_srv) = create_rt(device, half_w, half_h, u8)?;
        let (_, mb_blur_rtv, mb_blur_srv) = create_rt(device, half_w, half_h, u8)?;

        let (_, godrays_a_rtv, godrays_a_srv) = create_rt(device, q_w, q_h, f16)?;
        let (_, godrays_b_rtv, godrays_b_srv) = create_rt(device, q_w, q_h, f16)?;
        let (_, halo_rtv, halo_srv) = create_rt(device, q_w, q_h, f16)?;

        Ok(Self {
            width,
            height,
            half_w,
            half_h,
            q_w,
            q_h,
            dof_weight_rtv,
            dof_weight_srv,
            dof_source_rtv: [ds0_r, ds1_r],
            dof_source_srv: [ds0_s, ds1_s],
            dof_near1_rtv,
            dof_near1_srv,
            dof_far1_rtv,
            dof_far1_srv,
            dof_near2_up_rtv,
            dof_near2_up_srv,
            dof_q_tmp_rtv,
            dof_q_tmp_srv,
            dof_near2_rtv,
            dof_near2_srv,
            dof_far2_rtv,
            dof_far2_srv,
            mb_vel_rtv,
            mb_vel_srv,
            mb_speed_rtv,
            mb_speed_srv,
            mb_blur_rtv,
            mb_blur_srv,
            godrays_a_rtv,
            godrays_a_srv,
            godrays_b_rtv,
            godrays_b_srv,
            halo_rtv,
            halo_srv,
        })
    }
}

pub(super) struct CinematicPasses {
    vs_sampling4: ID3D11VertexShader,
    vs_sampling16: ID3D11VertexShader,
    layout_sampling4: ID3D11InputLayout,
    layout_sampling16: ID3D11InputLayout,
    sampling_tri_vb: ID3D11Buffer,

    ps_downscale_2x2: ID3D11PixelShader,
    ps_dof_coc_lut: ID3D11PixelShader,
    ps_dof_weight: ID3D11PixelShader,
    ps_dof_downscale: ID3D11PixelShader,
    ps_dof_downscale_near_far: ID3D11PixelShader,
    ps_dof_disc_blur: ID3D11PixelShader,
    ps_dof_blur_upscale: ID3D11PixelShader,
    ps_dof_merge_near_far: ID3D11PixelShader,

    ps_cam_vel: ID3D11PixelShader,
    ps_cam_speed: ID3D11PixelShader,
    ps_cam_mb: ID3D11PixelShader,
    ps_cam_mb_merge: ID3D11PixelShader,

    ps_radial_blur: ID3D11PixelShader,
    ps_halo: ID3D11PixelShader,
    ps_godrays_merge: ID3D11PixelShader,

    dof_coc_lut_rtv: ID3D11RenderTargetView,
    dof_coc_lut_srv: ID3D11ShaderResourceView,

    cb_vs_sampling_param: ID3D11Buffer,
    cb_vs_sampling_offsets: ID3D11Buffer,
    cb_dof_dvr: ID3D11Buffer,
    cb_dof_weight: ID3D11Buffer,
    cb_mb_prev: ID3D11Buffer,
    cb_mb_len: ID3D11Buffer,
    cb_mb_strength: ID3D11Buffer,
    cb_radial_blur: ID3D11Buffer,
    cb_halo: ID3D11Buffer,
    cb_godrays_merge: ID3D11Buffer,

    bs_add_rgb: ID3D11BlendState,

    dof_curr: usize,
    dof_history_valid: bool,
    targets: CinematicTargets,
}

impl CinematicPasses {
    pub(super) fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let (vs_sampling4, bc4) =
            load_shcd_vs(device, assets, "shader/sm5/posteffect/VSSampling4.shcd")?;
        let (vs_sampling16, bc16) =
            load_shcd_vs(device, assets, "shader/sm5/posteffect/VSSampling16.shcd")?;

        let elem = [D3D11_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        }];
        let mut layout_sampling4 = None;
        let mut layout_sampling16 = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device.CreateInputLayout(&elem, &bc4, Some(&mut layout_sampling4))?;
            device.CreateInputLayout(&elem, &bc16, Some(&mut layout_sampling16))?;
        }
        let tri_verts: [[f32; 4]; 3] = [
            [0.0, 0.0, 0.0, 0.0],
            [2.0, 0.0, 2.0, 0.0],
            [0.0, 2.0, 0.0, 2.0],
        ];
        let sampling_tri_vb = create_immutable_buffer(
            device,
            cast_slice(&tri_verts),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let ps_downscale_2x2 =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/DownScale2x2_Linear.shcd")?;
        let ps_dof_coc_lut = load_shcd_ps(device, assets, DOF_SHCD_PATHS[0])?;
        let ps_dof_weight = load_shcd_ps(device, assets, DOF_SHCD_PATHS[1])?;
        let ps_dof_downscale = load_shcd_ps(device, assets, DOF_SHCD_PATHS[3])?;
        let ps_dof_downscale_near_far = load_shcd_ps(device, assets, DOF_SHCD_PATHS[5])?;
        let ps_dof_disc_blur = load_shcd_ps(device, assets, DOF_SHCD_PATHS[6])?;
        let ps_dof_blur_upscale = load_shcd_ps(device, assets, DOF_SHCD_PATHS[8])?;
        let ps_dof_merge_near_far = load_shcd_ps(device, assets, DOF_SHCD_PATHS[10])?;

        let ps_cam_vel = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[0])?;
        let ps_cam_speed = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[1])?;
        let ps_cam_mb = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[2])?;
        let ps_cam_mb_merge = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[3])?;
        let ps_radial_blur = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[4])?;
        let ps_godrays_merge = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[5])?;
        let ps_halo = load_shcd_ps(device, assets, CINEMATIC_SHCD_PATHS[6])?;

        let (_, dof_coc_lut_rtv, dof_coc_lut_srv) =
            create_rt(device, 256, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

        let cb_vs_sampling_param = create_dyn_cb(device, 48)?;
        let cb_vs_sampling_offsets = create_dyn_cb(device, 128)?;
        let cb_dof_dvr = create_dyn_cb(device, 32)?;
        let cb_dof_weight = create_dyn_cb(device, 192)?;
        let cb_mb_prev = create_dyn_cb(device, 64)?;
        let cb_mb_len = create_dyn_cb(device, 16)?;
        let cb_mb_strength = create_dyn_cb(device, 16)?;
        let cb_radial_blur = create_dyn_cb(device, 16)?;
        let cb_halo = create_dyn_cb(device, 48)?;
        let cb_godrays_merge = create_dyn_cb(device, 16)?;

        let rgb_mask = (D3D11_COLOR_WRITE_ENABLE_RED.0
            | D3D11_COLOR_WRITE_ENABLE_GREEN.0
            | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8;
        let bs_add_rgb =
            create_blend(device, true, D3D11_BLEND_ONE, D3D11_BLEND_ONE, rgb_mask)?;

        let targets = CinematicTargets::new(device, width, height)?;

        Ok(Self {
            vs_sampling4,
            vs_sampling16,
            layout_sampling4: layout_sampling4.unwrap(),
            layout_sampling16: layout_sampling16.unwrap(),
            sampling_tri_vb,
            ps_downscale_2x2,
            ps_dof_coc_lut,
            ps_dof_weight,
            ps_dof_downscale,
            ps_dof_downscale_near_far,
            ps_dof_disc_blur,
            ps_dof_blur_upscale,
            ps_dof_merge_near_far,
            ps_cam_vel,
            ps_cam_speed,
            ps_cam_mb,
            ps_cam_mb_merge,
            ps_radial_blur,
            ps_halo,
            ps_godrays_merge,
            dof_coc_lut_rtv,
            dof_coc_lut_srv,
            cb_vs_sampling_param,
            cb_vs_sampling_offsets,
            cb_dof_dvr,
            cb_dof_weight,
            cb_mb_prev,
            cb_mb_len,
            cb_mb_strength,
            cb_radial_blur,
            cb_halo,
            cb_godrays_merge,
            bs_add_rgb,
            dof_curr: 0,
            dof_history_valid: false,
            targets,
        })
    }

    pub(super) fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        if self.targets.width == width && self.targets.height == height {
            return Ok(());
        }
        self.targets = CinematicTargets::new(device, width, height)?;
        self.dof_curr = 0;
        self.dof_history_valid = false;
        Ok(())
    }

    pub(super) fn reset_history(&mut self) {
        self.dof_history_valid = false;
    }

    pub(super) fn dof_coc_lut_srv(&self) -> &ID3D11ShaderResourceView {
        &self.dof_coc_lut_srv
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group the DoF projection and fullscreen pass inputs")]
    pub(super) fn update_dof_coc_lut(
        &self,
        ctx: &ID3D11DeviceContext,
        post_vs: &ID3D11VertexShader,
        bs_opaque: &ID3D11BlendState,
        cam_near: f32,
        cam_far: f32,
        focus_dist: f32,
        aperture_fstop: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let param = pack_dof_weight_param(
            focus_dist,
            aperture_fstop,
            cam_near,
            cam_far,
            Mat4::IDENTITY,
            0.0,
            self.targets.width as f32,
            self.targets.height as f32,
        );
        write_cb(ctx, &self.cb_dof_weight, &param)?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: 256.0,
                Height: 1.0,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.dof_coc_lut_rtv.clone())]), None);
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(post_vs, None);
            ctx.PSSetShader(&self.ps_dof_coc_lut, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_dof_weight.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: separate DoF history, blur and composite draw inputs")]
    #[expect(clippy::too_many_lines, reason = "remediation: separate the depth-of-field downsample, blur and merge passes")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting run_dof into draw stages")]
    pub(super) fn run_dof(
        &mut self,
        ctx: &ID3D11DeviceContext,
        post_vs: &ID3D11VertexShader,
        cb_common_tex: &ID3D11Buffer,
        hdr_rtv: &ID3D11RenderTargetView,
        hdr_srv: &ID3D11ShaderResourceView,
        view_pos_srv: &ID3D11ShaderResourceView,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        dof_mask_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        bs_opaque: &ID3D11BlendState,
        bs_rgb_only: &ID3D11BlendState,
        prev_proj_inv: Mat4,
        cam_near: f32,
        cam_far: f32,
        focus_dist: f32,
        aperture_fstop: f32,
        depth_prev_valid: bool,
        enable_taa: bool,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let qw = self.targets.q_w as f32;
        let qh = self.targets.q_h as f32;

        let dvr_full: [[f32; 4]; 2] = [
            [1.0, 1.0, 1.0 - 0.5 / w, 1.0 - 0.5 / h],
            [1.0, 1.0, 1.0 - 0.5 / hw, 1.0 - 0.5 / hh],
        ];
        let dvr_half: [[f32; 4]; 2] = [
            [1.0, 1.0, 1.0 - 0.5 / hw, 1.0 - 0.5 / hh],
            [1.0, 1.0, 1.0 - 0.5 / hw, 1.0 - 0.5 / hh],
        ];
        let dvr_quarter: [[f32; 4]; 2] = [
            [1.0, 1.0, 1.0 - 0.5 / qw, 1.0 - 0.5 / qh],
            [1.0, 1.0, 1.0 - 0.5 / qw, 1.0 - 0.5 / qh],
        ];

        let prev_weight = if self.dof_history_valid && depth_prev_valid && enable_taa {
            0.70
        } else {
            0.0
        };
        let weight_cb = pack_dof_weight_param(
            focus_dist,
            aperture_fstop,
            cam_near,
            cam_far,
            prev_proj_inv,
            prev_weight,
            w,
            h,
        );
        write_cb(ctx, &self.cb_dof_weight, &weight_cb)?;

        let prev_idx = self.dof_curr;
        let next_idx = 1 - self.dof_curr;

        // 1. DepthOfFieldWeight_Update -> dof_weight (W x H)
        write_cb(ctx, &self.cb_dof_dvr, cast_slice(&dvr_full))?;
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.dof_weight_rtv.clone())]), None);
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(post_vs, None);
            ctx.PSSetShader(&self.ps_dof_weight, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_dof_dvr.clone()), Some(self.cb_dof_weight.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(hdr_srv.clone()),
                    Some(depth_copy_srv.clone()),
                    Some(dof_mask_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 2. DepthOfFieldDownScale_Update -> dof_source[next] (half_w x half_h)
        let vp_half = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: hw,
            Height: hh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            ctx.RSSetViewports(Some(&[vp_half]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.dof_source_rtv[next_idx].clone())]),
                None,
            );
            ctx.PSSetShader(&self.ps_dof_downscale, None);
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.dof_weight_srv.clone()),
                    Some(view_pos_srv.clone()),
                    Some(velocity_srv.clone()),
                    Some(depth_prev_srv.clone()),
                    Some(self.targets.dof_source_srv[prev_idx].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(linear_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        self.dof_curr = next_idx;
        self.dof_history_valid = true;

        // 3. DepthOfFieldDownScaleNearFar_Update (VSSampling16, 2 MRTs: near1 + far1 at half-res)
        let vs_param_rows: [[f32; 4]; 3] =
            [[1.0, 1.0, 0.0, 0.0], [1.0, 1.0, 0.0, 0.0], [0.5, 0.0, 0.0, 0.0]];
        write_cb(ctx, &self.cb_vs_sampling_param, cast_slice(&vs_param_rows))?;
        let half_disc = dof_disc_offsets_16(1.0 / hw, 1.0 / hh, 1.0);
        write_cb(ctx, &self.cb_vs_sampling_offsets, cast_slice(&half_disc))?;
        write_cb(ctx, &self.cb_dof_dvr, cast_slice(&dvr_half))?;
        unsafe {
            ctx.IASetInputLayout(&self.layout_sampling16);
            let stride = 16u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.sampling_tri_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.OMSetRenderTargets(
                Some(&[
                    Some(self.targets.dof_near1_rtv.clone()),
                    Some(self.targets.dof_far1_rtv.clone()),
                ]),
                None,
            );
            ctx.VSSetShader(&self.vs_sampling16, None);
            ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_vs_sampling_param.clone()),
                    Some(self.cb_vs_sampling_offsets.clone()),
                ]),
            );
            ctx.PSSetShader(&self.ps_dof_downscale_near_far, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(cb_common_tex.clone()), Some(self.cb_dof_dvr.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[Some(self.targets.dof_source_srv[next_idx].clone())]),
            );
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 4. Quarter-res DiscBlur for Far2 & Near2
        let vp_q = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: qw,
            Height: qh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let q_disc = dof_disc_offsets_16(1.0 / qw, 1.0 / qh, 1.15);
        write_cb(ctx, &self.cb_dof_dvr, cast_slice(&dvr_quarter))?;
        for (src_half_srv, dst_q_rtv) in [
            (&self.targets.dof_far1_srv, &self.targets.dof_far2_rtv),
            (&self.targets.dof_near1_srv, &self.targets.dof_near2_rtv),
        ] {
            unsafe {
                ctx.IASetInputLayout(None);
                ctx.RSSetViewports(Some(&[vp_q]));
                ctx.OMSetRenderTargets(Some(&[Some(self.targets.dof_q_tmp_rtv.clone())]), None);
                ctx.VSSetShader(post_vs, None);
                ctx.PSSetShader(&self.ps_downscale_2x2, None);
                ctx.PSSetShaderResources(0, Some(&[Some(src_half_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
            write_cb(ctx, &self.cb_vs_sampling_offsets, cast_slice(&q_disc))?;
            unsafe {
                ctx.IASetInputLayout(&self.layout_sampling16);
                let stride = 16u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.sampling_tri_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.OMSetRenderTargets(Some(&[Some(dst_q_rtv.clone())]), None);
                ctx.VSSetShader(&self.vs_sampling16, None);
                ctx.VSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_vs_sampling_param.clone()),
                        Some(self.cb_vs_sampling_offsets.clone()),
                    ]),
                );
                ctx.PSSetShader(&self.ps_dof_disc_blur, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_dof_dvr.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(self.targets.dof_q_tmp_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }

        // 5. Upscale Near2 -> half-res dof_near2_up via DepthOfFieldBlurUpscale_Update (VSSampling4)
        let up4 = dof_upscale_offsets_4(1.0 / qw, 1.0 / qh);
        let mut up_padded = [[0.0f32; 4]; 8];
        up_padded[0] = up4[0];
        up_padded[1] = up4[1];
        write_cb(ctx, &self.cb_vs_sampling_offsets, cast_slice(&up_padded))?;
        unsafe {
            ctx.IASetInputLayout(&self.layout_sampling4);
            let stride = 16u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.sampling_tri_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.RSSetViewports(Some(&[vp_half]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.dof_near2_up_rtv.clone())]), None);
            ctx.VSSetShader(&self.vs_sampling4, None);
            ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_vs_sampling_param.clone()),
                    Some(self.cb_vs_sampling_offsets.clone()),
                ]),
            );
            ctx.PSSetShader(&self.ps_dof_blur_upscale, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_dof_dvr.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.dof_near2_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 6. DepthOfFieldMergeNearFar_Update -> hdr_rtv (RGB write mask preserves HDR.a glare mask!)
        write_cb(ctx, &self.cb_dof_dvr, cast_slice(&dvr_full))?;
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(bs_rgb_only, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(post_vs, None);
            ctx.PSSetShader(&self.ps_dof_merge_near_far, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(cb_common_tex.clone()),
                    Some(self.cb_dof_dvr.clone()),
                    Some(self.cb_dof_weight.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.dof_weight_srv.clone()),
                    Some(self.targets.dof_near1_srv.clone()),
                    Some(self.targets.dof_near2_up_srv.clone()),
                    Some(self.targets.dof_far1_srv.clone()),
                    Some(self.targets.dof_far2_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group the radial blur and scene lighting inputs")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting run_godrays into draw stages")]
    pub(super) fn run_godrays(
        &self,
        ctx: &ID3D11DeviceContext,
        post_vs: &ID3D11VertexShader,
        cb_common_tex: &ID3D11Buffer,
        hdr_rtv: &ID3D11RenderTargetView,
        bright_q_srv: &ID3D11ShaderResourceView,
        view_depth_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        bs_opaque: &ID3D11BlendState,
        env: &EvaluatedEnv,
        view: Mat4,
        proj: Mat4,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let qw = self.targets.q_w as f32;
        let qh = self.targets.q_h as f32;
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;

        // Project directional sun/moon key direction into screen UV
        let light_pos_view = (view * Vec4::new(-env.sun_dir.x, -env.sun_dir.y, -env.sun_dir.z, 0.0)).truncate();
        let clip = proj * Vec4::new(light_pos_view.x, light_pos_view.y, light_pos_view.z.min(-0.1), 1.0);
        let sun_uv = if clip.w.abs() > 1e-4 {
            [
                (0.5 + 0.5 * (clip.x / clip.w)).clamp(0.0, 1.0),
                (0.5 - 0.5 * (clip.y / clip.w)).clamp(0.0, 1.0),
            ]
        } else {
            [0.5, 0.35]
        };

        let dvr_q: [[f32; 4]; 2] = [
            [1.0, 1.0, 1.0 - 0.5 / qw, 1.0 - 0.5 / qh],
            [1.0, 1.0, 1.0 - 0.5 / qw, 1.0 - 0.5 / qh],
        ];
        write_cb(ctx, &self.cb_dof_dvr, cast_slice(&dvr_q))?;

        let vp_q = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: qw,
            Height: qh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        // Pass 1 & 2: iterative RadialBlur.shcd marching samples toward projected light center
        for (pass_idx, (src_srv, dst_rtv)) in [
            (bright_q_srv, &self.targets.godrays_a_rtv),
            (&self.targets.godrays_a_srv, &self.targets.godrays_b_rtv),
        ]
        .into_iter()
        .enumerate()
        {
            let rb = pack_radial_blur_param(
                sun_uv,
                if pass_idx == 0 { 0.80 } else { 0.65 },
                if pass_idx == 0 { 0.16 } else { 0.28 },
            );
            write_cb(ctx, &self.cb_radial_blur, cast_slice(&rb))?;
            unsafe {
                ctx.RSSetViewports(Some(&[vp_q]));
                ctx.OMSetRenderTargets(Some(&[Some(dst_rtv.clone())]), None);
                ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.VSSetShader(post_vs, None);
                ctx.PSSetShader(&self.ps_radial_blur, None);
                ctx.PSSetConstantBuffers(
                    0,
                    Some(&[Some(self.cb_dof_dvr.clone()), Some(self.cb_radial_blur.clone())]),
                );
                ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }

        // Pass 3: Halo.shcd around projected sun direction modulated by ViewDepth sky mask
        let facing = (-light_pos_view.normalize_or_zero().z).clamp(0.0, 1.0);
        let halo_rgb = if env.lightshaft_present {
            env.lightshaft_color
        } else {
            env.dir_light_color_sq
        };
        let halo_cb = pack_halo_param(w / h.max(1.0), sun_uv, halo_rgb, 0.28 * facing);
        write_cb(ctx, &self.cb_halo, cast_slice(&halo_cb))?;
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.halo_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_halo, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_dof_dvr.clone()), Some(self.cb_halo.clone())]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(view_depth_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // Pass 4: GodraysMerge.shcd additively onto hdr_rtv (RGB only, preserving HDR.a)
        write_cb(ctx, &self.cb_godrays_merge, cast_slice(&[0.35f32, 0.14, 0.0, 0.0]))?;
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_add_rgb, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.PSSetShader(&self.ps_godrays_merge, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(cb_common_tex.clone()), Some(self.cb_godrays_merge.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.godrays_b_srv.clone()),
                    Some(self.targets.halo_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group camera history and fullscreen pass resources")]
    pub(super) fn run_motion_blur(
        &self,
        ctx: &ID3D11DeviceContext,
        post_vs: &ID3D11VertexShader,
        depth_copy_srv: &ID3D11ShaderResourceView,
        src_srv: &ID3D11ShaderResourceView,
        dst_rtv: &ID3D11RenderTargetView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        bs_opaque: &ID3D11BlendState,
        cam_vel_mat: Mat4,
        strength: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let s = strength.clamp(0.0, 2.0);

        let mut prev_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut prev_rows, 0, cam_vel_mat, 4);
        write_cb(ctx, &self.cb_mb_prev, cast_slice(&prev_rows))?;
        write_cb(ctx, &self.cb_mb_len, cast_slice(&[s * 0.35, 0.0, 0.0, 0.0]))?;
        write_cb(ctx, &self.cb_mb_strength, cast_slice(&[s * 12.0, 0.0, 0.0, 0.0]))?;

        let vp_half = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: hw,
            Height: hh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[vp_half]));
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(post_vs, None);

            // 1. CameraVelocity.shcd -> mb_vel
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_vel_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_vel, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_prev.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(depth_copy_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 2. CameraSpeed.shcd -> mb_speed
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_speed_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_speed, None);
            ctx.PSSetShaderResources(
                0,
                Some(&[Some(src_srv.clone()), Some(self.targets.mb_vel_srv.clone())]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3. CameraMotionBlur.shcd -> mb_blur
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_blur_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_mb, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_len.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.mb_speed_srv.clone()),
                    Some(self.targets.mb_vel_srv.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 4. CameraMotionBlurMerge.shcd -> dst_rtv (full-res)
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(dst_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_mb_merge, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_strength.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[Some(src_srv.clone()), Some(self.targets.mb_blur_srv.clone())]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
