mod composite;
mod forward_transparent;
mod gbuffer;
mod readback_debug;
mod vfx_dispatch;
mod water_pass;

use anyhow::Result;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{ID3D11DepthStencilView, ID3D11RenderTargetView};

use super::Renderer;
use super::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use super::params::pack_ambient_param_single;
use super::posteffect::DOF_COC_LUT_RANGE;
use crate::assets::avfx::ApricotRenderBucket;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::frame_state::FrameInputs;

impl Renderer {
    pub(super) fn bind_dummy_vbs(&self) {
        let dummy_zero_strides = [0u32, 0u32];
        let dummy_zero_offsets = [0u32, 0u32];
        let dummy_bufs = [
            Some(self.states.dummy_vb_white.clone()),
            Some(self.states.dummy_vb_zero.clone()),
        ];
        // SAFETY: Slots 3 and 4 each have a retained dummy VB, a zero stride and a zero offset; all
        // three arrays have length two.
        unsafe {
            self.gpu.ctx.IASetVertexBuffers(
                3,
                2,
                Some(dummy_bufs.as_ptr()),
                Some(dummy_zero_strides.as_ptr()),
                Some(dummy_zero_offsets.as_ptr()),
            );
        }
    }

    pub(super) fn update_ambient_single_cb(
        &self,
        view: Mat4,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        env_loc_idx: u32,
    ) -> Result<()> {
        let single_amb = pack_ambient_param_single(
            &self.scene_gpu.env,
            eval_env,
            view,
            level_scale,
            self.scene_gpu.has_cubemap,
            env_loc_idx,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_ambient_single, &single_amb)
    }

    pub(super) fn render_outdoor_sky_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        if self.sky.is_none() {
            self.sky = Some(super::sky_pass::SkyPass::new(&self.gpu.device)?);
        }
        if let Some(sky) = self.sky.as_ref() {
            let params = super::sky_pass::SkyDrawParams {
                ctx: &self.gpu.ctx,
                hdr_rtv: &self.gpu.targets.hdr_rtv,
                ds_disabled: &self.states.ds_disabled,
                bs_opaque: &self.states.bs_opaque,
                rs_cull_none: &self.states.raster.cull_none,
                eval_env: frame.eval_env,
                view: frame.view,
                proj: frame.proj,
                hdr_scale: frame.hdr_scale,
            };
            sky.draw(&params)?;
        }
        Ok(())
    }

    pub(super) fn render_precipitation_pass(&mut self, frame: &FrameInputs<'_>) -> Result<usize> {
        let is_indoor = frame.options.atmosphere.is_indoor || self.scene_gpu.env.is_indoor_housing;
        if is_indoor || (frame.eval_env.rain_density <= 1e-3 && frame.eval_env.snow_density <= 1e-3)
        {
            return Ok(0);
        }
        if self.precipitation.is_none() {
            self.precipitation = Some(super::precipitation::PrecipitationPass::new(
                &self.gpu.device,
            )?);
        }
        if let Some(precip) = self.precipitation.as_ref() {
            let params = super::precipitation::PrecipitationDrawParams {
                ctx: &self.gpu.ctx,
                hdr_rtv: &self.gpu.targets.hdr_rtv,
                depth_dsv: &self.gpu.targets.depth_dsv,
                ds_depth_read_only: &self.states.ds_depth_read_only,
                bs_alpha_hdr: &self.states.bs_alpha_hdr,
                rs_cull_none: &self.states.raster.cull_none,
                camera: frame.camera,
                eval_env: frame.eval_env,
                vp_mat: frame.vp_mat,
                elapsed_sec: frame.elapsed_sec,
                hdr_scale: frame.hdr_scale,
                is_indoor,
            };
            return precip.draw(&params);
        }
        Ok(0)
    }
}
