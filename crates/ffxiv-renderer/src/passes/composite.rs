use anyhow::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{D3D11_VIEWPORT, ID3D11ShaderResourceView};

use super::Renderer;
use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::batches::{WaterCausticsDrawArgs, draw_water_caustics_geometry};
use crate::renderer::camera::pack_common_parameter_scaled;
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::pack_ambient_param_array_multi;
use crate::renderer::posteffect::FogPassFrame;
use crate::renderer::profiler::ProfilePass;
use crate::renderer::ssr::GeneralSsrFrame;
use crate::renderer::types::{GlareQuality, SsrQuality};
use crate::renderer::water_caustics::CausticsFrame;

impl Renderer {
    pub(super) fn render_bg_composite_pass(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            view,
            eval_env,
            level_scale,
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
            options.atmosphere.eorzea_hour,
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
            self.gpu.ctx.IASetInputLayout(&self.native.comp.layout);
            let comp_stride = 16u32;
            let comp_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.meshes.comp_vb.clone())),
                Some(&comp_stride),
                Some(&comp_off),
            );
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.native.comp.vs, None);
            self.gpu.ctx.PSSetShader(&self.native.comp.ps, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                    Some(self.scratch.cb_ambient_array.clone()),
                    Some(self.states.cb_bg_ambient.clone()),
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
        }
        if self.scene_gpu.has_chara_stencil && self.scene_gpu.characters.is_some() {
            self.scratch.last_draw_calls +=
                self.render_character_composite_passes(frame, active_occlusion_srv)?;
        }
        self.profile_end(ProfilePass::Composite);
        Ok(())
    }

    pub(super) fn render_pre_water_vfx_and_glare(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let options = frame.options;

        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass6PostComposite, false)?;
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass7SkyLayer, false)?;
        self.profile_end(ProfilePass::VfxForward);
        let effective_glare = if options.postfx.enable_bloom {
            options.postfx.glare_quality
        } else {
            GlareQuality::Off
        };
        let glare_active = effective_glare != GlareQuality::Off;

        self.profile_begin(ProfilePass::GlareCapture);
        if matches!(options.scene.debug_mode, 1 | 7)
            && (glare_active || options.postfx.enable_godrays)
        {
            self.capture_pass7_glare(frame)?;
        }
        self.profile_end(ProfilePass::GlareCapture);
        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass8PreWater, false)?;
        self.profile_end(ProfilePass::VfxForward);
        Ok(())
    }

    pub(super) fn render_ssr_and_water_ssr(
        &mut self,
        frame: &FrameInputs<'_>,
        has_water: bool,
    ) -> Result<bool> {
        let w = frame.w;
        let h = frame.h;
        let options = frame.options;

        // 7a / Pass 9. HALF-RES HI-Z + GENERAL SSR + WATER SSR
        self.profile_begin(ProfilePass::Ssr);
        let ssr_active =
            options.postfx.ssr_quality != SsrQuality::Off && options.scene.debug_mode == 1;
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
                GeneralSsrFrame {
                    full_w: w,
                    full_h: h,
                    comp_layout: &self.native.comp.layout,
                    comp_vb: &self.native.meshes.comp_vb,
                    cb_camera: &self.scratch.cb_camera,
                    spm_srv: &self.states.spm_srv,
                    gbuf_srv: &self.gpu.targets.gbuf_srv,
                    hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
                    hdr_rtv: &self.gpu.targets.hdr_rtv,
                    point_clamp: &self.states.point_clamp,
                    linear_clamp: &self.states.linear_clamp,
                    rs_cull_back: &self.states.raster.cull_back,
                    bs_opaque: &self.states.bs_opaque,
                    bs_ssr_merge: &self.states.bs_ssr_merge,
                },
            )?;

            if has_water {
                self.render_water_ssr_pass(frame)?;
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
        Ok(ssr_active)
    }

    pub(super) fn render_water_surface_and_caustics(
        &mut self,
        frame: &FrameInputs<'_>,
        has_water: bool,
        ssr_active: bool,
    ) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            eval_env,
            w,
            h,
            options,
            ..
        } = *frame;

        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(frame, ApricotRenderBucket::Pass9PostSsr, false)?;
        self.profile_end(ProfilePass::VfxForward);

        // 7b. WATER CAUSTICS + WATER PASS (PASS_WATER outputs sqrt-HDR after internal refraction -> bs_opaque)
        self.profile_begin(ProfilePass::Water);
        if has_water {
            self.update_water_frame_cbs(frame, ssr_active)?;
            if options.scene.debug_mode == 1 {
                self.bind_dummy_vbs();
                let batches = &self.scene_gpu.batches;
                let hiz_occ = &self.scene_gpu.hiz;
                let active_indices = &mut self.scratch.active_indices_scratch;
                self.scratch.last_draw_calls += self.water_caustics.render(
                    &self.gpu.ctx,
                    CausticsFrame {
                        full_w: w,
                        full_h: h,
                        comp_layout: &self.native.comp.layout,
                        comp_vb: &self.native.meshes.comp_vb,
                        cb_camera: &self.scratch.cb_camera,
                        cb_water: &self.scratch.cb_water,
                        depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                        view_pos_srv: &self.gpu.targets.view_pos_srv,
                        gbuf0_srv: &self.gpu.targets.gbuf_srv[0],
                        caustics_3d_srv: &self.states.sys_tex.caustics_3d,
                        hdr_rtv: &self.gpu.targets.hdr_rtv,
                        point_clamp: &self.states.point_clamp,
                        linear_clamp: &self.states.linear_clamp,
                        linear_wrap: &self.states.linear_wrap,
                        rs_cull_back: &self.states.raster.cull_back,
                        rs_cull_none: &self.states.raster.cull_none,
                        bs_opaque: &self.states.bs_opaque,
                    },
                    |ctx, cb_inst, cb_mat| {
                        draw_water_caustics_geometry(&mut WaterCausticsDrawArgs {
                            ctx,
                            cb_inst,
                            cb_mat,
                            batches,
                            hiz: hiz_occ,
                            active_indices,
                            frustum,
                            cam_pos: camera.pos,
                            use_hiz,
                            view,
                            show_furniture: options.scene.show_furniture,
                        })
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
            self.scratch.last_draw_calls += self.draw_water_batches(frame, ssr_active)?;
        }

        if has_water
            && ((eval_env.fog_enabled && options.scene.debug_mode == 1) || options.scene.enable_vfx)
        {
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
        Ok(())
    }

    pub(super) fn render_fog_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            view,
            proj,
            eval_env,
            options,
            ..
        } = *frame;

        // Pass 10a. RETAIL `Fog_GU.shcd` (before Forward Transparent / Main VFX)
        self.profile_begin(ProfilePass::Fog);
        if eval_env.fog_enabled && options.scene.debug_mode == 1 {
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
                FogPassFrame {
                    hdr_rtv: &self.gpu.targets.hdr_rtv,
                    hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
                    depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                    linear_clamp: &self.states.linear_clamp,
                    point_clamp: &self.states.point_clamp,
                    rs_cull_none: &self.states.raster.cull_none,
                    env: eval_env,
                    cam_pos: camera.pos,
                    view,
                    proj,
                    cam_near: camera.near,
                    cam_far: camera.far,
                    is_indoor: options.atmosphere.is_indoor,
                },
            )?;
        }
        self.profile_end(ProfilePass::Fog);
        Ok(())
    }
}
