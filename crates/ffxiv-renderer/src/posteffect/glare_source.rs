use anyhow::Result;
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11RasterizerState, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::PostEffectPipeline;
use super::color_lut::pack_glare_source_param;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

pub(crate) struct GlareSourceFrame<'a> {
    pub hdr_srv: &'a ID3D11ShaderResourceView,
    pub view_pos_srv: &'a ID3D11ShaderResourceView,
    pub depth_prev_srv: &'a ID3D11ShaderResourceView,
    pub velocity_srv: &'a ID3D11ShaderResourceView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub prev_proj_inv: Mat4,
    pub enable_taa: bool,
}

impl PostEffectPipeline {
    /// Capture temporal glare in Pass 7 before later transparent draws reuse HDR alpha.
    pub(crate) fn capture_glare_source(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: GlareSourceFrame<'_>,
    ) -> Result<()> {
        let GlareSourceFrame {
            hdr_srv,
            view_pos_srv,
            depth_prev_srv,
            velocity_srv,
            linear_clamp,
            point_clamp,
            rs_cull_none,
            prev_proj_inv,
            enable_taa,
        } = frame;
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let (hw, hh) = self.targets.half_dims;
        self.reset_fullscreen_state(ctx, rs_cull_none, hw as f32, hh as f32);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let prev_idx = self.history.glare_curr;
        let next_idx = 1 - self.history.glare_curr;
        let prev_weight =
            if self.history.glare_history_valid && self.history.depth_prev_valid && enable_taa {
                0.80
            } else {
                0.0
            };
        let glare_step = [0.5 / w.max(1.0), 0.5 / h.max(1.0), 0.0, 0.0];
        let glare_src_cb = pack_glare_source_param(prev_proj_inv, prev_weight, 0.10, w, h);
        update_dynamic_buffer(ctx, &self.buffers.cb_glare_step, cast_slice(&glare_step))?;
        update_dynamic_buffer(ctx, &self.buffers.cb_glare_source, &glare_src_cb)?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            // 3b. Native temporal GlareSource.shcd -> half-res linear RGB + HDR.a
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.glare_src_rtv[next_idx].clone())]),
                None,
            );
            ctx.VSSetShader(&self.shaders.glare_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare_step.clone())]));
            ctx.PSSetShader(&self.shaders.ps_glare_source, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare_source.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(hdr_srv.clone()),
                    Some(view_pos_srv.clone()),
                    Some(depth_prev_srv.clone()),
                    Some(velocity_srv.clone()),
                    Some(self.targets.glare_src_srv[prev_idx].clone()),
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
            ctx.OMSetRenderTargets(None, None);
        }
        self.history.glare_curr = next_idx;
        self.history.glare_history_valid = true;
        self.reset_fullscreen_state(ctx, rs_cull_none, w, h);
        Ok(())
    }
}
