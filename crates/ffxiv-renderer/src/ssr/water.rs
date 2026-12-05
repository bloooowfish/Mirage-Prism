use anyhow::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11RasterizerState, ID3D11SamplerState,
    ID3D11ShaderResourceView,
};

use super::params::{pack_screen_param, pack_water_reflection_param};
use super::{SsrPipeline, viewport};
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::types::SsrQuality;

/// Per-frame GPU bindings and frame dimensions for the Water SSR pass.
pub struct WaterSsrFrame<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub quality: SsrQuality,
    pub full_w: f32,
    pub full_h: f32,
    pub comp_layout: &'a ID3D11InputLayout,
    pub cb_camera: &'a ID3D11Buffer,
    pub view_pos_srv: &'a ID3D11ShaderResourceView,
    pub hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub rs_cull_back: &'a ID3D11RasterizerState,
    pub bs_opaque: &'a ID3D11BlendState,
}

impl SsrPipeline {
    /// Executes Water SSR (`WaterReflectionMask -> WaterRaytracing -> FirstBlurX -> FirstBlurY -> BlurMerge`).
    pub fn render_water_ssr(
        &self,
        frame: &WaterSsrFrame<'_>,
        mut draw_water_geom: impl FnMut(&ID3D11DeviceContext, &ID3D11Buffer) -> Result<()>,
    ) -> Result<()> {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let half_vp = viewport(hw, hh);
        let base_mip = if frame.quality == SsrQuality::High {
            0
        } else {
            1
        };
        let water_cb = pack_water_reflection_param(frame.full_w, frame.full_h, hw, hh, base_mip);
        update_dynamic_buffer(frame.ctx, &self.cb_water_refl, &water_cb)?;
        let screen_cb = pack_screen_param(hw, hh);
        update_dynamic_buffer(frame.ctx, &self.cb_screen, &screen_cb)?;

        self.run_water_mask(frame, half_vp, &mut draw_water_geom)?;
        self.run_water_raytrace(frame, &mut draw_water_geom)?;
        self.run_water_blur_merge(frame);
        Ok(())
    }

    fn run_water_mask(
        &self,
        frame: &WaterSsrFrame<'_>,
        half_vp: D3D11_VIEWPORT,
        draw_water_geom: &mut impl FnMut(&ID3D11DeviceContext, &ID3D11Buffer) -> Result<()>,
    ) -> Result<()> {
        let ctx = frame.ctx;
        let Some(water) = self.water_targets.as_ref() else {
            return Ok(());
        };
        let mask_ps = if frame.quality == SsrQuality::High {
            &self.water_mask_high_ps
        } else {
            &self.water_mask_low_ps
        };

        unbind_ps_srvs(ctx);
        // SAFETY: All bound render targets, depth-stencil view, shaders, CBs, SRV, and sampler
        // belong to the active D3D11 device and stay live across this pass setup.
        unsafe {
            ctx.ClearDepthStencilView(
                &self.targets.ssr_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&water.water_ray_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&water.water_tmp_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&water.water_blur_rtv, &[0.0; 4]);
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);

            // 1. WaterReflectionMask (writes ssr_dsv depth + stencil Ref 1)
            ctx.OMSetDepthStencilState(&self.ds_water_refl_mask, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(water.water_tmp_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.VSSetShader(&self.water_refl_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(frame.cb_camera.clone())]));
            ctx.PSSetShader(mask_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_camera.clone()),
                    None,
                    Some(self.cb_water_refl.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(frame.view_pos_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.point_clamp.clone())]));
        }
        draw_water_geom(ctx, &self.cb_water_inst)?;
        // SAFETY: Unbinding render targets ends the water mask stage before subsequent reads.
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
        Ok(())
    }

    fn run_water_raytrace(
        &self,
        frame: &WaterSsrFrame<'_>,
        draw_water_geom: &mut impl FnMut(&ID3D11DeviceContext, &ID3D11Buffer) -> Result<()>,
    ) -> Result<()> {
        let ctx = frame.ctx;
        let Some(water) = self.water_targets.as_ref() else {
            return Ok(());
        };
        let ray_ps = if frame.quality == SsrQuality::High {
            &self.water_ray_high_ps
        } else {
            &self.water_ray_low_ps
        };

        // 2. WaterRaytracing (Depth EQUAL + Stencil EQUAL Ref 1 -> water_ray_rtv)
        // SAFETY: Output RTV/DSV are disjoint from input Hi-Z and HDR-copy SRVs; all bound COM
        // views and state objects stay alive across the draw calls.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_water_refl_ray, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(water.water_ray_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.VSSetShader(&self.water_refl_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(frame.cb_camera.clone())]));
            ctx.PSSetShader(ray_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_camera.clone()),
                    None,
                    Some(self.cb_water_refl.clone()),
                    Some(self.cb_screen.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(frame.hdr_copy_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
        }
        draw_water_geom(ctx, &self.cb_water_inst)?;
        // SAFETY: Unbinding water_ray_rtv allows the blur passes to sample water_ray_srv safely.
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
        Ok(())
    }

    fn run_water_blur_merge(&self, frame: &WaterSsrFrame<'_>) {
        let ctx = frame.ctx;
        let Some(water) = self.water_targets.as_ref() else {
            return;
        };
        let stride = 16u32;
        let offset = 0u32;

        // 3a. FirstBlurX (water_ray_srv -> water_tmp_rtv)
        // Uses water_fs_vb (v0.xy = NDC, v0.zw = UV) because WaterReflectionFirstBlur{X,Y}VS
        // and WaterReflectionBlurMergeVS read texture UVs directly from v0.zw.
        // SAFETY: Input water_ray_srv is disjoint from water_tmp_rtv; water_fs_vb holds 3 valid
        // 16-byte vertices matching comp_layout.
        unsafe {
            ctx.RSSetState(frame.rs_cull_back);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.IASetInputLayout(frame.comp_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.water_fs_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            ctx.OMSetRenderTargets(Some(&[Some(water.water_tmp_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur1_x_vs, None);
            ctx.VSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShader(&self.water_blur1_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(water.water_ray_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 3b. FirstBlurY (water_tmp_srv -> water_blur_rtv)
        // SAFETY: water_tmp_rtv was unbound above; water_tmp_srv is disjoint from water_blur_rtv.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(water.water_blur_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur1_y_vs, None);
            ctx.PSSetShader(&self.water_blur1_ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(water.water_tmp_srv.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 3c. BlurMerge (water_ray_srv + water_blur_srv -> water_tmp_rtv)
        // SAFETY: Both input SRVs are disjoint from water_tmp_rtv; vertex buffer and shaders
        // remain valid for the 3-vertex fullscreen draw.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(water.water_tmp_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur_merge_vs, None);
            ctx.PSSetShader(&self.water_blur_merge_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(water.water_ray_srv.clone()),
                    Some(water.water_blur_srv.clone()),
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
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
    }
}
