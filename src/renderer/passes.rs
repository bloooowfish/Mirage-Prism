use crate::renderer::frame_state::FrameInputs;
mod vfx_dispatch;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::{Result, anyhow};
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_VIEWPORT, ID3D11DepthStencilView, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::Renderer;
use super::batches::{draw_water_caustics_geometry, draw_water_ssr_geometry};
use super::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use super::params::{
    pack_ambient_param_array_multi, pack_ambient_param_single, pack_water_parameter_dynamic,
};
use super::posteffect::DOF_COC_LUT_RANGE;
use super::profiler::ProfilePass;
use super::types::{BatchPass, GtaoQuality, PresentParam, RenderOptions, SsrQuality};
use crate::assets::avfx::ApricotRenderBucket;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::{Camera, pack_common_parameter_scaled};

impl Renderer {
    fn bind_dummy_vbs(&self) {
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

    fn update_ambient_single_cb(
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

    fn render_outdoor_sky_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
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

    fn render_precipitation_pass(&mut self, frame: &FrameInputs<'_>) -> Result<usize> {
        let is_indoor = frame.options.is_indoor || self.scene_gpu.env.is_indoor_housing;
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

    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn render_gbuffer_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            prev_view,
            proj,
            vp_mat,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_sec,
            options,
            ..
        } = *frame;

        self.profile_begin(ProfilePass::OpaqueCullClear);
        self.collect_visible_opaque_batches(frustum, camera.pos, use_hiz, options.show_furniture);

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

        let mut frame_draws = 0usize;
        if options.debug_mode != 7 {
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
            frame_draws += self.draw_depth_prepass_batches(
                view,
                prev_view,
                camera.pos,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
            )?;
            self.profile_end(ProfilePass::DepthPrepass);

            self.profile_begin(ProfilePass::GBuffer);
            // 1b. G-Buffer shading: pre-passed batches use EQUAL (zero overdraw), discard batches use GREATER_EQUAL
            // SAFETY: All five retained G-buffer outputs match the prepass depth surface dimensions and
            // sample count.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(&rtvs), Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer_equal, 0);
            }
            frame_draws += self.draw_gbuffer_span_list(
                true,
                view,
                prev_view,
                camera.pos,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
            )?;
            // SAFETY: The discard pass reuses the bound frame DSV; its stencil reference 0x10 fits the
            // eight-bit stencil field.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
            }
            frame_draws += self.draw_gbuffer_span_list(
                false,
                view,
                prev_view,
                camera.pos,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
            )?;
        } else {
            self.profile_begin(ProfilePass::GBuffer);
            // SAFETY: The wireframe path binds the same five G-buffer views and frame DSV without the
            // depth prepass.
            unsafe {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(&rtvs), Some(&self.gpu.targets.depth_dsv));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
            }
            frame_draws += self.draw_gbuffer_span_list(
                true,
                view,
                prev_view,
                camera.pos,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
            )?;
            frame_draws += self.draw_gbuffer_span_list(
                false,
                view,
                prev_view,
                camera.pos,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
            )?;
        }
        if self.scene_gpu.characters.is_some() {
            frame_draws += self.render_character_gbuffer_passes(frame, &rtvs)?;
        }
        self.scratch.last_draw_calls = frame_draws;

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
        self.profile_end(ProfilePass::GBuffer);
        self.profile_begin(ProfilePass::Decals);
        // Pass 2 DecalRenderer (`0x140296050`): bgdecal.shpk PS[1] outputs o0, o1, o2, o4 (leaving o3 velocity intact)
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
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
        if options.enable_vfx && !options.legacy_vfx_hlsl && self.vfx.has_gbuffer_decals() {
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
            self.scratch.last_draw_calls += self.vfx.render_gbuffer_decals(
                &self.gpu.device,
                &self.gpu.ctx,
                vp_mat,
                proj,
                camera.near,
                camera.far,
                self.gpu.targets.width as f32,
                self.gpu.targets.height as f32,
                &self.gpu.targets.depth_copy_srv,
                &self.gpu.targets.hdr_copy_srv,
                &self.scene_gpu.reflection_cube_srv,
                self.post
                    .current_adapted_lum_srv(options.enable_auto_exposure),
                &self.states.ds_disabled,
                &self.states.raster.cull_front,
                &self.states.point_clamp,
                &self.states.linear_clamp,
            )?;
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
        self.profile_begin(ProfilePass::HiZBuild);
        if options.debug_mode != 7 {
            self.scene_gpu.hiz.dispatch_and_copy(
                &self.gpu.ctx,
                &self.gpu.targets.depth_copy_srv,
                self.gpu.targets.width,
                self.gpu.targets.height,
                vp_mat,
                camera.pos,
                camera.forward(),
                options.show_furniture,
            )?;
        } else {
            self.scene_gpu.hiz.invalidate();
        }
        self.profile_end(ProfilePass::HiZBuild);
        Ok(())
    }

    pub(super) fn render_viewpos_and_gtao(
        &mut self,
        camera: &Camera,
        options: RenderOptions,
        has_water: bool,
    ) -> Result<ID3D11ShaderResourceView> {
        self.profile_begin(ProfilePass::Gtao);
        let gtao_active = options.enable_gtao && options.gtao_quality != GtaoQuality::Off;
        let active_occlusion_srv = if gtao_active {
            self.gtao.dispatch(
                &self.gpu.ctx,
                camera,
                &self.scratch.cb_camera,
                &self.gpu.targets.depth_copy_tex,
                &self.gpu.targets.depth_copy_srv,
                &self.gpu.targets.depth_prev_srv,
                has_water,
                &self.gpu.targets.gbuf_srv[0],
                &self.gpu.targets.gbuf_srv[3],
                &self.states.point_clamp,
                &self.states.linear_clamp,
                self.history.frame_index,
                options.enable_taa,
                options.gtao_quality,
            )?;
            self.gtao.ao_srv().clone()
        } else {
            self.gtao.reset_history();
            if options.enable_taa {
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
            self.gpu.ctx.IASetInputLayout(&self.native.viewpos_layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.gpu
                .ctx
                .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.native.viewpos_vs, None);
            self.gpu.ctx.PSSetShader(&self.native.viewpos_ps, None);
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

    pub(super) fn render_bank1_pass(
        &mut self,
        frame: &FrameInputs<'_>,
        has_water: bool,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            eval_env,
            level_scale,
            sky_vis,
            elapsed_sec,
            vp,
            w,
            h,
            options,
            ..
        } = *frame;

        if !(options.debug_mode == 1 || options.debug_mode == 7) || !has_water {
            return Ok(());
        }

        unbind_ps_srvs(&self.gpu.ctx);
        let neutral = [127.0 / 255.0, 127.0 / 255.0, 127.0 / 255.0, 1.0 / 255.0];
        let water_bytes = pack_water_parameter_dynamic(
            w,
            h,
            elapsed_sec,
            options.ssr_quality != SsrQuality::Off && options.debug_mode == 1,
            eval_env,
            level_scale,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_water, &water_bytes)?;
        let env_loc_idx = self.scene_gpu.env.select_env_location_slice(camera.pos) as u32;
        self.update_ambient_single_cb(
            view,
            eval_env,
            level_scale,
            self.scene_gpu.reflection_mapping.physical(env_loc_idx),
        )?;

        let rtvs = [
            Some(self.gpu.bank1.gbuf_rtv[0].clone()),
            Some(self.gpu.bank1.gbuf_rtv[1].clone()),
            Some(self.gpu.bank1.gbuf_rtv[2].clone()),
            Some(self.gpu.bank1.gbuf_rtv[3].clone()),
        ];
        // SAFETY: Bank 1 depth and the frame depth have matching copy descriptors. The four water
        // G-buffer RTVs and Bank 1 DSV have the same sample count and extent.
        unsafe {
            for rtv in &self.gpu.bank1.gbuf_rtv {
                self.gpu.ctx.ClearRenderTargetView(rtv, &neutral);
            }
            self.gpu
                .ctx
                .CopyResource(&self.gpu.bank1.depth_tex, &self.gpu.targets.depth_tex);
            self.gpu.ctx.ClearDepthStencilView(
                &self.gpu.bank1.depth_dsv,
                D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&rtvs), Some(&self.gpu.bank1.depth_dsv));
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
        self.scratch.last_draw_calls += self.draw_water_subpass_batches(
            false,
            frustum,
            camera.pos,
            use_hiz,
            view,
            level_scale,
            sky_vis,
            elapsed_sec,
            options,
        )?;
        // SAFETY: Water depth writes are detached before copying to the matching Bank 1 sampling
        // texture.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu
                .ctx
                .CopyResource(&self.gpu.bank1.depth_copy_tex, &self.gpu.bank1.depth_tex);
        }
        unbind_ps_srvs(&self.gpu.ctx);

        self.render_bank1_dir_lighting(frame)?;
        self.render_bank1_local_lights(frame)?;

        // SAFETY: The water lighting subpass writes the Bank 1 diffuse surface and reads depth through
        // the Bank 1 DSV with depth writes disabled.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(
                Some(&[Some(self.gpu.bank1.light_diff_rtv.clone())]),
                Some(&self.gpu.bank1.depth_dsv),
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
        self.scratch.last_draw_calls += self.draw_water_subpass_batches(
            true,
            frustum,
            camera.pos,
            use_hiz,
            view,
            level_scale,
            sky_vis,
            elapsed_sec,
            options,
        )?;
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

    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn render_composite_and_forward(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        has_water: bool,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            prev_view,
            proj,
            eval_env,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_sec,
            hdr_scale,
            w,
            h,
            options,
            ..
        } = *frame;

        // 7. BG COMPOSITE PASS
        self.profile_begin(ProfilePass::Composite);
        unbind_ps_srvs(&self.gpu.ctx);
        let common_comp = pack_common_parameter_scaled(
            w,
            h,
            1.0,
            hdr_scale,
            crate::assets::env::normalized_glare(eval_env.glare_inputs),
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_common, &common_comp)?;
        let env_loc_idx = self.scene_gpu.env.select_env_location_slice(camera.pos) as u32;
        let amb_bytes = pack_ambient_param_array_multi(
            &self.scene_gpu.env,
            eval_env,
            view,
            level_scale,
            &self.scene_gpu.reflection_mapping,
            env_loc_idx,
            options.eorzea_hour,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_ambient_array, &amb_bytes)?;
        self.update_ambient_single_cb(
            view,
            eval_env,
            level_scale,
            self.scene_gpu.reflection_mapping.physical(env_loc_idx),
        )?;

        // SAFETY: The HDR RTV is retained by the frame targets and cleared with four float components.
        unsafe {
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.hdr_rtv, &[0.18, 0.20, 0.24, 0.0]);
        }
        if !self.scene_gpu.env.is_indoor_housing {
            self.render_outdoor_sky_pass(frame)?;
        }

        // SAFETY: The HDR RTV and frame DSV match in size. Both stencil draws use the bound
        // three-vertex composite geometry and its shader input arrays.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(
                Some(&[Some(self.gpu.targets.hdr_rtv.clone())]),
                Some(&self.gpu.targets.depth_dsv),
            );
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(&self.native.comp_layout);
            let comp_stride = 16u32;
            let comp_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.comp_vb.clone())),
                Some(&comp_stride),
                Some(&comp_off),
            );
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.native.comp_vs, None);
            self.gpu.ctx.PSSetShader(&self.native.comp_ps, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                    Some(self.scratch.cb_ambient_array.clone()),
                    Some(self.scratch.cb_bg_ambient.clone()),
                ]),
            );
            let comp_srvs = [
                Some(self.scene_gpu.reflection_srv.clone()),
                Some(active_occlusion_srv.clone()),
                Some(self.states.spm_srv.clone()),
                Some(self.gpu.targets.light_diff_srv.clone()),
                Some(self.gpu.targets.light_spec_srv.clone()),
                Some(self.gpu.targets.gbuf_srv[0].clone()),
                Some(self.gpu.targets.gbuf_srv[1].clone()),
                Some(self.gpu.targets.gbuf_srv[2].clone()),
                Some(self.gpu.targets.gbuf_srv[3].clone()),
                Some(self.gpu.targets.gbuf_srv[4].clone()),
                Some(self.gpu.targets.view_pos_srv.clone()),
            ];
            let comp_samps = [
                Some(self.states.linear_clamp.clone()),
                Some(self.states.linear_clamp.clone()),
                Some(self.states.point_wrap.clone()),
                Some(self.states.point_wrap.clone()),
                Some(self.states.point_clamp.clone()),
                Some(self.states.point_clamp.clone()),
                Some(self.states.point_clamp.clone()),
                Some(self.states.point_clamp.clone()),
                Some(self.states.point_clamp.clone()),
                Some(self.states.linear_clamp.clone()),
            ];
            self.gpu.ctx.PSSetShaderResources(0, Some(&comp_srvs));
            self.gpu.ctx.PSSetSamplers(0, Some(&comp_samps));
            // Pass 1 (`0x1402946F4`): BG (0x10) / Terrain (0x80), Ref=0x00 NOT_EQUAL, clear upper nibble
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_composite_bg, 0x00);
            self.gpu.ctx.Draw(3, 0);
            // Pass 2 (`0x140294766`): Chara/Model (0x20), Ref=0x20 EQUAL, clear upper nibble.
            // Character G-Buffer shaders write world-space normal into RT4 (`o4.xyz`) with
            // `o4.w ≈ 0`, whereas `bg_composite` treats `t9` (`g_SamplerGBuffer4`) as BG
            // colored specular when `o1.x >= 1.0` (`characterlegacy.shpk` no-mask / bright-mask
            // materials). Rebind `t9` to neutral white with `A = 0` so Pass 2 preserves white
            // specular and zero BG emissive without altering Pass 1.
            if self.scene_gpu.has_chara_stencil {
                self.gpu
                    .ctx
                    .PSSetShaderResources(9, Some(&[Some(self.states.white_a0_1x1_srv.clone())]));
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_composite_chara, 0x20);
                self.gpu.ctx.Draw(3, 0);
            }
        }
        self.profile_end(ProfilePass::Composite);

        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass6PostComposite, false)?;
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass7SkyLayer, false)?;
        self.profile_end(ProfilePass::VfxForward);
        self.profile_begin(ProfilePass::GlareCapture);
        if matches!(options.debug_mode, 1 | 7) && (options.enable_bloom || options.enable_godrays) {
            self.capture_pass7_glare(frame)?;
        }
        self.profile_end(ProfilePass::GlareCapture);
        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass8PreWater, false)?;
        self.profile_end(ProfilePass::VfxForward);

        // 7a / Pass 9. HALF-RES HI-Z + GENERAL SSR + WATER SSR
        self.profile_begin(ProfilePass::Ssr);
        let ssr_active = options.ssr_quality != SsrQuality::Off && options.debug_mode == 1;
        if ssr_active {
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: Detaching HDR output permits a copy to its distinct, descriptor-matched SSR input
            // texture.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
            }
            self.ssr.dispatch_hiz(
                &self.gpu.ctx,
                &self.gpu.targets.depth_copy_srv,
                &self.states.point_clamp,
            );
            self.ssr.render_general_ssr(
                &self.gpu.ctx,
                w,
                h,
                &self.native.comp_layout,
                &self.native.comp_vb,
                &self.scratch.cb_camera,
                &self.states.spm_srv,
                &self.gpu.targets.gbuf_srv,
                &self.gpu.targets.hdr_copy_srv,
                &self.gpu.targets.hdr_rtv,
                &self.states.point_clamp,
                &self.states.linear_clamp,
                &self.states.raster.cull_back,
                &self.states.bs_opaque,
                &self.states.bs_ssr_merge,
            )?;

            if has_water {
                // SAFETY: Water SSR samples a distinct copy of the full-resolution HDR scene after the
                // general reflection pass.
                unsafe {
                    self.gpu
                        .ctx
                        .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
                }
                self.bind_dummy_vbs();
                let batches = &self.scene_gpu.batches;
                let hiz_occ = &self.scene_gpu.hiz;
                let active_indices = &mut self.scratch.active_indices_scratch;
                let rs_back = &self.states.raster.cull_back;
                let rs_none = &self.states.raster.cull_none;
                self.ssr.render_water_ssr(
                    &self.gpu.ctx,
                    options.ssr_quality,
                    w,
                    h,
                    &self.native.comp_layout,
                    &self.native.comp_vb,
                    &self.scratch.cb_camera,
                    &self.gpu.targets.view_pos_srv,
                    &self.gpu.targets.hdr_copy_srv,
                    &self.states.point_clamp,
                    &self.states.linear_clamp,
                    &self.states.raster.cull_back,
                    &self.states.bs_opaque,
                    |ctx, cb_inst| {
                        draw_water_ssr_geometry(
                            ctx,
                            cb_inst,
                            batches,
                            hiz_occ,
                            active_indices,
                            rs_back,
                            rs_none,
                            frustum,
                            camera.pos,
                            use_hiz,
                            view,
                            options.show_furniture,
                        )
                    },
                )?;
            }

            let full_vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            // SAFETY: The single full-resolution viewport remains live for this call and restores the
            // frame extent after SSR.
            unsafe {
                self.gpu.ctx.RSSetViewports(Some(&[full_vp]));
            }
        }
        self.profile_end(ProfilePass::Ssr);

        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass9PostSsr, false)?;
        self.profile_end(ProfilePass::VfxForward);

        // 7b. WATER CAUSTICS + WATER PASS (PASS_WATER outputs sqrt-HDR after internal refraction -> bs_opaque)
        self.profile_begin(ProfilePass::Water);
        if has_water {
            unbind_ps_srvs(&self.gpu.ctx);
            let water_bytes =
                pack_water_parameter_dynamic(w, h, elapsed_sec, ssr_active, eval_env, level_scale);
            update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_water, &water_bytes)?;
            if options.debug_mode == 1 {
                self.bind_dummy_vbs();
                let batches = &self.scene_gpu.batches;
                let hiz_occ = &self.scene_gpu.hiz;
                let active_indices = &mut self.scratch.active_indices_scratch;
                self.scratch.last_draw_calls += self.water_caustics.render(
                    &self.gpu.ctx,
                    w,
                    h,
                    &self.native.comp_layout,
                    &self.native.comp_vb,
                    &self.scratch.cb_camera,
                    &self.scratch.cb_water,
                    &self.gpu.targets.depth_copy_srv,
                    &self.gpu.targets.view_pos_srv,
                    &self.gpu.targets.gbuf_srv[0],
                    &self.states.sys_tex.caustics_3d,
                    &self.gpu.targets.hdr_rtv,
                    &self.states.point_clamp,
                    &self.states.linear_clamp,
                    &self.states.linear_wrap,
                    &self.states.raster.cull_back,
                    &self.states.raster.cull_none,
                    &self.states.bs_opaque,
                    |ctx, cb_inst, cb_mat| {
                        draw_water_caustics_geometry(
                            ctx,
                            cb_inst,
                            cb_mat,
                            batches,
                            hiz_occ,
                            active_indices,
                            frustum,
                            camera.pos,
                            use_hiz,
                            view,
                            options.show_furniture,
                        )
                    },
                )?;
            }
            // SAFETY: Refraction reads the distinct HDR copy; the original HDR and matching frame depth
            // views are then rebound for the water surface.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
                self.gpu.ctx.OMSetRenderTargets(
                    Some(&[Some(self.gpu.targets.hdr_rtv.clone())]),
                    Some(&self.gpu.targets.depth_dsv),
                );
                self.gpu
                    .ctx
                    .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_water_surface, 0x40);
                self.gpu
                    .ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.scratch.last_draw_calls += self.draw_water_batches(
                frustum,
                camera.pos,
                use_hiz,
                view,
                level_scale,
                sky_vis,
                elapsed_sec,
                options,
                ssr_active,
            )?;
        }

        if has_water && ((eval_env.fog_enabled && options.debug_mode == 1) || options.enable_vfx) {
            // SAFETY: Water depth is detached before refreshing its matching sampling copy for fog and
            // VFX.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu.ctx.CopyResource(
                    &self.gpu.targets.depth_copy_tex,
                    &self.gpu.targets.depth_tex,
                );
            }
        }
        self.profile_end(ProfilePass::Water);

        // Pass 10a. RETAIL `Fog_GU.shcd` (before Forward Transparent / Main VFX)
        self.profile_begin(ProfilePass::Fog);
        if eval_env.fog_enabled && options.debug_mode == 1 {
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: Fog samples the matching HDR copy after color output and PS input views have been
            // unbound.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
            }
            self.post.run_fog_pass(
                &self.gpu.ctx,
                &self.gpu.targets.hdr_rtv,
                &self.gpu.targets.hdr_copy_srv,
                &self.gpu.targets.depth_copy_srv,
                &self.states.linear_clamp,
                &self.states.point_clamp,
                &self.states.raster.cull_none,
                eval_env,
                camera.pos,
                view,
                proj,
                camera.near,
                camera.far,
                options.is_indoor,
            )?;
        }
        self.profile_end(ProfilePass::Fog);

        self.profile_begin(ProfilePass::VfxForward);
        if options.enable_dof && (options.debug_mode == 1 || options.debug_mode == 7) {
            self.post.update_dof_coc_lut(
                &self.gpu.ctx,
                &self.states.raster.cull_none,
                camera.near,
                camera.far,
                options.dof_focus_dist,
                options.dof_aperture,
            )?;
            let full_vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            // SAFETY: The post-CoC viewport spans the current full-size frame; its one-element slice
            // lives through the restore.
            unsafe {
                self.gpu.ctx.RSSetViewports(Some(&[full_vp]));
            }
        }

        if options.enable_dof {
            // SAFETY: The VFX pipeline retains the frame-sized DoF mask and the clear provides all four
            // color components.
            unsafe {
                self.gpu
                    .ctx
                    .ClearRenderTargetView(self.vfx.dof_mask_rtv(), &[0.0; 4]);
            }
        }

        self.dispatch_vfx_bucket(
            frame,
            ApricotRenderBucket::Pass10PostFog,
            options.enable_dof,
        )?;
        self.profile_end(ProfilePass::VfxForward);

        // 7c. FORWARD TRANSPARENT PASS
        self.profile_begin(ProfilePass::Transparent);
        self.scratch.transparent_draws = 0;
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
            "transparent",
        ) {
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: Forward transparency uses the retained HDR output with its matching, read-only
            // frame depth and the HDR alpha blend state.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(
                    Some(&[Some(self.gpu.targets.hdr_rtv.clone())]),
                    Some(&self.gpu.targets.depth_dsv),
                );
                self.gpu.ctx.OMSetBlendState(
                    &self.states.bs_alpha_hdr,
                    Some(&[0.0; 4]),
                    0xFFFF_FFFF,
                );
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_depth_read_only, 0);
                self.gpu
                    .ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.scratch.transparent_draws = self.draw_material_batches(
                frustum,
                camera.pos,
                use_hiz,
                view,
                prev_view,
                level_scale,
                sky_vis,
                elapsed_sec,
                prev_elapsed_sec,
                options,
                BatchPass::Transparent,
            )?;
            self.scratch.last_draw_calls += self.scratch.transparent_draws;
        }
        let chara_glass_draws = self.render_character_glass_pass(frame)?;
        self.scratch.transparent_draws += chara_glass_draws;
        self.scratch.last_draw_calls += chara_glass_draws;
        self.profile_end(ProfilePass::Transparent);

        // 7d. ADDITIVE LIGHTSHAFT PASS (window sunbeams -> HDR)
        self.profile_begin(ProfilePass::Lightshaft);
        if options.enable_lightshafts
            && self.has_visible_forward_batches(
                frustum,
                camera.pos,
                use_hiz,
                options.show_furniture,
                "lightshaft",
            )
        {
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: Lightshafts bind the same-sized HDR and depth views and the additive blend state
            // before the shafts draw.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(
                    Some(&[Some(self.gpu.targets.hdr_rtv.clone())]),
                    Some(&self.gpu.targets.depth_dsv),
                );
                self.gpu.ctx.OMSetBlendState(
                    &self.states.bs_additive_hdr,
                    Some(&[0.0; 4]),
                    0xFFFF_FFFF,
                );
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_depth_read_only, 0);
                self.gpu.ctx.RSSetState(&self.states.raster.cull_none);
                self.gpu
                    .ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.scratch.last_draw_calls += self.draw_lightshaft_batches(
                frustum,
                camera.pos,
                use_hiz,
                eval_env,
                elapsed_sec,
                options.show_furniture,
            )?;
        }
        self.profile_end(ProfilePass::Lightshaft);

        // 7e. View 30 Pass 11 .AVFX FURNITURE PARTICLE BILLBOARDS / RIBBONS / MODELS
        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(
            frame,
            ApricotRenderBucket::Pass11MainVfx,
            options.enable_dof,
        )?;
        self.profile_end(ProfilePass::VfxForward);

        // 7f. Outdoor weather precipitation (rain / snow) -> HDR
        self.scratch.last_draw_calls += self.render_precipitation_pass(frame)?;
        Ok(())
    }

    fn render_debug_present(
        &self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let present_param = PresentParam {
            mode: frame.options.debug_mode,
            exposure: frame.options.exposure,
            width: frame.w,
            height: frame.h,
        };
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_present,
            bytemuck::bytes_of(&present_param),
        )?;

        // SAFETY: The debug shader writes the present target while reading separate frame textures.
        // Its procedural triangle uses three vertex IDs and no vertex buffers.
        unsafe {
            self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.gpu.targets.present_rtv.clone())]), None);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_disabled, 0);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_none);
            self.gpu.ctx.IASetInputLayout(None);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.shaders.present_vs, None);
            self.gpu.ctx.PSSetShader(&self.shaders.present_ps, None);
            self.gpu
                .ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_present.clone())]));
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.gpu.targets.hdr_srv.clone()),
                    Some(self.gpu.targets.gbuf_srv[0].clone()),
                    Some(self.gpu.targets.gbuf_srv[1].clone()),
                    Some(self.gpu.targets.gbuf_srv[2].clone()),
                    Some(self.gpu.targets.light_diff_srv.clone()),
                    Some(self.gpu.targets.depth_copy_srv.clone()),
                    Some(active_occlusion_srv.clone()),
                    Some(self.gpu.targets.shadow_mask_srv.clone()),
                ]),
            );
            self.gpu.ctx.Draw(3, 0);
        }
        Ok(())
    }

    pub(super) fn render_post_or_debug(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            view,
            proj,
            cam_vel_mat,
            eval_env,
            dt_sec,
            options,
            ..
        } = *frame;

        unbind_ps_srvs(&self.gpu.ctx);
        if options.debug_mode == 1 || options.debug_mode == 7 {
            self.profile_begin(ProfilePass::PostPreTonemap);
            let prev_proj_inv = self.history.prev_proj.unwrap_or(proj).inverse();
            self.post.execute_pre_tonemap(
                &self.gpu.ctx,
                &self.gpu.targets.hdr_rtv,
                &self.gpu.targets.hdr_srv,
                &self.gpu.targets.view_pos_srv,
                &self.gpu.targets.depth_copy_srv,
                &self.gpu.targets.depth_prev_srv,
                self.gtao.velocity_srv(),
                self.vfx.dof_mask_srv(),
                &self.states.linear_clamp,
                &self.states.point_clamp,
                &self.states.raster.cull_none,
                eval_env,
                view,
                proj,
                prev_proj_inv,
                camera.near,
                camera.far,
                options.exposure,
                dt_sec,
                options.enable_auto_exposure,
                options.enable_dof,
                options.dof_focus_dist,
                options.dof_aperture,
                options.enable_bloom,
                options.enable_godrays,
                options.enable_taa,
            )?;
            self.profile_end(ProfilePass::PostPreTonemap);
            self.profile_begin(ProfilePass::VfxForward);
            let post_a_rtv = self.post.post_a_rtv().clone();
            self.dispatch_vfx_post_bucket(
                frame,
                ApricotRenderBucket::Pass13PostTonemap,
                post_a_rtv,
                true,
            )?;
            self.profile_end(ProfilePass::VfxForward);
            self.profile_begin(ProfilePass::PostTonemap);
            let out_slot = self.post.execute_post_tonemap(
                &self.gpu.ctx,
                &self.gpu.targets.depth_copy_srv,
                &self.gpu.targets.depth_prev_srv,
                self.gtao.velocity_srv(),
                &self.states.linear_clamp,
                &self.states.point_clamp,
                &self.states.raster.cull_none,
                eval_env,
                cam_vel_mat,
                options.soft_focus,
                options.chromatic_aberration,
                options.enable_taa,
                options.enable_fxaa,
                options.enable_vignette,
                options.enable_motion_blur,
                options.motion_blur_strength,
            )?;
            self.profile_end(ProfilePass::PostTonemap);
            self.profile_begin(ProfilePass::VfxForward);
            let overlay_rtv = self.post.slot_rtv(out_slot).clone();
            self.dispatch_vfx_post_bucket(
                frame,
                ApricotRenderBucket::Pass15Overlay,
                overlay_rtv,
                false,
            )?;
            self.profile_end(ProfilePass::VfxForward);
            self.profile_begin(ProfilePass::ToneAdjust);
            self.post.execute_tone_adjust(
                &self.gpu.ctx,
                out_slot,
                &self.gpu.targets.present_rtv,
                &self.states.linear_clamp,
                &self.states.raster.cull_none,
                options.gamma,
                options.output_lut_mode,
                options.output_lut_strength,
            )?;
        } else {
            self.profile_begin(ProfilePass::ToneAdjust);
            self.render_debug_present(frame, active_occlusion_srv)?;
        }
        unbind_ps_srvs(&self.gpu.ctx);
        // SAFETY: The two distinct depth copy resources share layout and dimensions; detaching outputs
        // and PS inputs precedes the history copy.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.ctx.CopyResource(
                &self.gpu.targets.depth_prev_tex,
                &self.gpu.targets.depth_copy_tex,
            );
        }
        self.post.mark_depth_prev_valid();
        self.profile_end(ProfilePass::ToneAdjust);
        Ok(())
    }

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub fn captured_adapt_lum(&self, options: &RenderOptions) -> Option<f32> {
        if options.debug_mode != 1 || !options.enable_auto_exposure {
            return None;
        }
        self.post.captured_adapt_lum(&self.gpu.ctx)
    }

    pub fn save_png(&self, out_path: &Path) -> Result<()> {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let src_tex: ID3D11Texture2D = if let Some(t) = &self.gpu.targets.present_tex {
            t.clone()
        } else if let Some(sc) = &self.gpu.swap_chain {
            // SAFETY: Index zero is the backbuffer of this retained swap chain; GetBuffer returns an
            // owned 2D texture reference.
            unsafe { sc.GetBuffer(0)? }
        } else {
            return Err(anyhow!("No present texture available for readback"));
        };

        let w = self.gpu.targets.width as usize;
        let h = self.gpu.targets.height as usize;
        let mut rgba = vec![0u8; w * h * 4];

        // SAFETY: The staging and present textures have matching RGBA8 dimensions. A read mapping
        // provides at least width * 4 bytes per row, stepped by RowPitch and copied before Unmap.
        unsafe {
            self.gpu
                .ctx
                .CopyResource(&self.gpu.targets.staging_readback, &src_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.ctx.Map(
                &self.gpu.targets.staging_readback,
                0,
                D3D11_MAP_READ,
                0,
                Some(&mut mapped),
            )?;
            let src_ptr = mapped.pData.cast::<u8>();
            let pitch = mapped.RowPitch as usize;
            for y in 0..h {
                let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), w * 4);
                let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                dst.copy_from_slice(row);
                for x in 0..w {
                    dst[x * 4 + 3] = 255;
                }
            }
            self.gpu.ctx.Unmap(&self.gpu.targets.staging_readback, 0);
        }

        let file = File::create(out_path)?;
        let bw = BufWriter::new(file);
        let mut encoder = png::Encoder::new(bw, self.gpu.targets.width, self.gpu.targets.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgba)?;
        Ok(())
    }
}
