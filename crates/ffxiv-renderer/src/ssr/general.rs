use anyhow::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_VIEWPORT, ID3D11DeviceContext, ID3D11SamplerState,
};

use super::params::{GeneralSsrFrame, pack_general_reflection_param, pack_screen_param};
use super::{SsrPipeline, viewport};
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};

impl SsrPipeline {
    /// Executes Pass 9 General SSR (`ReflectionNormal -> Mask -> Raytrace -> Mip Blur -> Distortion -> Merge`).
    pub fn render_general_ssr(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: GeneralSsrFrame<'_>,
    ) -> Result<()> {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let half_vp = viewport(hw, hh);

        unbind_ps_srvs(ctx);
        let base_cb = pack_general_reflection_param(hw, hh, 0, 2.5, 0.8, false);
        update_dynamic_buffer(ctx, &self.cb_refl, &base_cb)?;
        let screen_cb = pack_screen_param(hw, hh);
        update_dynamic_buffer(ctx, &self.cb_screen, &screen_cb)?;

        self.run_general_normal_mask(ctx, &frame, half_vp);
        self.run_general_raytrace(ctx, &frame);
        self.run_general_mip_blur(ctx, frame.linear_clamp)?;
        self.run_general_composite(ctx, &frame, half_vp, &base_cb)?;
        Ok(())
    }

    fn run_general_normal_mask(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &GeneralSsrFrame<'_>,
        half_vp: D3D11_VIEWPORT,
    ) {
        // SAFETY: All bound render targets, depth-stencil view, input layout, vertex buffer, shaders,
        // constant buffers, SRVs, and samplers belong to the active D3D11 device and stay live.
        unsafe {
            ctx.ClearDepthStencilView(
                &self.targets.ssr_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&self.targets.ssr_mask_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.ssr_ray_rtvs[0], &[0.0; 4]);
            ctx.RSSetState(frame.rs_cull_back);
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.IASetInputLayout(frame.comp_layout);
            let stride = 16u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(frame.comp_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            // 1. ReflectionNormalPS (t0..t2 = GB0, GB1, GB4)
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.ssr_normal_rtv.clone())]), None);
            ctx.VSSetShader(&self.refl_vs, None);
            ctx.VSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShader(&self.refl_normal_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.gbuf_srv[0].clone()),
                    Some(frame.gbuf_srv[1].clone()),
                    Some(frame.gbuf_srv[4].clone()),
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
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 2. ReflectionMaskPS (Stencil ALWAYS REPLACE Ref 1 -> ssr_mask + ssr_dsv)
        // SAFETY: ssr_normal_rtv was unbound above; ssr_normal_srv and all G-buffer SRVs are
        // disjoint from ssr_mask_rtv and ssr_dsv.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_ssr_mask, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.ssr_mask_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.PSSetShader(&self.refl_mask_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_camera.clone()),
                    None,
                    Some(self.cb_refl.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.spm_srv.clone()),
                    Some(self.targets.hiz_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                    Some(frame.gbuf_srv[0].clone()),
                    Some(frame.gbuf_srv[1].clone()),
                    Some(frame.gbuf_srv[2].clone()),
                    Some(frame.gbuf_srv[4].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
    }

    fn run_general_raytrace(&self, ctx: &ID3D11DeviceContext, frame: &GeneralSsrFrame<'_>) {
        // 3. ReflectionRaytracingPS (Stencil EQUAL Ref 1 -> ssr_ray[0])
        // SAFETY: ssr_mask_rtv was unbound above; all input SRVs are disjoint from ssr_ray_rtvs[0]
        // and ssr_dsv, and all bound COM resources remain live across the draw.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_ssr_raytrace, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.ssr_ray_rtvs[0].clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.PSSetShader(&self.refl_raytrace_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_camera.clone()),
                    None,
                    Some(self.cb_refl.clone()),
                    Some(self.cb_screen.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(frame.hdr_copy_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                    Some(self.targets.ssr_mask_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
    }

    fn run_general_mip_blur(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        // 4. Mip blur chain (ReflectionVS + BlurXPS/BlurYPS reading v2.xy)
        // SAFETY: ds_disabled belongs to the context device and stays live.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
        }
        for m in 1..self.targets.mips {
            let mw = (self.targets.half_w >> m).max(1) as f32;
            let mh = (self.targets.half_h >> m).max(1) as f32;
            let src_w = (self.targets.half_w >> (m - 1)).max(1) as f32;
            let src_h = (self.targets.half_h >> (m - 1)).max(1) as f32;
            let mip_vp = viewport(mw, mh);

            let cb_x = pack_general_reflection_param(src_w, src_h, m, 2.5, 0.8, false);
            update_dynamic_buffer(ctx, &self.cb_refl, &cb_x)?;
            // SAFETY: ssr_ray_rtvs[0] and prior mip RTVs were unbound; ssr_tmp_rtvs[m] belongs to
            // a distinct texture from ssr_ray_srv.
            unsafe {
                ctx.RSSetViewports(Some(&[mip_vp]));
                ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.ssr_tmp_rtvs[m as usize].clone())]),
                    None,
                );
                ctx.PSSetShader(&self.refl_blur_x_ps, None);
                ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_ray_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.OMSetRenderTargets(None, None);
            }
            unbind_ps_srvs(ctx);

            let cb_y = pack_general_reflection_param(mw, mh, m, 2.5, 0.8, false);
            update_dynamic_buffer(ctx, &self.cb_refl, &cb_y)?;
            // SAFETY: ssr_tmp_rtvs[m] was unbound above; ssr_ray_rtvs[m] belongs to a distinct
            // texture from ssr_tmp_srv.
            unsafe {
                ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.ssr_ray_rtvs[m as usize].clone())]),
                    None,
                );
                ctx.PSSetShader(&self.refl_blur_y_ps, None);
                ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_tmp_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.OMSetRenderTargets(None, None);
            }
            unbind_ps_srvs(ctx);
        }
        Ok(())
    }

    fn run_general_composite(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &GeneralSsrFrame<'_>,
        half_vp: D3D11_VIEWPORT,
        base_cb: &[u8; 80],
    ) -> Result<()> {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let max_mip = self.targets.mips.saturating_sub(1).min(6);
        let cb_dist = pack_general_reflection_param(hw, hh, max_mip, 2.5, 0.8, false);
        update_dynamic_buffer(ctx, &self.cb_refl, &cb_dist)?;

        // 5. ReflectionDistortionPS -> ssr_tmp[0]
        // SAFETY: Prior mip RTVs and PS SRVs were unbound; ssr_tmp_rtvs[0] is disjoint from
        // hiz_srv, ssr_ray_srv, and ssr_normal_srv.
        unsafe {
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.ssr_tmp_rtvs[0].clone())]), None);
            ctx.PSSetShader(&self.refl_distortion_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_camera.clone()),
                    None,
                    Some(self.cb_refl.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(self.targets.ssr_ray_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                    Some(frame.point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 6. ReflectionMergePS -> hdr_rtv (bs_ssr_merge: SRC_COLOR + ONE, RGB mask)
        let full_vp = viewport(frame.full_w, frame.full_h);
        update_dynamic_buffer(ctx, &self.cb_refl, base_cb)?;
        // SAFETY: ssr_tmp_rtvs[0] was unbound above; ssr_tmp_srv is disjoint from hdr_rtv and all
        // bound blend states and shaders stay live.
        unsafe {
            ctx.RSSetViewports(Some(&[full_vp]));
            ctx.OMSetBlendState(frame.bs_ssr_merge, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(Some(&[Some(frame.hdr_rtv.clone())]), None);
            ctx.VSSetShader(&self.refl_merge_vs, None);
            ctx.PSSetShader(&self.refl_merge_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_tmp_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        unbind_ps_srvs(ctx);
        Ok(())
    }
}
