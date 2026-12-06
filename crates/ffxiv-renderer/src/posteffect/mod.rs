mod bloom;
mod cinematic;
mod color_lut;
mod eye_adaptation;
mod fog;
mod frames;
mod glare_source;
mod init;
mod luminance_readback;
pub mod metering;
mod shaders;
mod taa_fxaa;
mod targets;
mod tonemap_color;

pub use self::frames::{
    DofCocLutParams, FogPassFrame, PostTonemapFrame, PreTonemapFrame, ToneAdjustFrame,
};
pub(super) use glare_source::GlareSourceFrame;

use std::sync::Arc;

use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};

pub use self::cinematic::DOF_COC_LUT_RANGE;
#[cfg(test)]
pub use self::cinematic::{
    CINEMATIC_SHCD_PATHS, DOF_SHCD_PATHS, dof_disc_offsets_16, dof_upscale_offsets_4,
    pack_dof_weight_param, pack_halo_param, pack_radial_blur_param,
};
use self::cinematic::{CinematicPasses, DofCocLutCall};
#[cfg(test)]
pub use self::color_lut::{
    OUTPUT_LUT_PATHS as OUTPUT_LUT_PATHS_TEST, build_color_filter_matrix, build_dark_filter_matrix,
    generate_color_filter_lut as generate_cf_lut_test, is_color_filter_active as is_cf_active_test,
    pack_chromatic_aberration_params as pack_chromatic_aberration_params_test,
    pack_glare_source_param as pack_glare_source_param_test,
    pack_view_depth_factor as pack_view_depth_factor_test,
    pack_vignetting_param as pack_vignetting_param_test, parse_output_lut_3d_bgrx,
    step_hdr_scale_ema as step_hdr_scale_ema_test,
};
use self::eye_adaptation::EyeAdaptationState;
use self::init::{
    ColorResources, LuminanceResources, PostConstantBuffers, PostShaders, PostStates,
};
use self::taa_fxaa::TemporalHistoryState;
#[cfg(test)]
pub(crate) use self::targets::{POST_HDR_FORMAT, POST_LDR_FORMAT};
use self::targets::{PostTargets, viewport};
use crate::assets::FastSqPack;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOutputSlot {
    PostA,
    PostB,
    PostLdr,
    Taa(usize),
}

/// Native FFXIV 7.58 post-processing chain:
/// Eye Adaptation -> Bloom (`ViewDepth` + temporal `GlareSource.shcd` + `BrightPassFilterUpdate` +
/// `GaussBlur5x5_Linear` + `DownScale2x2_Linear` + `GaussBlur5x5_Linear` + `BloomBlur_Linear` H+V +
/// `GlareMerge` + `MergeTextures1` + `GlareComposite` onto `hdr_rtv`) -> `ToneMapLut` (`1024x1`) ->
/// `ToneMapping` -> `ColorFilter_DarkBlend` -> `TAA` + `FXAALuma` + `FXAA` + optional `Vignetting` ->
/// View 31 `ToneAdjust`; plus Pass 10 `Fog_GU`.
pub struct PostEffectPipeline {
    device: ID3D11Device,
    fast_sqpack: Arc<FastSqPack>,
    shaders: PostShaders,
    luminance: LuminanceResources,
    color: ColorResources,
    buffers: PostConstantBuffers,
    states: PostStates,
    eye: EyeAdaptationState,
    history: TemporalHistoryState,
    cinematic: Option<CinematicPasses>,
    last_fog_lut_key: Option<[u32; 5]>,
    fog_drs_written: bool,
    targets: PostTargets,
}

impl PostEffectPipeline {
    pub(super) fn ensure_cinematic(&mut self) -> Result<()> {
        if self.cinematic.is_none() {
            self.cinematic = Some(CinematicPasses::new(
                &self.device,
                &self.fast_sqpack,
                self.targets.width,
                self.targets.height,
            )?);
        }
        Ok(())
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        if self.targets.width == width && self.targets.height == height {
            return Ok(());
        }
        self.targets = PostTargets::new(device, width, height)?;
        if let Some(cinematic) = &mut self.cinematic {
            cinematic.resize(device, width, height)?;
        }
        self.history.glare_curr = 0;
        self.history.glare_history_valid = false;
        self.history.depth_prev_valid = false;
        self.history.taa_curr = 0;
        self.history.taa_history_valid = false;
        Ok(())
    }

    pub fn reset_history(&mut self) {
        self.history.glare_history_valid = false;
        self.history.depth_prev_valid = false;
        self.history.taa_history_valid = false;
        if let Some(cinematic) = &mut self.cinematic {
            cinematic.reset_history();
        }
    }

    pub fn mark_depth_prev_valid(&mut self) {
        self.history.depth_prev_valid = true;
    }

    pub fn invalidate_depth_prev(&mut self) {
        self.history.depth_prev_valid = false;
    }

    pub fn begin_frame_hdr_scale(
        &mut self,
        ctx: &ID3D11DeviceContext,
        enable_auto_exposure: bool,
        blocking_readback: bool,
    ) -> f32 {
        self.eye.begin_frame_hdr_scale(
            ctx,
            &self.luminance.adapt_readback_ring,
            enable_auto_exposure,
            blocking_readback,
        )
    }

    pub fn current_hdr_scale(&self) -> f32 {
        self.eye.frame_hdr_scale
    }

    pub fn dof_coc_lut_srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.cinematic.as_ref().map(|c| c.dof_coc_lut_srv())
    }

    pub fn update_dof_coc_lut(
        &mut self,
        ctx: &ID3D11DeviceContext,
        rs_cull_none: &ID3D11RasterizerState,
        params: DofCocLutParams,
    ) -> Result<bool> {
        self.ensure_cinematic()?;
        self.cinematic.as_mut().unwrap().update_dof_coc_lut(
            ctx,
            DofCocLutCall {
                post_vs: &self.shaders.post_vs,
                ds_disabled: &self.states.ds_disabled,
                rs_cull_none,
                bs_opaque: &self.states.bs_opaque,
                cam_near: params.cam_near,
                cam_far: params.cam_far,
                focus_dist: params.focus_dist,
                aperture_fstop: params.aperture_fstop,
            },
        )
    }

    pub fn current_adapted_lum_srv(&self, enable_auto_exposure: bool) -> &ID3D11ShaderResourceView {
        if enable_auto_exposure && self.eye.adapt_valid {
            &self.luminance.adapted_auto[self.eye.adapt_idx].srv
        } else {
            &self.luminance.adapted_lum_srv
        }
    }

    pub fn post_a_rtv(&self) -> &ID3D11RenderTargetView {
        &self.targets.post_a_rtv
    }

    pub fn slot_rtv(&self, slot: PostOutputSlot) -> &ID3D11RenderTargetView {
        match slot {
            PostOutputSlot::PostA => &self.targets.post_a_rtv,
            PostOutputSlot::PostB => &self.targets.post_b_rtv,
            PostOutputSlot::PostLdr => &self.targets.post_ldr_rtv,
            PostOutputSlot::Taa(idx) => &self.targets.taa_rtv[idx],
        }
    }

    fn slot_srv(&self, slot: PostOutputSlot) -> &ID3D11ShaderResourceView {
        match slot {
            PostOutputSlot::PostA => &self.targets.post_a_srv,
            PostOutputSlot::PostB => &self.targets.post_b_srv,
            PostOutputSlot::PostLdr => &self.targets.post_ldr_srv,
            PostOutputSlot::Taa(idx) => &self.targets.taa_srv[idx],
        }
    }

    pub(super) fn reset_fullscreen_state(
        &self,
        ctx: &ID3D11DeviceContext,
        rs_cull_none: &ID3D11RasterizerState,
        w: f32,
        h: f32,
    ) {
        // SAFETY: The viewport is borrowed for the call and each bound pipeline state belongs to the context device.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            ctx.OMSetDepthStencilState(&self.states.ds_disabled, 0);
            ctx.RSSetState(rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
    }

    pub fn execute_pre_tonemap(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: PreTonemapFrame<'_>,
    ) -> Result<()> {
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        self.reset_fullscreen_state(ctx, frame.rs_cull_none, w, h);

        let hs = self.eye.frame_hdr_scale;
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_common_tex,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;
        let active_lum_srv = self.run_eye_adaptation(ctx, &frame)?;
        self.run_dof_pass(ctx, &frame)?;
        self.run_bloom_and_godrays(ctx, &frame)?;
        self.run_tonemapping(ctx, &frame, &active_lum_srv)
    }

    pub fn execute_post_tonemap(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: PostTonemapFrame<'_>,
    ) -> Result<PostOutputSlot> {
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        self.reset_fullscreen_state(ctx, frame.rs_cull_none, w, h);

        if frame.soft_focus > 0.001 {
            self.run_soft_focus(ctx, frame.linear_clamp, w, h, frame.soft_focus)?;
        }

        let use_cf = self.run_color_filter(ctx, frame.linear_clamp, frame.env)?;
        let slot = self.run_taa_and_fxaa(ctx, &frame, use_cf)?;
        self.run_motion_blur_pass(ctx, &frame, slot)
    }

    pub fn execute_tone_adjust(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: ToneAdjustFrame<'_>,
    ) -> Result<()> {
        self.execute_tone_adjust_impl(ctx, frame)
    }

    pub fn run_fog_pass(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: FogPassFrame<'_>,
    ) -> Result<()> {
        self.run_fog_pass_impl(ctx, frame)
    }
}
