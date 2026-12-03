mod dof;
mod godrays;
mod motion_blur;
mod params;
mod targets;

pub(super) use self::params::{DofCocLutCall, DofPassFrame, GodraysPassFrame, MotionBlurPassFrame};
#[cfg(test)]
pub use self::params::{
    dof_disc_offsets_16, dof_upscale_offsets_4, pack_dof_weight_param, pack_halo_param,
    pack_radial_blur_param,
};

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

use self::targets::{CinematicTargets, create_add_rgb_blend, create_sampling_triangle};
use crate::assets::FastSqPack;
use crate::renderer::d3d_helpers::{
    create_dynamic_cb, create_rt_target, load_shcd_ps_fast, load_shcd_vs_fast,
};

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
    last_coc_lut_key: Option<[u32; 6]>,
    targets: CinematicTargets,
}

impl CinematicPasses {
    pub(super) fn new(
        device: &ID3D11Device,
        fast: &FastSqPack,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut pool = fast.new_reader_pool();
        let (vs_sampling4, bc4) = load_shcd_vs_fast(
            device,
            fast,
            &mut pool,
            "shader/sm5/posteffect/VSSampling4.shcd",
        )?;
        let (vs_sampling16, bc16) = load_shcd_vs_fast(
            device,
            fast,
            &mut pool,
            "shader/sm5/posteffect/VSSampling16.shcd",
        )?;
        let (layout_sampling4, layout_sampling16, sampling_tri_vb) =
            create_sampling_triangle(device, &bc4, &bc16)?;

        let ps_downscale_2x2 = load_shcd_ps_fast(
            device,
            fast,
            &mut pool,
            "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
        )?;
        let ps_dof_coc_lut = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[0])?;
        let ps_dof_weight = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[1])?;
        let ps_dof_downscale = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[3])?;
        let ps_dof_downscale_near_far =
            load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[5])?;
        let ps_dof_disc_blur = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[6])?;
        let ps_dof_blur_upscale = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[8])?;
        let ps_dof_merge_near_far = load_shcd_ps_fast(device, fast, &mut pool, DOF_SHCD_PATHS[10])?;

        let ps_cam_vel = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[0])?;
        let ps_cam_speed = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[1])?;
        let ps_cam_mb = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[2])?;
        let ps_cam_mb_merge = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[3])?;
        let ps_radial_blur = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[4])?;
        let ps_godrays_merge = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[5])?;
        let ps_halo = load_shcd_ps_fast(device, fast, &mut pool, CINEMATIC_SHCD_PATHS[6])?;

        let (_, dof_coc_lut_rtv, dof_coc_lut_srv) =
            create_rt_target(device, 256, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

        let cb_vs_sampling_param = create_dynamic_cb(device, 48)?;
        let cb_vs_sampling_offsets = create_dynamic_cb(device, 128)?;
        let cb_dof_dvr = create_dynamic_cb(device, 32)?;
        let cb_dof_weight = create_dynamic_cb(device, 192)?;
        let cb_mb_prev = create_dynamic_cb(device, 64)?;
        let cb_mb_len = create_dynamic_cb(device, 16)?;
        let cb_mb_strength = create_dynamic_cb(device, 16)?;
        let cb_radial_blur = create_dynamic_cb(device, 16)?;
        let cb_halo = create_dynamic_cb(device, 48)?;
        let cb_godrays_merge = create_dynamic_cb(device, 16)?;

        let bs_add_rgb = create_add_rgb_blend(device)?;
        let targets = CinematicTargets::new(device, width, height)?;

        Ok(Self {
            vs_sampling4,
            vs_sampling16,
            layout_sampling4,
            layout_sampling16,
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
            last_coc_lut_key: None,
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
        self.last_coc_lut_key = None;
        Ok(())
    }

    pub(super) fn reset_history(&mut self) {
        self.dof_history_valid = false;
    }

    pub(super) fn dof_coc_lut_srv(&self) -> &ID3D11ShaderResourceView {
        &self.dof_coc_lut_srv
    }
}

pub(super) fn fullscreen_viewport(width: f32, height: f32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: width,
        Height: height,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}

pub(super) fn dvr_pair(src_w: f32, src_h: f32, dst_w: f32, dst_h: f32) -> [[f32; 4]; 2] {
    [
        [1.0, 1.0, 1.0 - 0.5 / src_w, 1.0 - 0.5 / src_h],
        [1.0, 1.0, 1.0 - 0.5 / dst_w, 1.0 - 0.5 / dst_h],
    ]
}
