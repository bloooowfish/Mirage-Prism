use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::cinematic::MotionBlurPassFrame;
use super::color_lut::{pack_chromatic_aberration_params, pack_vignetting_param};
use super::{PostEffectPipeline, PostOutputSlot, PostTonemapFrame};
use crate::renderer::d3d_helpers::update_dynamic_buffer;

pub(super) struct TemporalHistoryState {
    pub(super) color_lut_ring_idx: usize,
    pub(super) last_lut_curve: [f32; 4],
    pub(super) glare_curr: usize,
    pub(super) glare_history_valid: bool,
    pub(super) depth_prev_valid: bool,
    pub(super) taa_curr: usize,
    pub(super) taa_history_valid: bool,
}

impl Default for TemporalHistoryState {
    fn default() -> Self {
        Self {
            color_lut_ring_idx: 0,
            last_lut_curve: [0.0, 1.0, 0.0, 0.0],
            glare_curr: 0,
            glare_history_valid: false,
            depth_prev_valid: false,
            taa_curr: 0,
            taa_history_valid: false,
        }
    }
}

impl PostEffectPipeline {
    pub(super) fn run_taa_and_fxaa(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PostTonemapFrame<'_>,
        use_cf: bool,
    ) -> Result<PostOutputSlot> {
        let taa_idx = self.run_taa_resolve(ctx, frame, use_cf)?;
        let resolved_color_srv = match taa_idx {
            Some(idx) => &self.targets.taa_srv[idx],
            None if use_cf => &self.targets.post_b_srv,
            None => &self.targets.post_a_srv,
        };

        // FXAALuma packs perceptual luma into alpha for FXAA. The TAA resolve already writes the
        // same luma into `.a`, so with TAA + FXAA the history target feeds FXAA directly (FXAA
        // writes `post_ldr`, leaving the history untouched). When TAA runs without FXAA,
        // Vignetting, or Pass15Overlay writing back into `slot_rtv(out_slot)`, later stages read
        // `taa_srv[idx]` directly. With Vignetting or an overlay but no FXAA, the luma pass below
        // stays as a protective copy so those writes never reach next frame's TAA history.
        let mut out_slot = if let Some(idx) = taa_idx
            && frame.enable_fxaa
        {
            self.run_fxaa_apply(ctx, frame.linear_clamp, PostOutputSlot::Taa(idx))?;
            PostOutputSlot::PostLdr
        } else if let Some(idx) = taa_idx
            && !frame.enable_fxaa
            && !frame.enable_vignette
            && !frame.has_overlay_vfx
        {
            PostOutputSlot::Taa(idx)
        } else if !frame.enable_fxaa && !frame.enable_taa {
            if use_cf {
                PostOutputSlot::PostB
            } else {
                PostOutputSlot::PostA
            }
        } else {
            let luma_in_a = use_cf && !frame.enable_taa;
            let luma_slot = if luma_in_a {
                PostOutputSlot::PostA
            } else {
                PostOutputSlot::PostB
            };
            self.run_fxaa_luma(ctx, frame.point_clamp, resolved_color_srv, luma_slot)?;
            if frame.enable_fxaa {
                self.run_fxaa_apply(ctx, frame.linear_clamp, luma_slot)?;
                PostOutputSlot::PostLdr
            } else {
                luma_slot
            }
        };

        if frame.enable_vignette {
            self.run_vignetting(ctx, out_slot)?;
        }
        if frame.chromatic_aberration > 0.001 {
            out_slot = self.run_chromatic_aberration(
                ctx,
                frame.linear_clamp,
                out_slot,
                frame.chromatic_aberration,
            )?;
        }
        Ok(out_slot)
    }

    fn run_taa_resolve(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PostTonemapFrame<'_>,
        use_cf: bool,
    ) -> Result<Option<usize>> {
        if !frame.enable_taa {
            self.history.taa_history_valid = false;
            return Ok(None);
        }
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let current_color_srv = if use_cf {
            &self.targets.post_b_srv
        } else {
            &self.targets.post_a_srv
        };
        let prev_idx = self.history.taa_curr;
        let next_idx = 1 - self.history.taa_curr;
        self.history.taa_curr = next_idx;
        let reset_flag = if self.history.taa_history_valid {
            0.0f32
        } else {
            1.0f32
        };
        let depth_prev_flag = if self.history.depth_prev_valid {
            1.0f32
        } else {
            0.0f32
        };
        let taa_cb: [[f32; 4]; 2] = [
            [w, h, 1.0 / w, 1.0 / h],
            [reset_flag, 0.16, 1.25, depth_prev_flag],
        ];
        update_dynamic_buffer(ctx, &self.buffers.cb_taa, cast_slice(&taa_cb))?;
        // SAFETY: The fullscreen TAA resolve reads distinct current/history/velocity/depth SRVs into `taa_rtv[next_idx]` and unbinds SRVs immediately after drawing.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.taa_rtv[next_idx].clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.taa_ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_taa.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(current_color_srv.clone()),
                    Some(self.targets.taa_srv[prev_idx].clone()),
                    Some(frame.velocity_srv.clone()),
                    Some(frame.depth_copy_srv.clone()),
                    Some(frame.depth_prev_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.linear_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        self.history.taa_history_valid = true;
        Ok(Some(next_idx))
    }

    fn run_fxaa_luma(
        &self,
        ctx: &ID3D11DeviceContext,
        point_clamp: &ID3D11SamplerState,
        src_srv: &ID3D11ShaderResourceView,
        dst_slot: PostOutputSlot,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let luma_dst_rtv = self.slot_rtv(dst_slot);
        // SAFETY: The fullscreen FXAALuma pass writes to `luma_dst_rtv` while reading a distinct `src_srv` and unbinds SRVs after drawing.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(luma_dst_rtv.clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_fxaa_luma, None);
            ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_fxaa_apply(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        src_slot: PostOutputSlot,
    ) -> Result<()> {
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let fxaa_input_srv = self.slot_srv(src_slot);
        let res_cb: [[f32; 4]; 2] = [[1.0 / w, 1.0 / h, 1.0 - 0.5 / w, 1.0 - 0.5 / h], [0.0; 4]];
        let fxaa_param: [f32; 4] = [1.0 / w, 1.0 / h, 0.5, 0.15];
        update_dynamic_buffer(ctx, &self.buffers.cb_fxaa_res, cast_slice(&res_cb))?;
        update_dynamic_buffer(ctx, &self.buffers.cb_fxaa_param, cast_slice(&fxaa_param))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_ldr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_fxaa, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.buffers.cb_fxaa_res.clone()),
                    Some(self.buffers.cb_fxaa_param.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(fxaa_input_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_vignetting(&self, ctx: &ID3D11DeviceContext, out_slot: PostOutputSlot) -> Result<()> {
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let active_rtv = self.slot_rtv(out_slot).clone();
        let vig_cb = pack_vignetting_param(w, h, 1.0);
        update_dynamic_buffer(ctx, &self.buffers.cb_vignette, cast_slice(&vig_cb))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(active_rtv)]), None);
            ctx.OMSetBlendState(&self.states.bs_fog_blend, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.vignette_vs, None);
            ctx.PSSetShader(&self.shaders.ps_vignetting, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_vignette.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn run_chromatic_aberration(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        in_slot: PostOutputSlot,
        strength: f32,
    ) -> Result<PostOutputSlot> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let ca_slot = if in_slot == PostOutputSlot::PostA {
            PostOutputSlot::PostB
        } else {
            PostOutputSlot::PostA
        };
        let ca_in_srv = self.slot_srv(in_slot).clone();
        let ca_dst_rtv = self.slot_rtv(ca_slot).clone();
        let (ca0, ca1) = pack_chromatic_aberration_params(strength);
        update_dynamic_buffer(ctx, &self.buffers.cb_ca_param, &ca0)?;
        update_dynamic_buffer(ctx, &self.buffers.cb_ca_colors, &ca1)?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(ca_dst_rtv)]), None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_chromatic_aberration, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.buffers.cb_ca_param.clone()),
                    Some(self.buffers.cb_ca_colors.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(ca_in_srv)]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(ca_slot)
    }

    pub(super) fn run_motion_blur_pass(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PostTonemapFrame<'_>,
        slot: PostOutputSlot,
    ) -> Result<PostOutputSlot> {
        if !frame.enable_motion_blur || frame.motion_blur_strength <= 0.001 {
            return Ok(slot);
        }
        self.ensure_cinematic()?;
        let (src_srv, dst_rtv, next_slot) = match slot {
            PostOutputSlot::PostA => (
                &self.targets.post_a_srv,
                &self.targets.post_b_rtv,
                PostOutputSlot::PostB,
            ),
            PostOutputSlot::PostB => (
                &self.targets.post_b_srv,
                &self.targets.post_a_rtv,
                PostOutputSlot::PostA,
            ),
            PostOutputSlot::PostLdr => (
                &self.targets.post_ldr_srv,
                &self.targets.post_a_rtv,
                PostOutputSlot::PostA,
            ),
            PostOutputSlot::Taa(idx) => (
                &self.targets.taa_srv[idx],
                &self.targets.post_a_rtv,
                PostOutputSlot::PostA,
            ),
        };
        self.cinematic.as_mut().unwrap().run_motion_blur(
            ctx,
            MotionBlurPassFrame {
                post_vs: &self.shaders.post_vs,
                depth_copy_srv: frame.depth_copy_srv,
                src_srv,
                dst_rtv,
                linear_clamp: frame.linear_clamp,
                point_clamp: frame.point_clamp,
                bs_opaque: &self.states.bs_opaque,
                cam_vel_mat: frame.cam_vel_mat,
                strength: frame.motion_blur_strength,
            },
        )?;
        Ok(next_slot)
    }
}
