use anyhow::Result;
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{ID3D11DeviceContext, ID3D11ShaderResourceView};

use super::params::{
    DofCocLutCall, DofPassFrame, dof_disc_offsets_16, dof_upscale_offsets_4, pack_dof_weight_param,
};
use super::{CinematicPasses, dvr_pair, fullscreen_viewport};
use crate::renderer::d3d_helpers::update_dynamic_buffer;

impl CinematicPasses {
    pub(in crate::posteffect) fn update_dof_coc_lut(
        &mut self,
        ctx: &ID3D11DeviceContext,
        call: DofCocLutCall<'_>,
    ) -> Result<bool> {
        let key = [
            call.focus_dist.to_bits(),
            call.aperture_fstop.to_bits(),
            call.cam_near.to_bits(),
            call.cam_far.to_bits(),
            self.targets.width,
            self.targets.height,
        ];
        if self.last_coc_lut_key == Some(key) {
            return Ok(false);
        }
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let param = pack_dof_weight_param(
            call.focus_dist,
            call.aperture_fstop,
            call.cam_near,
            call.cam_far,
            Mat4::IDENTITY,
            0.0,
            self.targets.width as f32,
            self.targets.height as f32,
        );
        update_dynamic_buffer(ctx, &self.cb_dof_weight, &param)?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetDepthStencilState(call.ds_disabled, 0);
            ctx.RSSetState(call.rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.RSSetViewports(Some(&[fullscreen_viewport(256.0, 1.0)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.dof_coc_lut_rtv.clone())]), None);
            ctx.OMSetBlendState(call.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(call.post_vs, None);
            ctx.PSSetShader(&self.ps_dof_coc_lut, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_dof_weight.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        self.last_coc_lut_key = Some(key);
        Ok(true)
    }

    pub(in crate::posteffect) fn run_dof(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: DofPassFrame<'_>,
    ) -> Result<()> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let qw = self.targets.q_w as f32;
        let qh = self.targets.q_h as f32;

        let dvr_full = dvr_pair(w, h, hw, hh);
        let dvr_half = dvr_pair(hw, hh, hw, hh);
        let dvr_quarter = dvr_pair(qw, qh, qw, qh);

        let next_idx = self.run_dof_weight_and_downsample(ctx, &frame, dvr_full)?;
        self.run_dof_split_near_far(ctx, &frame, next_idx, dvr_half)?;
        self.run_dof_bokeh_blur_and_upscale(ctx, &frame, dvr_quarter)?;
        self.run_dof_merge_composite(ctx, &frame, dvr_full)?;
        Ok(())
    }

    fn run_dof_weight_and_downsample(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &DofPassFrame<'_>,
        dvr_full: [[f32; 4]; 2],
    ) -> Result<usize> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;

        let prev_weight = if self.dof_history_valid && frame.depth_prev_valid && frame.enable_taa {
            0.70
        } else {
            0.0
        };
        let weight_cb = pack_dof_weight_param(
            frame.focus_dist,
            frame.aperture_fstop,
            frame.cam_near,
            frame.cam_far,
            frame.prev_proj_inv,
            prev_weight,
            w,
            h,
        );
        update_dynamic_buffer(ctx, &self.cb_dof_weight, &weight_cb)?;

        let prev_idx = self.dof_curr;
        let next_idx = 1 - self.dof_curr;

        // 1. DepthOfFieldWeight_Update -> dof_weight (W x H)
        update_dynamic_buffer(ctx, &self.cb_dof_dvr, cast_slice(&dvr_full))?;
        // SAFETY: The DoF weight pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[fullscreen_viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.dof_weight_rtv.clone())]), None);
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(frame.post_vs, None);
            ctx.PSSetShader(&self.ps_dof_weight, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_dof_dvr.clone()),
                    Some(self.cb_dof_weight.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.hdr_srv.clone()),
                    Some(frame.depth_copy_srv.clone()),
                    Some(frame.dof_mask_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 2. DepthOfFieldDownScale_Update -> dof_source[next] (half_w x half_h)
        // SAFETY: The DoF downsample pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[fullscreen_viewport(hw, hh)]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.dof_source_rtv[next_idx].clone())]),
                None,
            );
            ctx.PSSetShader(&self.ps_dof_downscale, None);
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.dof_weight_srv.clone()),
                    Some(frame.view_pos_srv.clone()),
                    Some(frame.velocity_srv.clone()),
                    Some(frame.depth_prev_srv.clone()),
                    Some(self.targets.dof_source_srv[prev_idx].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.linear_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        self.dof_curr = next_idx;
        self.dof_history_valid = true;
        Ok(next_idx)
    }

    fn run_dof_split_near_far(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &DofPassFrame<'_>,
        src_idx: usize,
        dvr_half: [[f32; 4]; 2],
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;

        // 3. DepthOfFieldDownScaleNearFar_Update (VSSampling16, 2 MRTs: near1 + far1 at half-res)
        let vs_param_rows: [[f32; 4]; 3] = [
            [1.0, 1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0, 0.0],
            [0.5, 0.0, 0.0, 0.0],
        ];
        update_dynamic_buffer(ctx, &self.cb_vs_sampling_param, cast_slice(&vs_param_rows))?;
        let half_disc = dof_disc_offsets_16(1.0 / hw, 1.0 / hh, 1.0);
        update_dynamic_buffer(ctx, &self.cb_vs_sampling_offsets, cast_slice(&half_disc))?;
        update_dynamic_buffer(ctx, &self.cb_dof_dvr, cast_slice(&dvr_half))?;

        // SAFETY: The near/far split pass borrows live same-device layouts, vertex buffers, views, and shaders for the draw.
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
                Some(&[
                    Some(frame.cb_common_tex.clone()),
                    Some(self.cb_dof_dvr.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[Some(self.targets.dof_source_srv[src_idx].clone())]),
            );
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_dof_bokeh_blur_and_upscale(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &DofPassFrame<'_>,
        dvr_quarter: [[f32; 4]; 2],
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let qw = self.targets.q_w as f32;
        let qh = self.targets.q_h as f32;
        let vp_q = fullscreen_viewport(qw, qh);

        // 4. Quarter-res DiscBlur for Far2 & Near2
        let q_disc = dof_disc_offsets_16(1.0 / qw, 1.0 / qh, 1.15);
        update_dynamic_buffer(ctx, &self.cb_dof_dvr, cast_slice(&dvr_quarter))?;
        for (src_half_srv, dst_q_rtv) in [
            (&self.targets.dof_far1_srv, &self.targets.dof_far2_rtv),
            (&self.targets.dof_near1_srv, &self.targets.dof_near2_rtv),
        ] {
            // SAFETY: The 2x2 downscale pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
            unsafe {
                ctx.IASetInputLayout(None);
                ctx.RSSetViewports(Some(&[vp_q]));
                ctx.OMSetRenderTargets(Some(&[Some(self.targets.dof_q_tmp_rtv.clone())]), None);
                ctx.VSSetShader(frame.post_vs, None);
                ctx.PSSetShader(&self.ps_downscale_2x2, None);
                ctx.PSSetShaderResources(0, Some(&[Some(src_half_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
            update_dynamic_buffer(ctx, &self.cb_vs_sampling_offsets, cast_slice(&q_disc))?;
            // SAFETY: The disc blur pass borrows live same-device layouts, vertex buffers, views, and shaders for the draw.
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
                ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }

        // 5. Upscale Near2 -> half-res dof_near2_up via DepthOfFieldBlurUpscale_Update (VSSampling4)
        let up4 = dof_upscale_offsets_4(1.0 / qw, 1.0 / qh);
        let mut up_padded = [[0.0f32; 4]; 8];
        up_padded[0] = up4[0];
        up_padded[1] = up4[1];
        update_dynamic_buffer(ctx, &self.cb_vs_sampling_offsets, cast_slice(&up_padded))?;
        // SAFETY: The blur upscale pass borrows live same-device layouts, vertex buffers, views, and shaders for the draw.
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
            ctx.RSSetViewports(Some(&[fullscreen_viewport(hw, hh)]));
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
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_dof_merge_composite(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &DofPassFrame<'_>,
        dvr_full: [[f32; 4]; 2],
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;

        // 6. DepthOfFieldMergeNearFar_Update -> hdr_rtv (RGB write mask preserves HDR.a glare mask!)
        update_dynamic_buffer(ctx, &self.cb_dof_dvr, cast_slice(&dvr_full))?;
        // SAFETY: The DoF merge pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.RSSetViewports(Some(&[fullscreen_viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(frame.hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(frame.bs_rgb_only, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(frame.post_vs, None);
            ctx.PSSetShader(&self.ps_dof_merge_near_far, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_common_tex.clone()),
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
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
