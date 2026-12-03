use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::cinematic::GodraysPassFrame;
use super::color_lut::pack_view_depth_factor;
use super::targets::{BlurStepParam, viewport};
use super::{PostEffectPipeline, PreTonemapFrame};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::types::GlareQuality;

impl PostEffectPipeline {
    pub(super) fn run_bloom_and_godrays(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PreTonemapFrame<'_>,
    ) -> Result<()> {
        let composite_bloom = frame.glare_quality != GlareQuality::Off;
        if !composite_bloom && !frame.enable_godrays {
            self.history.glare_history_valid = false;
            return Ok(());
        }
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        self.run_view_depth(
            ctx,
            frame.depth_copy_srv,
            frame.point_clamp,
            frame.cam_near,
            frame.cam_far,
        )?;
        let glare_merge_x = crate::assets::env::glare_merge_weight_x(frame.env.glare_inputs)
            * frame.glare_quality.merge_scale();
        self.run_bloom(
            ctx,
            frame.hdr_rtv,
            frame.linear_clamp,
            frame.point_clamp,
            composite_bloom,
            glare_merge_x,
        )?;
        if frame.enable_godrays {
            self.ensure_cinematic()?;
            self.cinematic.as_mut().unwrap().run_godrays(
                ctx,
                GodraysPassFrame {
                    post_vs: &self.shaders.post_vs,
                    cb_common_tex: &self.buffers.cb_common_tex,
                    hdr_rtv: frame.hdr_rtv,
                    bright_q_srv: &self.targets.bloom_a_srv[0],
                    view_depth_srv: &self.targets.view_depth_srv,
                    linear_clamp: frame.linear_clamp,
                    point_clamp: frame.point_clamp,
                    bs_opaque: &self.states.bs_opaque,
                    env: frame.env,
                    view: frame.view,
                    proj: frame.proj,
                },
            )?;
            self.reset_fullscreen_state(ctx, frame.rs_cull_none, w, h);
        }
        Ok(())
    }
    pub(super) fn run_view_depth(
        &self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
        cam_near: f32,
        cam_far: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let (hw, hh) = (
            self.targets.half_dims.0 as f32,
            self.targets.half_dims.1 as f32,
        );
        let factor = pack_view_depth_factor(cam_near, cam_far);
        update_dynamic_buffer(ctx, &self.buffers.cb_view_depth, cast_slice(&factor))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(hw, hh)]));
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.view_depth_rtv.clone())]), None);
            ctx.PSSetShader(&self.shaders.view_depth_ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_view_depth.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(self.color.dummy_depth_normal_z_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    pub(super) fn run_bloom(
        &mut self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        composite_bloom: bool,
        merge_weight_x: f32,
    ) -> Result<()> {
        self.run_brightpass(ctx, linear_clamp, point_clamp)?;
        if !composite_bloom {
            return Ok(());
        }
        self.run_bloom_blur_chain(ctx, linear_clamp)?;
        self.run_bloom_composite(ctx, hdr_rtv, linear_clamp, merge_weight_x)
    }

    fn run_brightpass(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let (bw0, bh0) = (
            self.targets.bloom_dims[0].0 as f32,
            self.targets.bloom_dims[0].1 as f32,
        );
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_brightpass,
            cast_slice(&[0.009803922f32, 0.0, 0.0, 0.0]),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            // 3c. BrightPassFilterUpdate (half -> quarter bloom_a[0], threshold = 2.5/255 = 0.009803922)
            ctx.RSSetViewports(Some(&[viewport(bw0, bh0)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[0].clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_brightpass, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_brightpass.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.glare_src_srv[self.history.glare_curr].clone()),
                    Some(self.targets.view_depth_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_bloom_blur_chain(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let bloom_dims = self.targets.bloom_dims;
        let (bw0, bh0) = (bloom_dims[0].0 as f32, bloom_dims[0].1 as f32);
        let (bw1, bh1) = (bloom_dims[1].0 as f32, bloom_dims[1].1 as f32);

        // Retail ffxiv_dx11.exe PostEffectManager::RenderGlare (PEM+0x228, active=0x5a):
        // bloom_a[0] is preserved untouched for godrays.
        // 3d. GaussBlur5x5_Linear quarter-res: bloom_a[0] -> bloom_b[0]
        let step_q = BlurStepParam {
            step: [1.0 / bw0, 1.0 / bh0],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(ctx, &self.buffers.cb_blur_step, bytemuck::bytes_of(&step_q))?;
        // SAFETY: The fullscreen passes borrow live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_b_rtv[0].clone())]), None);
            ctx.VSSetShader(&self.shaders.gauss5x5_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.shaders.ps_gauss5x5, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3e. DownScale2x2_Linear quarter -> eighth: bloom_b[0] -> bloom_a[1]
            ctx.RSSetViewports(Some(&[viewport(bw1, bh1)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[1].clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_downscale2x2, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[0].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 3f. GaussBlur5x5_Linear eighth-res: bloom_a[1] -> bloom_b[1]
        let step_e = BlurStepParam {
            step: [1.0 / bw1, 1.0 / bh1],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(ctx, &self.buffers.cb_blur_step, bytemuck::bytes_of(&step_e))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_b_rtv[1].clone())]), None);
            ctx.VSSetShader(&self.shaders.gauss5x5_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.shaders.ps_gauss5x5, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 3g. BloomBlur_Linear H eighth-res (2.99692x gain): bloom_b[1] -> bloom_a[1]
        let step_eh = BlurStepParam {
            step: [1.0 / bw1, 0.0],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_blur_step,
            bytemuck::bytes_of(&step_eh),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[1].clone())]), None);
            ctx.VSSetShader(&self.shaders.bloom_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.shaders.ps_bloom_blur, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 3h. BloomBlur_Linear V eighth-res (2.99692x gain -> 8.9815x cumulative): bloom_a[1] -> bloom_b[1]
        let step_ev = BlurStepParam {
            step: [0.0, 1.0 / bh1],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_blur_step,
            bytemuck::bytes_of(&step_ev),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_b_rtv[1].clone())]), None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_bloom_composite(
        &self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        linear_clamp: &ID3D11SamplerState,
        merge_weight_x: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let (hw, hh) = (
            self.targets.half_dims.0 as f32,
            self.targets.half_dims.1 as f32,
        );
        let (bw0, bh0) = (
            self.targets.bloom_dims[0].0 as f32,
            self.targets.bloom_dims[0].1 as f32,
        );

        // 3i. GlareMerge.shcd eighth -> quarter (cMergeWeight=[merge_weight_x, 0.0, 10.0, 0.0]): bloom_b[1] -> bloom_b[0]
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_glare_merge,
            cast_slice(&[merge_weight_x, 0.0, 10.0, 0.0]),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(bw0, bh0)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_b_rtv[0].clone())]), None);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_glare_merge, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare_merge.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.bloom_b_srv[1].clone()),
                    Some(self.targets.bloom_b_srv[1].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 3j. MergeTextures1.shcd quarter -> half (cMergeWeight=[1.0, 0.0, 0.0, 0.0]): bloom_b[0] -> glare_up
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_glare_merge,
            cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(hw, hh)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.glare_up_rtv.clone())]), None);
            ctx.PSSetShader(&self.shaders.ps_merge_tex1, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare_merge.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        // 3k. GlareComposite.shcd half -> full onto hdr_rtv (ONE, INV_SRC_ALPHA, cSoftFocusParam.w = 0.0)
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_glare,
            cast_slice(&[0.0f32, 0.0, 0.0, 0.0]),
        )?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_glare_comp, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.PSSetShader(&self.shaders.ps_glare_comp, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.glare_up_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    pub(super) fn run_bloom_blur_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        mip: usize,
        src_srv: &ID3D11ShaderResourceView,
        dim_w: u32,
        dim_h: u32,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let (mw, mh) = (dim_w as f32, dim_h as f32);
        let step_h = BlurStepParam {
            step: [1.0 / mw, 0.0],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(ctx, &self.buffers.cb_blur_step, bytemuck::bytes_of(&step_h))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(mw, mh)]));
            ctx.VSSetShader(&self.shaders.bloom_vs, None);
            ctx.PSSetShader(&self.shaders.ps_bloom_blur, None);
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_b_rtv[mip].clone())]), None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        let step_v = BlurStepParam {
            step: [0.0, 1.0 / mh],
            pad: [0.0; 2],
        };
        update_dynamic_buffer(ctx, &self.buffers.cb_blur_step, bytemuck::bytes_of(&step_v))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[mip].clone())]), None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[mip].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }
}
