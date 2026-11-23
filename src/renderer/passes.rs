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
use super::culling::Frustum;
use super::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use super::params::{
    pack_ambient_param_array_multi, pack_ambient_param_single, pack_water_parameter_dynamic,
};
use super::posteffect::DOF_COC_LUT_RANGE;
use super::types::{BatchPass, GtaoQuality, PresentParam, RenderOptions, SsrQuality};
use crate::assets::avfx::ApricotRenderBucket;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::{Camera, pack_common_parameter_scaled};

impl Renderer {
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    fn bind_dummy_vbs(&self) {
        let dummy_zero_strides = [0u32, 0u32];
        let dummy_zero_offsets = [0u32, 0u32];
        let dummy_bufs = [
            Some(self.dummy_vb_white.clone()),
            Some(self.dummy_vb_zero.clone()),
        ];
        unsafe {
            self.ctx.IASetVertexBuffers(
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
            &self.env,
            eval_env,
            view,
            level_scale,
            self.has_cubemap,
            env_loc_idx,
        );
        update_dynamic_buffer(&self.ctx, &self.cb_ambient_single, &single_amb)
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    fn dispatch_vfx_to_target(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        view: Mat4,
        proj: Mat4,
        vp: Option<&D3D11_VIEWPORT>,
        w: f32,
        h: f32,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        bucket: ApricotRenderBucket,
        target_rtv: ID3D11RenderTargetView,
        bind_depth: bool,
        bind_dof_mask: bool,
        tm_blend: f32,
        unbind_after: bool,
    ) -> Result<()> {
        if !options.enable_vfx || !self.vfx.has_bucket(bucket) {
            return Ok(());
        }
        unbind_ps_srvs(&self.ctx);
        if !options.legacy_vfx_hlsl && self.vfx.bucket_needs_hdr_copy(bucket) {
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
            }
        }
        let dsv: Option<&ID3D11DepthStencilView> =
            bind_depth.then_some(&self.targets.depth_dsv);
        unsafe {
            if let Some(v) = vp {
                self.ctx.RSSetViewports(Some(&[*v]));
            }
            if bind_dof_mask {
                let rtvs = [Some(target_rtv), Some(self.vfx.dof_mask_rtv().clone())];
                self.ctx.OMSetRenderTargets(Some(&rtvs), dsv);
            } else {
                self.ctx.OMSetRenderTargets(Some(&[Some(target_rtv)]), dsv);
            }
        }
        let hiz_opt = if use_hiz { Some(&self.hiz) } else { None };
        let env_level = 0.1 + 0.9 * level_scale;
        let ambient_lin = if self.env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4
        {
            let e_sq = eval_env.extra_ambient_intensity.powi(2) * env_level;
            [
                (eval_env.extra_ambient_rgb[0] * e_sq).max(0.01),
                (eval_env.extra_ambient_rgb[1] * e_sq).max(0.01),
                (eval_env.extra_ambient_rgb[2] * e_sq).max(0.01),
            ]
        } else {
            let amb_scale_sq = eval_env.ambient_scale.powi(2) * env_level;
            [
                (eval_env.amb_sh_r[3].max(0.0) * amb_scale_sq).max(0.04),
                (eval_env.amb_sh_g[3].max(0.0) * amb_scale_sq).max(0.04),
                (eval_env.amb_sh_b[3].max(0.0) * amb_scale_sq).max(0.04),
            ]
        };
        let dir_col_lin = if self.territory_id != 0 {
            [0.12, 0.12, 0.12]
        } else {
            eval_env.dir_light_color_sq
        };
        let dir_toward_surface = -eval_env.sun_dir;
        let hdr_scale = self.post.current_hdr_scale();
        let dof_lut_override = options.enable_dof.then_some((
            self.post.dof_coc_lut_srv(),
            camera.near,
            1.0 / DOF_COC_LUT_RANGE,
        ));
        self.last_draw_calls += self.vfx.render(
            &self.device,
            &self.ctx,
            camera.pos,
            view.inverse(),
            proj * view,
            proj,
            frustum,
            hiz_opt,
            camera.near,
            camera.far,
            w,
            h,
            &self.targets.depth_copy_srv,
            &self.targets.hdr_copy_srv,
            &self.reflection_cube_srv,
            self.post
                .current_adapted_lum_srv(options.enable_auto_exposure),
            &self.scene_lights,
            ambient_lin,
            dir_toward_surface,
            dir_col_lin,
            hdr_scale,
            tm_blend,
            level_scale,
            &self.ds_depth_read_only,
            &self.ds_disabled,
            &self.rs_cull_back,
            &self.rs_cull_front,
            &self.rs_cull_none,
            &self.point_clamp,
            &self.linear_clamp,
            elapsed_sec,
            options.show_furniture,
            options.legacy_vfx_hlsl,
            Some(bucket),
            dof_lut_override,
        )?;
        if unbind_after {
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_vfx_bucket(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        view: Mat4,
        proj: Mat4,
        w: f32,
        h: f32,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        bucket: ApricotRenderBucket,
        bind_dof_mask: bool,
    ) -> Result<()> {
        let hdr_rtv = self.targets.hdr_rtv.clone();
        self.dispatch_vfx_to_target(
            camera,
            frustum,
            view,
            proj,
            None,
            w,
            h,
            use_hiz,
            eval_env,
            level_scale,
            elapsed_sec,
            options,
            bucket,
            hdr_rtv,
            true,
            bind_dof_mask,
            eval_env.tonemap_blend,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_vfx_post_bucket(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        view: Mat4,
        proj: Mat4,
        vp: &D3D11_VIEWPORT,
        w: f32,
        h: f32,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        bucket: ApricotRenderBucket,
        target_rtv: ID3D11RenderTargetView,
        bind_depth: bool,
    ) -> Result<()> {
        self.dispatch_vfx_to_target(
            camera,
            frustum,
            view,
            proj,
            Some(vp),
            w,
            h,
            use_hiz,
            eval_env,
            level_scale,
            elapsed_sec,
            options,
            bucket,
            target_rtv,
            bind_depth,
            true,
            0.0,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub(super) fn render_gbuffer_pass(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        prev_view: Mat4,
        proj: Mat4,
        vp_mat: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<()> {
        self.collect_visible_opaque_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
        );

        let rtvs: [Option<ID3D11RenderTargetView>; 5] = [
            Some(self.targets.gbuf_rtv[0].clone()),
            Some(self.targets.gbuf_rtv[1].clone()),
            Some(self.targets.gbuf_rtv[2].clone()),
            Some(self.targets.gbuf_rtv[3].clone()),
            Some(self.targets.gbuf_rtv[4].clone()),
        ];
        unsafe {
            for (idx, r) in self.targets.gbuf_rtv.iter().enumerate() {
                // Clear GBuffer3 (velocity) to FP16 max sentinel [65504.0, 0, 0, 0] for ScreenSpaceVelocity.shcd.
                let clear = if idx == 3 {
                    [65504.0, 0.0, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
                self.ctx.ClearRenderTargetView(r, &clear);
            }
            self.ctx.ClearDepthStencilView(
                &self.targets.depth_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0, // Reverse-Z far plane
                0,
            );
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();

        let mut frame_draws = 0usize;
        if options.debug_mode != 7 {
            // 1a. Non-discard Depth Pre-Pass (depth/stencil write only -> eliminates G-Buffer 5xMRT overdraw)
            unsafe {
                self.ctx
                    .OMSetRenderTargets(None, Some(&self.targets.depth_dsv));
                self.ctx.OMSetDepthStencilState(&self.ds_gbuffer, 0x10);
                self.ctx.PSSetShader(None, None);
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

            // 1b. G-Buffer shading: pre-passed batches use EQUAL (zero overdraw), discard batches use GREATER_EQUAL
            unsafe {
                self.ctx
                    .OMSetRenderTargets(Some(&rtvs), Some(&self.targets.depth_dsv));
                self.ctx.OMSetDepthStencilState(&self.ds_gbuffer_equal, 0);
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
            unsafe {
                self.ctx.OMSetDepthStencilState(&self.ds_gbuffer, 0x10);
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
            unsafe {
                self.ctx
                    .OMSetRenderTargets(Some(&rtvs), Some(&self.targets.depth_dsv));
                self.ctx.OMSetDepthStencilState(&self.ds_gbuffer, 0x10);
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
        self.last_draw_calls = frame_draws;

        unbind_ps_srvs(&self.ctx);
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx
                .CopyResource(&self.targets.depth_copy_tex, &self.targets.depth_tex);
        }
        // Pass 2 DecalRenderer (`0x140296050`): bgdecal.shpk PS[1] outputs o0, o1, o2, o4 (leaving o3 velocity intact)
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
            "decal",
        ) {
            let decal_rtvs = [
                Some(self.targets.gbuf_rtv[0].clone()),
                Some(self.targets.gbuf_rtv[1].clone()),
                Some(self.targets.gbuf_rtv[2].clone()),
                None,
                Some(self.targets.gbuf_rtv[4].clone()),
            ];
            unsafe {
                self.ctx
                    .OMSetRenderTargets(Some(&decal_rtvs), Some(&self.targets.depth_dsv));
                self.ctx
                    .OMSetBlendState(&self.bs_alpha, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_depth_read_only, 0);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.last_draw_calls +=
                self.draw_decal_batches(frustum, camera.pos, use_hiz, view, proj, options)?;
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
        }
        if options.enable_vfx && !options.legacy_vfx_hlsl && self.vfx.has_gbuffer_decals() {
            let gbuf_decal_rtvs = [
                Some(self.targets.gbuf_rtv[0].clone()),
                Some(self.targets.gbuf_rtv[1].clone()),
                Some(self.targets.gbuf_rtv[2].clone()),
            ];
            unsafe {
                self.ctx.OMSetRenderTargets(Some(&gbuf_decal_rtvs), None);
            }
            let hiz_opt = if use_hiz { Some(&self.hiz) } else { None };
            self.last_draw_calls += self.vfx.render_gbuffer_decals(
                &self.device,
                &self.ctx,
                camera.pos,
                vp_mat,
                proj,
                frustum,
                hiz_opt,
                camera.near,
                camera.far,
                self.targets.width as f32,
                self.targets.height as f32,
                &self.targets.depth_copy_srv,
                &self.targets.hdr_copy_srv,
                &self.reflection_cube_srv,
                self.post
                    .current_adapted_lum_srv(options.enable_auto_exposure),
                level_scale,
                &self.ds_disabled,
                &self.rs_cull_front,
                &self.point_clamp,
                &self.linear_clamp,
                elapsed_sec,
                options.show_furniture,
            )?;
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
        }
        if options.debug_mode != 7 {
            self.hiz.dispatch_and_copy(
                &self.ctx,
                &self.targets.depth_copy_srv,
                self.targets.width,
                self.targets.height,
                vp_mat,
                camera.pos,
                camera.forward(),
                options.show_furniture,
            )?;
        } else {
            self.hiz.invalidate();
        }
        Ok(())
    }

    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub(super) fn render_viewpos_and_gtao(
        &mut self,
        camera: &Camera,
        options: RenderOptions,
    ) -> Result<ID3D11ShaderResourceView> {
        let gtao_active = options.enable_gtao && options.gtao_quality != GtaoQuality::Off;
        let active_occlusion_srv = if gtao_active {
            self.gtao.dispatch(
                &self.ctx,
                camera,
                &self.cb_camera,
                &self.targets.depth_copy_tex,
                &self.targets.depth_copy_srv,
                &self.targets.gbuf_srv[0],
                &self.targets.gbuf_srv[3],
                &self.point_clamp,
                &self.linear_clamp,
                self.frame_index,
                options.enable_taa,
                options.gtao_quality,
            )?;
            self.gtao.ao_srv().clone()
        } else {
            if options.enable_taa {
                self.gtao.dispatch_velocity(
                    &self.ctx,
                    &self.cb_camera,
                    &self.targets.depth_copy_srv,
                    &self.targets.gbuf_srv[3],
                )?;
            }
            self.dummy_occlusion_srv.clone()
        };

        unsafe {
            self.ctx
                .OMSetRenderTargets(Some(&[Some(self.targets.view_pos_rtv.clone())]), None);
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            self.ctx.RSSetState(&self.rs_cull_back);
            self.ctx.IASetInputLayout(&self.native.viewpos_layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.ctx
                .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.native.viewpos_vs, None);
            self.ctx.PSSetShader(&self.native.viewpos_ps, None);
            self.ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_common.clone()), Some(self.cb_camera.clone())]),
            );
            self.ctx
                .PSSetShaderResources(0, Some(&[Some(self.targets.depth_copy_srv.clone())]));
            self.ctx
                .PSSetSamplers(0, Some(&[Some(self.point_clamp.clone())]));
            self.ctx.DrawIndexed(6, 0, 0);
        }
        Ok(active_occlusion_srv)
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub(super) fn render_bank1_pass(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        vp: &D3D11_VIEWPORT,
        w: f32,
        h: f32,
        options: RenderOptions,
    ) -> Result<()> {
        if !(options.debug_mode == 1 || options.debug_mode == 7)
            || !self.has_visible_forward_batches(
                frustum,
                camera.pos,
                use_hiz,
                options.show_furniture,
                "water",
            )
        {
            return Ok(());
        }

        unbind_ps_srvs(&self.ctx);
        let neutral = [127.0 / 255.0, 127.0 / 255.0, 127.0 / 255.0, 1.0 / 255.0];
        let water_bytes = pack_water_parameter_dynamic(
            w,
            h,
            elapsed_sec,
            options.ssr_quality != SsrQuality::Off && options.debug_mode == 1,
            eval_env,
            level_scale,
        );
        update_dynamic_buffer(&self.ctx, &self.cb_water, &water_bytes)?;
        let env_loc_idx = self.env.select_env_location_slice(camera.pos) as u32;
        self.update_ambient_single_cb(view, eval_env, level_scale, env_loc_idx)?;

        let rtvs = [
            Some(self.bank1.gbuf_rtv[0].clone()),
            Some(self.bank1.gbuf_rtv[1].clone()),
            Some(self.bank1.gbuf_rtv[2].clone()),
            Some(self.bank1.gbuf_rtv[3].clone()),
        ];
        unsafe {
            for rtv in &self.bank1.gbuf_rtv {
                self.ctx.ClearRenderTargetView(rtv, &neutral);
            }
            self.ctx
                .CopyResource(&self.bank1.depth_tex, &self.targets.depth_tex);
            self.ctx.ClearDepthStencilView(
                &self.bank1.depth_dsv,
                D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            self.ctx
                .OMSetRenderTargets(Some(&rtvs), Some(&self.bank1.depth_dsv));
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.OMSetDepthStencilState(&self.ds_gbuffer, 0x10);
            self.ctx.RSSetViewports(Some(&[*vp]));
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();
        self.last_draw_calls += self.draw_water_subpass_batches(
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
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx
                .CopyResource(&self.bank1.depth_copy_tex, &self.bank1.depth_tex);
        }
        unbind_ps_srvs(&self.ctx);

        self.render_bank1_dir_lighting(view, eval_env, level_scale, vp, options)?;
        self.render_bank1_local_lights(
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            eval_env,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
        )?;

        unsafe {
            self.ctx.OMSetRenderTargets(
                Some(&[Some(self.bank1.light_diff_rtv.clone())]),
                Some(&self.bank1.depth_dsv),
            );
            self.ctx
                .OMSetBlendState(&self.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.OMSetDepthStencilState(&self.ds_depth_read_only, 0);
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.bind_dummy_vbs();
        self.last_draw_calls += self.draw_water_subpass_batches(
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
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        unbind_ps_srvs(&self.ctx);
        self.bank1_active = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub(super) fn render_composite_and_forward(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        prev_view: Mat4,
        proj: Mat4,
        eval_env: &EvaluatedEnv,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        hdr_scale: f32,
        w: f32,
        h: f32,
        options: RenderOptions,
    ) -> Result<()> {
        // 7. BG COMPOSITE PASS
        unbind_ps_srvs(&self.ctx);
        let common_comp = pack_common_parameter_scaled(w, h, 1.0, hdr_scale);
        update_dynamic_buffer(&self.ctx, &self.cb_common, &common_comp)?;
        let env_loc_idx = self.env.select_env_location_slice(camera.pos) as u32;
        let amb_bytes = pack_ambient_param_array_multi(
            &self.env,
            eval_env,
            view,
            level_scale,
            self.has_cubemap,
            env_loc_idx,
            options.eorzea_hour,
        );
        update_dynamic_buffer(&self.ctx, &self.cb_ambient_array, &amb_bytes)?;
        self.update_ambient_single_cb(view, eval_env, level_scale, env_loc_idx)?;

        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.targets.hdr_rtv, &[0.18, 0.20, 0.24, 0.0]);
            self.ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.hdr_rtv.clone())]),
                Some(&self.targets.depth_dsv),
            );
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.RSSetState(&self.rs_cull_back);
            self.ctx.IASetInputLayout(&self.native.comp_layout);
            let comp_stride = 16u32;
            let comp_off = 0u32;
            self.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.comp_vb.clone())),
                Some(&comp_stride),
                Some(&comp_off),
            );
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.native.comp_vs, None);
            self.ctx.PSSetShader(&self.native.comp_ps, None);
            self.ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.cb_common.clone())]));
            self.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_common.clone()),
                    Some(self.cb_camera.clone()),
                    Some(self.cb_ambient_array.clone()),
                    Some(self.cb_bg_ambient.clone()),
                ]),
            );
            let comp_srvs = [
                Some(self.reflection_srv.clone()),
                Some(active_occlusion_srv.clone()),
                Some(self.spm_srv.clone()),
                Some(self.targets.light_diff_srv.clone()),
                Some(self.targets.light_spec_srv.clone()),
                Some(self.targets.gbuf_srv[0].clone()),
                Some(self.targets.gbuf_srv[1].clone()),
                Some(self.targets.gbuf_srv[2].clone()),
                Some(self.targets.gbuf_srv[3].clone()),
                Some(self.targets.gbuf_srv[4].clone()),
                Some(self.targets.view_pos_srv.clone()),
            ];
            let comp_samps = [
                Some(self.linear_clamp.clone()),
                Some(self.linear_clamp.clone()),
                Some(self.point_wrap.clone()),
                Some(self.point_wrap.clone()),
                Some(self.point_clamp.clone()),
                Some(self.point_clamp.clone()),
                Some(self.point_clamp.clone()),
                Some(self.point_clamp.clone()),
                Some(self.point_clamp.clone()),
                Some(self.linear_clamp.clone()),
            ];
            self.ctx.PSSetShaderResources(0, Some(&comp_srvs));
            self.ctx.PSSetSamplers(0, Some(&comp_samps));
            // Pass 1 (`0x1402946F4`): BG (0x10) / Terrain (0x80), Ref=0x00 NOT_EQUAL, clear upper nibble
            self.ctx.OMSetDepthStencilState(&self.ds_composite_bg, 0x00);
            self.ctx.Draw(3, 0);
            // Pass 2 (`0x140294766`): Chara/Model (0x20), Ref=0x20 EQUAL, clear upper nibble
            self.ctx
                .OMSetDepthStencilState(&self.ds_composite_chara, 0x20);
            self.ctx.Draw(3, 0);
        }

        // View 30 Pass 6/7/8 VFX buckets (before SSR / Water)
        for bucket in [
            ApricotRenderBucket::Pass6PostComposite,
            ApricotRenderBucket::Pass7SkyLayer,
            ApricotRenderBucket::Pass8PreWater,
        ] {
            self.dispatch_vfx_bucket(
                camera,
                frustum,
                view,
                proj,
                w,
                h,
                use_hiz,
                eval_env,
                level_scale,
                elapsed_sec,
                options,
                bucket,
                false,
            )?;
        }

        // 7a / Pass 9. HALF-RES HI-Z + GENERAL SSR + WATER SSR
        let has_water = self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
            "water",
        );
        let ssr_active = options.ssr_quality != SsrQuality::Off && options.debug_mode == 1;
        if ssr_active {
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
            }
            self.ssr
                .dispatch_hiz(&self.ctx, &self.targets.depth_copy_srv, &self.point_clamp);
            self.ssr.render_general_ssr(
                &self.ctx,
                w,
                h,
                &self.native.comp_layout,
                &self.native.comp_vb,
                &self.cb_camera,
                &self.spm_srv,
                &self.targets.gbuf_srv,
                &self.targets.hdr_copy_srv,
                &self.targets.hdr_rtv,
                &self.point_clamp,
                &self.linear_clamp,
                &self.rs_cull_back,
                &self.bs_opaque,
                &self.bs_ssr_merge,
            )?;

            if has_water {
                unsafe {
                    self.ctx
                        .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
                }
                self.bind_dummy_vbs();
                let batches = &self.batches;
                let hiz_occ = &self.hiz;
                let active_indices = &mut self.active_indices_scratch;
                let rs_back = &self.rs_cull_back;
                let rs_none = &self.rs_cull_none;
                self.ssr.render_water_ssr(
                    &self.ctx,
                    options.ssr_quality,
                    w,
                    h,
                    &self.native.comp_layout,
                    &self.native.comp_vb,
                    &self.cb_camera,
                    &self.targets.view_pos_srv,
                    &self.targets.hdr_copy_srv,
                    &self.point_clamp,
                    &self.linear_clamp,
                    &self.rs_cull_back,
                    &self.bs_opaque,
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
            unsafe {
                self.ctx.RSSetViewports(Some(&[full_vp]));
            }
        }

        self.dispatch_vfx_bucket(
            camera,
            frustum,
            view,
            proj,
            w,
            h,
            use_hiz,
            eval_env,
            level_scale,
            elapsed_sec,
            options,
            ApricotRenderBucket::Pass9PostSsr,
            false,
        )?;

        // 7b. WATER CAUSTICS + WATER PASS (PASS_WATER outputs sqrt-HDR after internal refraction -> bs_opaque)
        if has_water {
            unbind_ps_srvs(&self.ctx);
            let water_bytes =
                pack_water_parameter_dynamic(w, h, elapsed_sec, ssr_active, eval_env, level_scale);
            update_dynamic_buffer(&self.ctx, &self.cb_water, &water_bytes)?;
            if options.debug_mode == 1 {
                self.bind_dummy_vbs();
                let batches = &self.batches;
                let hiz_occ = &self.hiz;
                let active_indices = &mut self.active_indices_scratch;
                self.last_draw_calls += self.water_caustics.render(
                    &self.ctx,
                    w,
                    h,
                    &self.native.comp_layout,
                    &self.native.comp_vb,
                    &self.cb_camera,
                    &self.cb_water,
                    &self.targets.depth_copy_srv,
                    &self.targets.view_pos_srv,
                    &self.targets.gbuf_srv[0],
                    &self.sys_tex.caustics_3d,
                    &self.targets.hdr_rtv,
                    &self.point_clamp,
                    &self.linear_clamp,
                    &self.linear_wrap,
                    &self.rs_cull_back,
                    &self.rs_cull_none,
                    &self.bs_opaque,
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
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
                self.ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.hdr_rtv.clone())]),
                    Some(&self.targets.depth_dsv),
                );
                self.ctx
                    .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_water_surface, 0x40);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.last_draw_calls += self.draw_water_batches(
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
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.depth_copy_tex, &self.targets.depth_tex);
            }
        }

        // Pass 10a. RETAIL `Fog_GU.shcd` (before Forward Transparent / Main VFX)
        if eval_env.fog_enabled && options.debug_mode == 1 {
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
            }
            self.post.run_fog_pass(
                &self.ctx,
                &self.targets.hdr_rtv,
                &self.targets.hdr_copy_srv,
                &self.targets.depth_copy_srv,
                &self.linear_clamp,
                &self.point_clamp,
                &self.rs_cull_none,
                eval_env,
                camera.pos,
                view,
                proj,
                camera.near,
                camera.far,
                options.is_indoor,
            )?;
        }

        if options.enable_dof && (options.debug_mode == 1 || options.debug_mode == 7) {
            self.post.update_dof_coc_lut(
                &self.ctx,
                &self.rs_cull_none,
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
            unsafe {
                self.ctx.RSSetViewports(Some(&[full_vp]));
            }
        }

        if options.enable_dof
            || (options.enable_vfx
                && (self.vfx.has_bucket(ApricotRenderBucket::Pass10PostFog)
                    || self.vfx.has_bucket(ApricotRenderBucket::Pass11MainVfx)))
        {
            unsafe {
                self.ctx
                    .ClearRenderTargetView(self.vfx.dof_mask_rtv(), &[0.0; 4]);
            }
        }

        self.dispatch_vfx_bucket(
            camera,
            frustum,
            view,
            proj,
            w,
            h,
            use_hiz,
            eval_env,
            level_scale,
            elapsed_sec,
            options,
            ApricotRenderBucket::Pass10PostFog,
            true,
        )?;

        // 7c. FORWARD TRANSPARENT PASS
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.show_furniture,
            "transparent",
        ) {
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.hdr_rtv.clone())]),
                    Some(&self.targets.depth_dsv),
                );
                self.ctx
                    .OMSetBlendState(&self.bs_alpha_hdr, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_depth_read_only, 0);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            self.last_draw_calls += self.draw_material_batches(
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
        }

        // 7d. ADDITIVE LIGHTSHAFT PASS (window sunbeams -> HDR)
        if options.enable_lightshafts
            && eval_env.is_day
            && self.has_visible_forward_batches(
                frustum,
                camera.pos,
                use_hiz,
                options.show_furniture,
                "lightshaft",
            )
        {
            unbind_ps_srvs(&self.ctx);
            unsafe {
                self.ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.hdr_rtv.clone())]),
                    Some(&self.targets.depth_dsv),
                );
                self.ctx
                    .OMSetBlendState(&self.bs_additive_hdr, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_depth_read_only, 0);
                self.ctx.RSSetState(&self.rs_cull_none);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            self.bind_dummy_vbs();
            let shaft_gain = 0.06 + 0.34 * eval_env.daylight_factor;
            self.last_draw_calls += self.draw_lightshaft_batches(
                frustum,
                camera.pos,
                use_hiz,
                eval_env,
                shaft_gain,
                elapsed_sec,
                options.show_furniture,
            )?;
        }

        // 7e. View 30 Pass 11 .AVFX FURNITURE PARTICLE BILLBOARDS / RIBBONS / MODELS
        self.dispatch_vfx_bucket(
            camera,
            frustum,
            view,
            proj,
            w,
            h,
            use_hiz,
            eval_env,
            level_scale,
            elapsed_sec,
            options,
            ApricotRenderBucket::Pass11MainVfx,
            true,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub(super) fn render_post_or_debug(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        view: Mat4,
        proj: Mat4,
        cam_vel_mat: Mat4,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        elapsed_sec: f32,
        vp: &D3D11_VIEWPORT,
        dt_sec: f32,
        w: f32,
        h: f32,
        options: RenderOptions,
    ) -> Result<()> {
        unbind_ps_srvs(&self.ctx);
        if options.debug_mode == 1 || options.debug_mode == 7 {
            let prev_proj_inv = self.prev_proj.unwrap_or(proj).inverse();
            self.post.execute_pre_tonemap(
                &self.ctx,
                &self.targets.hdr_rtv,
                &self.targets.hdr_srv,
                &self.targets.view_pos_srv,
                &self.targets.depth_copy_srv,
                &self.targets.depth_prev_srv,
                self.gtao.velocity_srv(),
                self.vfx.dof_mask_srv(),
                &self.linear_clamp,
                &self.point_clamp,
                &self.rs_cull_none,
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
            let post_a_rtv = self.post.post_a_rtv().clone();
            self.dispatch_vfx_post_bucket(
                camera,
                frustum,
                view,
                proj,
                vp,
                w,
                h,
                use_hiz,
                eval_env,
                level_scale,
                elapsed_sec,
                options,
                ApricotRenderBucket::Pass13PostTonemap,
                post_a_rtv,
                true,
            )?;
            let out_slot = self.post.execute_post_tonemap(
                &self.ctx,
                &self.targets.depth_copy_srv,
                &self.targets.depth_prev_srv,
                self.gtao.velocity_srv(),
                &self.linear_clamp,
                &self.point_clamp,
                &self.rs_cull_none,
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
            let overlay_rtv = self.post.slot_rtv(out_slot).clone();
            self.dispatch_vfx_post_bucket(
                camera,
                frustum,
                view,
                proj,
                vp,
                w,
                h,
                use_hiz,
                eval_env,
                level_scale,
                elapsed_sec,
                options,
                ApricotRenderBucket::Pass15Overlay,
                overlay_rtv,
                false,
            )?;
            self.post.execute_tone_adjust(
                &self.ctx,
                out_slot,
                &self.targets.present_rtv,
                &self.linear_clamp,
                &self.rs_cull_none,
                options.gamma,
                options.output_lut_mode,
                options.output_lut_strength,
            )?;
        } else {
            let present_param = PresentParam {
                mode: options.debug_mode,
                exposure: options.exposure,
                width: w,
                height: h,
            };
            update_dynamic_buffer(&self.ctx, &self.cb_present, bytemuck::bytes_of(&present_param))?;

            unsafe {
                self.ctx.RSSetViewports(Some(&[*vp]));
                self.ctx
                    .OMSetRenderTargets(Some(&[Some(self.targets.present_rtv.clone())]), None);
                self.ctx
                    .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
                self.ctx.RSSetState(&self.rs_cull_none);
                self.ctx.IASetInputLayout(None);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                self.ctx.VSSetShader(&self.shaders.present_vs, None);
                self.ctx.PSSetShader(&self.shaders.present_ps, None);
                self.ctx
                    .PSSetConstantBuffers(0, Some(&[Some(self.cb_present.clone())]));
                self.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.targets.hdr_srv.clone()),
                        Some(self.targets.gbuf_srv[0].clone()),
                        Some(self.targets.gbuf_srv[1].clone()),
                        Some(self.targets.gbuf_srv[2].clone()),
                        Some(self.targets.light_diff_srv.clone()),
                        Some(self.targets.depth_copy_srv.clone()),
                        Some(active_occlusion_srv.clone()),
                        Some(self.targets.shadow_mask_srv.clone()),
                    ]),
                );
                self.ctx.Draw(3, 0);
            }
        }
        unbind_ps_srvs(&self.ctx);
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx
                .CopyResource(&self.targets.depth_prev_tex, &self.targets.depth_copy_tex);
        }
        self.post.mark_depth_prev_valid();
        Ok(())
    }

    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn save_png(&self, out_path: &Path) -> Result<()> {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let src_tex: ID3D11Texture2D = if let Some(t) = &self.targets.present_tex {
            t.clone()
        } else if let Some(sc) = &self.swap_chain {
            unsafe { sc.GetBuffer(0)? }
        } else {
            return Err(anyhow!("No present texture available for readback"));
        };

        let w = self.targets.width as usize;
        let h = self.targets.height as usize;
        let mut rgba = vec![0u8; w * h * 4];

        unsafe {
            self.ctx
                .CopyResource(&self.targets.staging_readback, &src_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(
                &self.targets.staging_readback,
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
            self.ctx.Unmap(&self.targets.staging_readback, 0);
        }

        let file = File::create(out_path)?;
        let bw = BufWriter::new(file);
        let mut encoder = png::Encoder::new(bw, self.targets.width, self.targets.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgba)?;
        Ok(())
    }
}
