use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::cinematic::DofPassFrame;
use super::color_lut::{
    build_color_filter_dark_cb, generate_color_filter_lut, is_color_filter_active,
};
use super::targets::{update_a8_lut, viewport};
use super::{PostEffectPipeline, PreTonemapFrame, ToneAdjustFrame};
use crate::assets::env::EvaluatedEnv;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::types::OutputLutMode;

impl PostEffectPipeline {
    pub(super) fn run_dof_pass(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PreTonemapFrame<'_>,
    ) -> Result<()> {
        if !frame.enable_dof {
            if let Some(cinematic) = &mut self.cinematic {
                cinematic.reset_history();
            }
            return Ok(());
        }
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        self.ensure_cinematic()?;
        self.cinematic.as_mut().unwrap().run_dof(
            ctx,
            DofPassFrame {
                post_vs: &self.shaders.post_vs,
                cb_common_tex: &self.buffers.cb_common_tex,
                hdr_rtv: frame.hdr_rtv,
                hdr_srv: frame.hdr_srv,
                view_pos_srv: frame.view_pos_srv,
                depth_copy_srv: frame.depth_copy_srv,
                depth_prev_srv: frame.depth_prev_srv,
                velocity_srv: frame.velocity_srv,
                dof_mask_srv: frame.dof_mask_srv,
                linear_clamp: frame.linear_clamp,
                point_clamp: frame.point_clamp,
                bs_opaque: &self.states.bs_opaque,
                bs_rgb_only: &self.states.bs_rgb_only,
                prev_proj_inv: frame.prev_proj_inv,
                cam_near: frame.cam_near,
                cam_far: frame.cam_far,
                focus_dist: frame.dof_focus_dist,
                aperture_fstop: frame.dof_aperture,
                depth_prev_valid: self.history.depth_prev_valid,
                enable_taa: frame.enable_taa,
            },
        )?;
        self.reset_fullscreen_state(ctx, frame.rs_cull_none, w, h);
        Ok(())
    }
    pub(super) fn run_tonemapping(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &PreTonemapFrame<'_>,
        active_lum_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        // Retail cToneMapParam (`0x140365BB0`): max_lum = 1/hdrScale when auto-exposure ON, else 4.0
        let max_lum = self.eye.frame_max_lum;
        let hs = self.eye.frame_hdr_scale;
        let lut_w = 1024.0f32;
        let tm_params: [[f32; 4]; 2] = [
            [
                frame.env.tonemap_blend.clamp(0.0, 1.0),
                frame.env.tonemap_curve_blend.clamp(0.0, 1.0),
                1.0 / max_lum,
                0.0,
            ],
            [
                0.5 / lut_w,
                1.0 - 0.5 / lut_w,
                lut_w * max_lum / (lut_w - 1.0),
                0.5 * max_lum / (lut_w - 1.0),
            ],
        ];
        update_dynamic_buffer(ctx, &self.buffers.cb_tonemap, cast_slice(&tm_params))?;
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_common_tex,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            // 1. ToneMapLut.shcd -> 1024x1 R16G16B16A16_FLOAT LUT
            ctx.RSSetViewports(Some(&[viewport(lut_w, 1.0)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.luminance.tonemap_lut_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_tonemap_lut, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_tonemap.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(active_lum_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 2. ToneMapping.shcd (scales by 1/hdrScale -> squares sqrt HDR -> applies LUT -> sqrt)
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_a_rtv.clone())]), None);
            ctx.PSSetShader(&self.shaders.ps_tonemapping, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.buffers.cb_common_tex.clone()),
                    Some(self.buffers.cb_tonemap.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.hdr_srv.clone()),
                    Some(self.luminance.tonemap_lut_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    pub(super) fn run_soft_focus(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        w: f32,
        h: f32,
        strength: f32,
    ) -> Result<()> {
        let sf = strength.clamp(0.0, 1.0);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let (dim_w, dim_h) = self.targets.bloom_dims[0];
        let glare_step = [1.0 / w.max(1.0), 1.0 / h.max(1.0), 0.0, 0.0];
        let sf_param = [1.0 - 0.5 / w.max(1.0), 1.0 - 0.5 / h.max(1.0), sf, sf / 9.0];
        update_dynamic_buffer(ctx, &self.buffers.cb_glare_step, cast_slice(&glare_step))?;
        update_dynamic_buffer(ctx, &self.buffers.cb_glare, cast_slice(&sf_param))?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(dim_w as f32, dim_h as f32)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[0].clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.glare_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare_step.clone())]));
            ctx.PSSetShader(&self.shaders.ps_soft_focus, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.post_a_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        self.run_bloom_blur_pass(
            ctx,
            0,
            &self.targets.bloom_a_srv[0],
            dim_w,
            dim_h,
            linear_clamp,
        )?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_a_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_glare_add, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_glare_comp, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    pub(super) fn run_color_filter(
        &mut self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        env: &EvaluatedEnv,
    ) -> Result<bool> {
        if !is_color_filter_active(&env.color_filter) {
            return Ok(false);
        }
        let curve = [
            env.color_filter.black_point,
            env.color_filter.white_point,
            env.color_filter.curve_mid,
            env.color_filter.curve_s,
        ];
        if (0..4).any(|i| (curve[i] - self.history.last_lut_curve[i]).abs() > 1e-4) {
            self.history.color_lut_ring_idx = (self.history.color_lut_ring_idx + 1) % 3;
            let lut = generate_color_filter_lut(curve[0], curve[1], curve[2], curve[3]);
            update_a8_lut(
                ctx,
                &self.color.color_lut_ring[self.history.color_lut_ring_idx].0,
                &lut,
            )?;
            self.history.last_lut_curve = curve;
        }
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let cf_cb = build_color_filter_dark_cb(&env.color_filter);
        update_dynamic_buffer(ctx, &self.buffers.cb_cf_mat, cast_slice(&cf_cb.main_matrix))?;
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_cf_dark_mat,
            cast_slice(&cf_cb.dark_matrix),
        )?;
        update_dynamic_buffer(ctx, &self.buffers.cb_cf_lut, cast_slice(&cf_cb.lut_param))?;
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_cf_dark_param,
            cast_slice(&cf_cb.dark_param),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_b_rtv.clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_color_filter, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.buffers.cb_cf_mat.clone()),
                    Some(self.buffers.cb_cf_dark_mat.clone()),
                    Some(self.buffers.cb_cf_lut.clone()),
                    Some(self.buffers.cb_cf_dark_param.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.post_a_srv.clone()),
                    Some(
                        self.color.color_lut_ring[self.history.color_lut_ring_idx]
                            .1
                            .clone(),
                    ),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(true)
    }

    pub(super) fn execute_tone_adjust_impl(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: ToneAdjustFrame<'_>,
    ) -> Result<()> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        self.reset_fullscreen_state(ctx, frame.rs_cull_none, w, h);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let tone_adjust_in_srv = self.slot_srv(frame.input_slot);

        // View 31 (`0xCFFFFFFF`): retail `ToneAdjust.shcd` into SwapChain backbuffer
        let gamma_power = frame.gamma.clamp(0.5, 2.0);
        let lut_blend = if frame.lut_mode == OutputLutMode::Off {
            0.0
        } else {
            frame.lut_strength.clamp(0.0, 1.0)
        };
        let ta_param: [[f32; 4]; 2] = [[0.0, 0.0, lut_blend, gamma_power], [0.0; 4]];
        update_dynamic_buffer(ctx, &self.buffers.cb_tone_adjust, cast_slice(&ta_param))?;
        // SAFETY: The fullscreen opaque triangle overwrites every pixel of `present_rtv`.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(frame.present_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_tone_adjust, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_tone_adjust.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(tone_adjust_in_srv.clone()),
                    Some(self.color.tone_adjust_luts[frame.lut_mode as usize].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }
}
