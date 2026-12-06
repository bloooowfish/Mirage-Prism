use anyhow::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, ID3D11RenderTargetView, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::Renderer;
use crate::renderer::camera::Camera;
use crate::renderer::culling::HiZDispatchFrame;
use crate::renderer::d3d_helpers::unbind_ps_srvs;
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::profiler::ProfilePass;
use crate::renderer::types::{GtaoQuality, RenderOptions, SsrQuality};
use crate::renderer::vfx::VfxDecalFrame;

impl Renderer {
    pub(crate) fn ensure_depth_copy_synced(&mut self) {
        if !self.scratch.depth_copy_dirty {
            return;
        }
        if std::mem::take(&mut self.scratch.depth_prev_swap_pending) {
            // Last frame's depth becomes the TAA history; the old history texture is overwritten
            // below. Both share one descriptor, and views are rebound from these fields per pass.
            let targets = &mut self.gpu.targets;
            std::mem::swap(&mut targets.depth_prev_tex, &mut targets.depth_copy_tex);
            std::mem::swap(&mut targets.depth_prev_srv, &mut targets.depth_copy_srv);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        // SAFETY: The frame depth output is detached before copying to its distinct sampling texture
        // with the same size and typeless format.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.ctx.CopyResource(
                &self.gpu.targets.depth_copy_tex,
                &self.gpu.targets.depth_tex,
            );
        }
        self.scratch.depth_copy_dirty = false;
    }

    pub(crate) fn ensure_hdr_copy_synced(&mut self) {
        if !self.scratch.hdr_copy_dirty {
            return;
        }
        unbind_ps_srvs(&self.gpu.ctx);
        // SAFETY: Detaching HDR output and PS input views precedes copying to the distinct matched HDR copy texture.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu
                .ctx
                .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
        }
        self.scratch.hdr_copy_dirty = false;
    }

    fn clear_gbuffer_and_depth(
        &mut self,
        frame: &FrameInputs<'_>,
    ) -> [Option<ID3D11RenderTargetView>; 5] {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            options,
            ..
        } = *frame;

        self.profile_begin(ProfilePass::OpaqueCullClear);
        self.collect_visible_opaque_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.scene.show_furniture,
        );

        let rtvs: [Option<ID3D11RenderTargetView>; 5] = [
            Some(self.gpu.targets.gbuf_rtv[0].clone()),
            Some(self.gpu.targets.gbuf_rtv[1].clone()),
            Some(self.gpu.targets.gbuf_rtv[2].clone()),
            Some(self.gpu.targets.gbuf_rtv[3].clone()),
            Some(self.gpu.targets.gbuf_rtv[4].clone()),
        ];
        // SAFETY: Each G-buffer RTV has a four-float clear value. The depth/stencil clear uses the
        // frame DSV created with both aspects.
        unsafe {
            for (idx, r) in self.gpu.targets.gbuf_rtv.iter().enumerate() {
                // Clear GBuffer3 (velocity) to FP16 max sentinel [65504.0, 0, 0, 0] for ScreenSpaceVelocity.shcd.
                let clear = if idx == 3 {
                    [65504.0, 0.0, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
                self.gpu.ctx.ClearRenderTargetView(r, &clear);
            }
            self.gpu.ctx.ClearDepthStencilView(
                &self.gpu.targets.depth_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0, // Reverse-Z far plane
                0,
            );
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();
        self.profile_end(ProfilePass::OpaqueCullClear);
        rtvs
    }

    fn run_gbuffer_prepass_and_opaque(
        &mut self,
        frame: &FrameInputs<'_>,
        rtvs: &[Option<ID3D11RenderTargetView>; 5],
    ) -> Result<()> {
        let mut frame_draws = 0usize;
        if frame.options.scene.debug_mode != 7 {
            self.profile_begin(ProfilePass::DepthPrepass);
            // 1a. Non-discard Depth Pre-Pass (depth/stencil write only -> eliminates G-Buffer 5xMRT overdraw)
            // SAFETY: The depth-only prepass binds the frame DSV with zero color outputs and a null
            // pixel shader.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(None, Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
                self.gpu.ctx.PSSetShader(None, None);
            }
            frame_draws += self.draw_depth_prepass_batches(frame)?;
            self.profile_end(ProfilePass::DepthPrepass);

            self.profile_begin(ProfilePass::GBuffer);
            // 1b. G-Buffer shading: pre-passed batches use EQUAL (zero overdraw), discard batches use GREATER_EQUAL
            // SAFETY: All five retained G-buffer outputs match the prepass depth surface dimensions and
            // sample count.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(rtvs), Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer_equal, 0);
            }
            frame_draws += self.draw_gbuffer_span_list(true, frame)?;
            // SAFETY: The discard pass reuses the bound frame DSV; its stencil reference 0x10 fits the
            // eight-bit stencil field.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
            }
            frame_draws += self.draw_gbuffer_span_list(false, frame)?;
        } else {
            self.profile_begin(ProfilePass::GBuffer);
            // SAFETY: The wireframe path binds the same five G-buffer views and frame DSV without the
            // depth prepass.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(rtvs), Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
            }
            frame_draws += self.draw_gbuffer_span_list(true, frame)?;
            frame_draws += self.draw_gbuffer_span_list(false, frame)?;
        }
        if self.scene_gpu.characters.is_some() {
            frame_draws += self.render_character_gbuffer_passes(frame, rtvs)?;
        }
        self.scratch.last_draw_calls = frame_draws;
        self.scratch.depth_copy_dirty = true;
        self.ensure_depth_copy_synced();
        self.profile_end(ProfilePass::GBuffer);
        Ok(())
    }

    fn run_gbuffer_decals(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            vp_mat,
            options,
            ..
        } = *frame;

        self.profile_begin(ProfilePass::Decals);
        // Pass 2 DecalRenderer (`0x140296050`): bgdecal.shpk PS[1] outputs o0, o1, o2, o4 (leaving o3 velocity intact)
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.scene.show_furniture,
            "decal",
        ) {
            let decal_rtvs = [
                Some(self.gpu.targets.gbuf_rtv[0].clone()),
                Some(self.gpu.targets.gbuf_rtv[1].clone()),
                Some(self.gpu.targets.gbuf_rtv[2].clone()),
                None,
                Some(self.gpu.targets.gbuf_rtv[4].clone()),
            ];
            // SAFETY: The decal MRT array deliberately leaves the velocity slot empty; the other views
            // match the retained depth surface.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(&decal_rtvs), Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetBlendState(&self.states.bs_alpha, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_depth_read_only, 0);
                self.gpu
                    .ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.scratch.last_draw_calls +=
                self.draw_decal_batches(frustum, camera.pos, use_hiz, view, proj, options)?;
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: The decal render targets are detached before opaque blending is restored on this
            // context.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
        }
        if options.scene.enable_vfx
            && !options.scene.legacy_vfx_hlsl
            && self.vfx.has_gbuffer_decals()
        {
            let gbuf_decal_rtvs = [
                Some(self.gpu.targets.gbuf_rtv[0].clone()),
                Some(self.gpu.targets.gbuf_rtv[1].clone()),
                Some(self.gpu.targets.gbuf_rtv[2].clone()),
            ];
            // SAFETY: The VFX decal draw binds the three frame G-buffer outputs without a DSV so the
            // shader can sample the separate depth copy.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(&gbuf_decal_rtvs), None);
            }
            self.scratch.last_draw_calls += self.vfx.render_gbuffer_decals(&VfxDecalFrame {
                device: &self.gpu.device,
                ctx: &self.gpu.ctx,
                vp_mat,
                proj,
                cam_near: camera.near,
                cam_far: camera.far,
                width: self.gpu.targets.width as f32,
                height: self.gpu.targets.height as f32,
                depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
                reflection_cube_srv: &self.scene_gpu.reflection_cube_srv,
                adapted_lum_srv: self
                    .post
                    .current_adapted_lum_srv(options.postfx.enable_auto_exposure),
                ds_disabled: &self.states.ds_disabled,
                rs_cull_front: &self.states.raster.cull_front,
                point_clamp: &self.states.point_clamp,
                linear_clamp: &self.states.linear_clamp,
            })?;
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: Detaching the VFX decal MRTs releases their output bindings before any subsequent
            // G-buffer reads.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
        }
        self.profile_end(ProfilePass::Decals);
        Ok(())
    }

    fn run_hiz_build(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        self.profile_begin(ProfilePass::HiZBuild);
        if frame.options.scene.debug_mode != 7 {
            self.scene_gpu.hiz.dispatch_and_copy(&HiZDispatchFrame {
                ctx: &self.gpu.ctx,
                depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                src_w: self.gpu.targets.width,
                src_h: self.gpu.targets.height,
                vp: frame.vp_mat,
                cam_pos: frame.camera.pos,
                cam_fwd: frame.camera.forward(),
                show_furniture: frame.options.scene.show_furniture,
            })?;
        } else {
            self.scene_gpu.hiz.invalidate();
        }
        self.profile_end(ProfilePass::HiZBuild);
        Ok(())
    }

    pub(crate) fn render_gbuffer_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let rtvs = self.clear_gbuffer_and_depth(frame);
        self.run_gbuffer_prepass_and_opaque(frame, &rtvs)?;
        self.run_gbuffer_decals(frame)?;
        self.run_hiz_build(frame)?;
        Ok(())
    }

    pub(crate) fn render_viewpos_and_gtao(
        &mut self,
        camera: &Camera,
        options: RenderOptions,
        has_water: bool,
    ) -> Result<ID3D11ShaderResourceView> {
        self.profile_begin(ProfilePass::Gtao);
        let gtao_active =
            options.postfx.enable_gtao && options.postfx.gtao_quality != GtaoQuality::Off;
        let active_occlusion_srv = if gtao_active {
            let params = crate::gtao::GtaoDispatchParams {
                camera,
                cb_camera: &self.scratch.cb_camera,
                depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                has_water,
                normal_srv: &self.gpu.targets.gbuf_srv[0],
                gbuf3_vel_srv: &self.gpu.targets.gbuf_srv[3],
                point_clamp: &self.states.point_clamp,
                linear_mip0_clamp: &self.states.projected_light_sampler,
                bs_opaque: &self.states.bs_opaque,
                ds_disabled: &self.states.ds_disabled,
                rs_cull_none: &self.states.raster.cull_none,
                frame_index: self.history.frame_index,
                enable_taa: options.postfx.enable_taa,
                quality: options.postfx.gtao_quality,
            };
            self.gtao.dispatch(&self.gpu.ctx, &params)?;
            self.gtao.ao_srv().clone()
        } else {
            self.gtao.reset_history();
            if options.postfx.enable_taa {
                self.gtao.dispatch_velocity(
                    &self.gpu.ctx,
                    &self.scratch.cb_camera,
                    &self.gpu.targets.depth_copy_srv,
                    &self.gpu.targets.gbuf_srv[3],
                )?;
            }
            self.states.dummy_occlusion_srv.clone()
        };
        self.profile_end(ProfilePass::Gtao);
        self.profile_begin(ProfilePass::ViewPos);

        // SAFETY: The view-position pass writes its own RTV while sampling the separate depth copy. Its
        // quad uses one 12-byte vertex stream and six u16 indices.
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.gpu.targets.view_pos_rtv.clone())]), None);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_disabled, 0);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(&self.native.viewpos.layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.meshes.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.gpu
                .ctx
                .IASetIndexBuffer(&self.native.meshes.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.native.viewpos.vs, None);
            self.gpu.ctx.PSSetShader(&self.native.viewpos.ps, None);
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                ]),
            );
            self.gpu
                .ctx
                .PSSetShaderResources(0, Some(&[Some(self.gpu.targets.depth_copy_srv.clone())]));
            self.gpu
                .ctx
                .PSSetSamplers(0, Some(&[Some(self.states.point_clamp.clone())]));
            self.gpu.ctx.DrawIndexed(6, 0, 0);
        }
        self.profile_end(ProfilePass::ViewPos);
        Ok(active_occlusion_srv)
    }

    pub(crate) fn render_bank1_pass(
        &mut self,
        frame: &FrameInputs<'_>,
        has_water: bool,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            view,
            eval_env,
            level_scale,
            vp,
            options,
            ..
        } = *frame;

        if !(options.scene.debug_mode == 1 || options.scene.debug_mode == 7) || !has_water {
            return Ok(());
        }

        let neutral = [127.0 / 255.0, 127.0 / 255.0, 127.0 / 255.0, 1.0 / 255.0];
        let ssr_active =
            options.postfx.ssr_quality != SsrQuality::Off && options.scene.debug_mode == 1;
        self.update_water_frame_cbs(frame, ssr_active)?;
        let env_loc_idx = self.scene_gpu.env.select_env_location_slice(camera.pos) as u32;
        self.update_ambient_single_cb(
            view,
            eval_env,
            level_scale,
            self.scene_gpu.reflection_mapping.physical(env_loc_idx),
        )?;

        let bank1 = self.gpu.ensure_bank1()?.clone();
        let rtvs = [
            Some(bank1.gbuf_rtv[0].clone()),
            Some(bank1.gbuf_rtv[1].clone()),
            Some(bank1.gbuf_rtv[2].clone()),
            Some(bank1.gbuf_rtv[3].clone()),
        ];
        // SAFETY: Bank 1 depth and the frame depth have matching copy descriptors. The four water
        // G-buffer RTVs and Bank 1 DSV have the same sample count and extent.
        unsafe {
            for rtv in &bank1.gbuf_rtv {
                self.gpu.ctx.ClearRenderTargetView(rtv, &neutral);
            }
            self.gpu
                .ctx
                .CopyResource(&bank1.depth_tex, &self.gpu.targets.depth_tex);
            self.gpu
                .ctx
                .ClearDepthStencilView(&bank1.depth_dsv, D3D11_CLEAR_STENCIL.0, 0.0, 0);
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&rtvs), Some(&bank1.depth_dsv));
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
            self.gpu.ctx.RSSetViewports(Some(&[*vp]));
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();
        self.scratch.last_draw_calls += self.draw_water_subpass_batches(false, frame)?;
        // The water subpass was the last Bank 1 depth writer. Lighting below samples Bank 1 depth
        // through `depth_srv` while binding the read-only-depth DSV, so no sampling copy is made.
        // SAFETY: Detaching the writable Bank 1 DSV only clears output-merger bindings.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.gpu.ctx);

        self.render_bank1_dir_lighting(frame, &bank1)?;
        self.render_bank1_local_lights(frame, &bank1)?;

        // SAFETY: The water lighting subpass writes the Bank 1 diffuse surface and reads depth through
        // the Bank 1 DSV with depth writes disabled.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(
                Some(&[Some(bank1.light_diff_rtv.clone())]),
                Some(&bank1.depth_ro_dsv),
            );
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_depth_read_only, 0);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();
        self.scratch.last_draw_calls += self.draw_water_subpass_batches(true, frame)?;
        // SAFETY: The additive Bank 1 output is detached before restoring the opaque blend state for
        // the next pass.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        self.gpu.bank1_active = true;
        Ok(())
    }
}
