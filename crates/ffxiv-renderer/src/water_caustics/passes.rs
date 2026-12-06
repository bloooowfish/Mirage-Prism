use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_VIEWPORT, ID3D11Buffer, ID3D11DeviceContext,
};

use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};

use super::targets::CausticsTargets;
use super::{CausticsFrame, WaterCausticsPipeline};

const COMP_STRIDE: u32 = 16;
const COMP_OFF: u32 = 0;

impl WaterCausticsPipeline {
    pub fn render<F>(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: CausticsFrame<'_>,
        draw_prism_geometry: F,
    ) -> Result<usize>
    where
        F: FnMut(&ID3D11DeviceContext, &ID3D11Buffer, Option<&ID3D11Buffer>) -> Result<usize>,
    {
        let Some(t) = self.targets.as_ref() else {
            return Ok(0);
        };
        let hw = t.half_w as f32;
        let hh = t.half_h as f32;
        let inv_hw = 1.0 / hw;
        let inv_hh = 1.0 / hh;
        let refl_param = [inv_hw, inv_hh, 0.5 * inv_hw, 0.5 * inv_hh];
        update_dynamic_buffer(ctx, &self.cb_refl_param, cast_slice(&refl_param))?;

        let half_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: hw,
            Height: hh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let full_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: frame.full_w,
            Height: frame.full_h,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        let mut total_draws = 0usize;
        total_draws += self.downsample_half_depth(ctx, t, &frame, &half_vp);
        total_draws += self.draw_caustic_volume(ctx, t, &frame, draw_prism_geometry)?;
        total_draws += self.project_caustics(ctx, t, &frame);
        total_draws += self.run_blur_passes(ctx, t, &frame);
        total_draws += self.run_composite_pass(ctx, t, &frame, &full_vp);
        Ok(total_draws)
    }

    fn downsample_half_depth(
        &self,
        ctx: &ID3D11DeviceContext,
        t: &CausticsTargets,
        frame: &CausticsFrame<'_>,
        half_vp: &D3D11_VIEWPORT,
    ) -> usize {
        // Pass 0: Downsample full-res reverse-Z depth to half-res DSV
        unbind_ps_srvs(ctx);
        // SAFETY: Clears half-res targets and binds valid full-screen composite VB/layout, shaders, CB, and depth SRV for the draw.
        unsafe {
            ctx.ClearDepthStencilView(
                &t.depth_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&t.result_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&t.pos_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&t.work_rtv, &[0.0; 4]);

            ctx.RSSetViewports(Some(&[*half_vp]));
            ctx.RSSetState(frame.rs_cull_back);
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_depth_write_always, 0);
            ctx.OMSetRenderTargets(None, Some(&t.depth_dsv));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(frame.comp_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(frame.comp_vb.clone())),
                Some(&COMP_STRIDE),
                Some(&COMP_OFF),
            );
            ctx.VSSetShader(&self.vs_render, None);
            ctx.GSSetShader(None, None);
            ctx.PSSetShader(&self.ps_depth_down, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(frame.cb_water.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(frame.depth_copy_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.point_clamp.clone())]));
            ctx.Draw(3, 0);
        }
        1
    }

    fn draw_caustic_volume<F>(
        &self,
        ctx: &ID3D11DeviceContext,
        t: &CausticsTargets,
        frame: &CausticsFrame<'_>,
        mut draw_prism_geometry: F,
    ) -> Result<usize>
    where
        F: FnMut(&ID3D11DeviceContext, &ID3D11Buffer, Option<&ID3D11Buffer>) -> Result<usize>,
    {
        let mut draws = 0usize;

        // Pass 1a: Extruded water prism stencil marking (Carmack's reverse depth-fail)
        unbind_ps_srvs(ctx);
        // SAFETY: Binds half-res depth-stencil view and prism stencil shaders/CBs; `cb_camera` and `self.cb_inst` stay live across the draw callback.
        unsafe {
            ctx.RSSetState(frame.rs_cull_none);
            ctx.OMSetDepthStencilState(&self.ds_stencil_prism, 0);
            ctx.OMSetRenderTargets(None, Some(&t.depth_dsv));
            ctx.VSSetShader(&self.vs_prism, None);
            ctx.GSSetShader(&self.gs_stencil, None);
            ctx.PSSetShader(&self.ps_stencil, None);
            ctx.GSSetConstantBuffers(
                0,
                Some(&[Some(frame.cb_camera.clone()), Some(self.cb_inst.clone())]),
            );
        }
        draws += draw_prism_geometry(ctx, &self.cb_inst, None)?;

        // Pass 1b: Extruded water prism height & refractive tint into half-res MRT
        // SAFETY: Binds half-res MRT RTVs and DSV (PS SRVs remain unbound) with valid prism shaders and constant buffers for the draw callback.
        unsafe {
            let rtvs = [Some(t.result_rtv.clone()), Some(t.pos_rtv.clone())];
            ctx.RSSetState(&self.rs_cw_cull_front);
            ctx.OMSetDepthStencilState(&self.ds_stencil_test, 0);
            ctx.OMSetRenderTargets(Some(&rtvs), Some(&t.depth_dsv));
            ctx.VSSetShader(&self.vs_prism, None);
            ctx.GSSetShader(&self.gs_height, None);
            ctx.PSSetShader(&self.ps_height, None);
            ctx.GSSetConstantBuffers(
                0,
                Some(&[Some(frame.cb_camera.clone()), Some(self.cb_inst.clone())]),
            );
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(frame.cb_water.clone()), Some(self.cb_mat.clone())]),
            );
        }
        let pass1b_res = draw_prism_geometry(ctx, &self.cb_inst, Some(&self.cb_mat));
        // SAFETY: Clears the geometry shader stage unconditionally after Pass 1b before propagating any draw error.
        unsafe {
            ctx.GSSetShader(None, None);
        }
        draws += pass1b_res?;
        Ok(draws)
    }

    fn project_caustics(
        &self,
        ctx: &ID3D11DeviceContext,
        t: &CausticsTargets,
        frame: &CausticsFrame<'_>,
    ) -> usize {
        // Pass 2: Project 3D caustics texture within stenciled prism pixels
        // SAFETY: `result_srv` and `pos_srv` are detached from OM (`work_rtv` is bound instead) and `depth_dsv` is read-only under `ds_stencil_test`.
        unsafe {
            ctx.RSSetState(frame.rs_cull_back);
            ctx.OMSetDepthStencilState(&self.ds_stencil_test, 0);
            ctx.OMSetRenderTargets(Some(&[Some(t.work_rtv.clone())]), Some(&t.depth_dsv));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(frame.comp_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(frame.comp_vb.clone())),
                Some(&COMP_STRIDE),
                Some(&COMP_OFF),
            );
            ctx.VSSetShader(&self.vs_render, None);
            ctx.PSSetShader(&self.ps_render, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(frame.cb_camera.clone()), Some(frame.cb_water.clone())]),
            );
            let srvs = [
                Some(frame.caustics_3d_srv.clone()),
                Some(frame.view_pos_srv.clone()),
                Some(frame.gbuf0_srv.clone()),
                Some(t.result_srv.clone()),
                Some(t.pos_srv.clone()),
            ];
            let samps = [
                Some(frame.linear_wrap.clone()),
                Some(frame.point_clamp.clone()),
                Some(frame.point_clamp.clone()),
                Some(frame.point_clamp.clone()),
                Some(frame.point_clamp.clone()),
            ];
            ctx.PSSetShaderResources(0, Some(&srvs));
            ctx.PSSetSamplers(0, Some(&samps));
            ctx.Draw(3, 0);
        }
        1
    }

    fn run_blur_passes(
        &self,
        ctx: &ID3D11DeviceContext,
        t: &CausticsTargets,
        frame: &CausticsFrame<'_>,
    ) -> usize {
        // Pass 3: 5-tap half-res caustics blur
        unbind_ps_srvs(ctx);
        // SAFETY: `work_srv` is detached from OM (`blur_rtv` is bound instead) and `ds_disabled` disables depth/stencil access.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(t.blur_rtv.clone())]), None);
            ctx.VSSetShader(&self.vs_render, None);
            ctx.PSSetShader(&self.ps_blur, None);
            ctx.PSSetConstantBuffers(
                1,
                Some(&[
                    Some(frame.cb_water.clone()),
                    Some(self.cb_refl_param.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(t.work_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);
        }
        1
    }

    fn run_composite_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        t: &CausticsTargets,
        frame: &CausticsFrame<'_>,
        full_vp: &D3D11_VIEWPORT,
    ) -> usize {
        // Pass 4: Upsample & RGB-additive blend onto full-res hdr_rtv (preserving hdr_rtv.a bloom mask)
        unbind_ps_srvs(ctx);
        // SAFETY: `blur_srv` is distinct from `hdr_rtv`; all bound shaders, CBs, samplers, and states stay live for the draw and final unbind.
        unsafe {
            ctx.RSSetViewports(Some(&[*full_vp]));
            ctx.OMSetBlendState(&self.bs_add_rgb, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(frame.hdr_rtv.clone())]), None);
            ctx.VSSetShader(&self.vs_add, None);
            ctx.PSSetShader(&self.ps_add, None);
            ctx.VSSetConstantBuffers(1, Some(&[Some(self.cb_refl_param.clone())]));
            ctx.PSSetConstantBuffers(1, Some(&[Some(frame.cb_water.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(t.blur_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
            ctx.Draw(3, 0);

            unbind_ps_srvs(ctx);
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        1
    }
}
