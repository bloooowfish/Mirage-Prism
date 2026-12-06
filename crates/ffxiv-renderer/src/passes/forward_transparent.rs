use anyhow::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{D3D11_VIEWPORT, ID3D11ShaderResourceView};

use super::Renderer;
use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::d3d_helpers::unbind_ps_srvs;
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::posteffect::{
    DofCocLutParams, PostTonemapFrame, PreTonemapFrame, ToneAdjustFrame,
};
use crate::renderer::profiler::ProfilePass;
use crate::renderer::types::GlareQuality;

impl Renderer {
    fn render_post_fog_vfx_and_dof_lut(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            w,
            h,
            options,
            ..
        } = *frame;

        self.profile_begin(ProfilePass::VfxForward);
        if options.postfx.enable_dof
            && (options.scene.debug_mode == 1 || options.scene.debug_mode == 7)
            && self.post.update_dof_coc_lut(
                &self.gpu.ctx,
                &self.states.raster.cull_none,
                DofCocLutParams {
                    cam_near: camera.near,
                    cam_far: camera.far,
                    focus_dist: options.postfx.dof_focus_dist,
                    aperture_fstop: options.postfx.dof_aperture,
                },
            )?
        {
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

        if options.postfx.enable_dof {
            self.vfx.ensure_dof_mask()?;
            if let Some(dof_mask_rtv) = self.vfx.dof_mask_rtv() {
                // SAFETY: The VFX pipeline retains the frame-sized DoF mask and the clear provides
                // all four color components.
                unsafe {
                    self.gpu.ctx.ClearRenderTargetView(dof_mask_rtv, &[0.0; 4]);
                }
            }
        }

        self.dispatch_vfx_bucket(
            frame,
            ApricotRenderBucket::Pass10PostFog,
            options.postfx.enable_dof,
        )?;
        self.profile_end(ProfilePass::VfxForward);
        Ok(())
    }

    fn render_transparent_and_lightshafts(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            eval_env,
            elapsed_sec,
            options,
            ..
        } = *frame;

        // 7c. FORWARD TRANSPARENT PASS
        self.profile_begin(ProfilePass::Transparent);
        self.scratch.transparent_draws = 0;
        if self.has_visible_forward_batches(
            frustum,
            camera.pos,
            use_hiz,
            options.scene.show_furniture,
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
            self.scratch.transparent_draws = self.draw_transparent_batches(frame)?;
            self.scratch.last_draw_calls += self.scratch.transparent_draws;
        }
        let chara_glass_draws = self.render_character_glass_pass(frame)?;
        self.scratch.transparent_draws += chara_glass_draws;
        self.scratch.last_draw_calls += chara_glass_draws;
        if self.scratch.transparent_draws > 0 {
            self.scratch.hdr_copy_dirty = true;
        }
        self.profile_end(ProfilePass::Transparent);

        // 7d. ADDITIVE LIGHTSHAFT PASS (window sunbeams -> HDR)
        self.profile_begin(ProfilePass::Lightshaft);
        if options.scene.enable_lightshafts
            && self.has_visible_forward_batches(
                frustum,
                camera.pos,
                use_hiz,
                options.scene.show_furniture,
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
            let shaft_draws = self.draw_lightshaft_batches(
                frustum,
                camera.pos,
                use_hiz,
                eval_env,
                elapsed_sec,
                options.scene.show_furniture,
            )?;
            self.scratch.last_draw_calls += shaft_draws;
            if shaft_draws > 0 {
                self.scratch.hdr_copy_dirty = true;
            }
        }
        self.profile_end(ProfilePass::Lightshaft);
        Ok(())
    }

    pub(crate) fn render_composite_and_forward(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        has_water: bool,
    ) -> Result<()> {
        self.render_bg_composite_pass(frame, active_occlusion_srv)?;
        self.render_pre_water_vfx_and_glare(frame)?;
        let ssr_active = self.render_ssr_and_water_ssr(frame, has_water)?;
        self.render_water_surface_and_caustics(frame, has_water, ssr_active)?;
        self.render_fog_pass(frame)?;
        self.render_post_fog_vfx_and_dof_lut(frame)?;
        self.render_transparent_and_lightshafts(frame)?;

        // 7e. View 30 Pass 11 .AVFX FURNITURE PARTICLE BILLBOARDS / RIBBONS / MODELS
        self.profile_begin(ProfilePass::VfxForward);
        self.dispatch_vfx_bucket(
            frame,
            ApricotRenderBucket::Pass11MainVfx,
            frame.options.postfx.enable_dof,
        )?;
        self.profile_end(ProfilePass::VfxForward);

        // 7f. Outdoor weather precipitation (rain / snow) -> HDR
        self.scratch.last_draw_calls += self.render_precipitation_pass(frame)?;
        Ok(())
    }

    fn render_post_tonemap_pipeline(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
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

        self.profile_begin(ProfilePass::PostPreTonemap);
        let prev_proj_inv = self.history.prev_proj.unwrap_or(proj).inverse();
        let effective_glare = if options.postfx.enable_bloom {
            options.postfx.glare_quality
        } else {
            GlareQuality::Off
        };
        self.post.execute_pre_tonemap(
            &self.gpu.ctx,
            PreTonemapFrame {
                hdr_rtv: &self.gpu.targets.hdr_rtv,
                hdr_srv: &self.gpu.targets.hdr_srv,
                view_pos_srv: &self.gpu.targets.view_pos_srv,
                depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                depth_prev_srv: &self.gpu.targets.depth_prev_srv,
                velocity_srv: self.gtao.velocity_srv(),
                dof_mask_srv: self.vfx.dof_mask_srv(),
                linear_clamp: &self.states.linear_clamp,
                point_clamp: &self.states.point_clamp,
                rs_cull_none: &self.states.raster.cull_none,
                env: eval_env,
                view,
                proj,
                prev_proj_inv,
                cam_near: camera.near,
                cam_far: camera.far,
                exposure: options.postfx.exposure,
                dt_sec,
                enable_auto_exposure: options.postfx.enable_auto_exposure,
                enable_dof: options.postfx.enable_dof,
                dof_focus_dist: options.postfx.dof_focus_dist,
                dof_aperture: options.postfx.dof_aperture,
                glare_quality: effective_glare,
                enable_godrays: options.postfx.enable_godrays,
                enable_taa: options.postfx.enable_taa,
            },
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
            PostTonemapFrame {
                depth_copy_srv: &self.gpu.targets.depth_copy_srv,
                depth_prev_srv: &self.gpu.targets.depth_prev_srv,
                velocity_srv: self.gtao.velocity_srv(),
                linear_clamp: &self.states.linear_clamp,
                point_clamp: &self.states.point_clamp,
                rs_cull_none: &self.states.raster.cull_none,
                env: eval_env,
                cam_vel_mat,
                soft_focus: options.postfx.soft_focus,
                chromatic_aberration: options.postfx.chromatic_aberration,
                enable_taa: options.postfx.enable_taa,
                enable_fxaa: options.postfx.enable_fxaa,
                enable_vignette: options.postfx.enable_vignette,
                enable_motion_blur: options.postfx.enable_motion_blur,
                motion_blur_strength: options.postfx.motion_blur_strength,
                has_overlay_vfx: options.scene.enable_vfx
                    && self.vfx.has_bucket(ApricotRenderBucket::Pass15Overlay),
            },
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
            ToneAdjustFrame {
                input_slot: out_slot,
                present_rtv: &self.gpu.targets.present_rtv,
                linear_clamp: &self.states.linear_clamp,
                rs_cull_none: &self.states.raster.cull_none,
                gamma: options.postfx.gamma,
                lut_mode: options.postfx.output_lut_mode,
                lut_strength: options.postfx.output_lut_strength,
            },
        )?;
        Ok(())
    }

    pub(crate) fn render_post_or_debug(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        unbind_ps_srvs(&self.gpu.ctx);
        if frame.options.scene.debug_mode == 1 || frame.options.scene.debug_mode == 7 {
            self.render_post_tonemap_pipeline(frame)?;
        } else {
            self.profile_begin(ProfilePass::ToneAdjust);
            self.render_debug_present(frame, active_occlusion_srv)?;
        }
        unbind_ps_srvs(&self.gpu.ctx);
        // Previous-frame depth is only sampled by TAA-gated passes (TAA, glare and DoF history).
        // Instead of a full-screen copy, the next frame swaps `depth_copy` into `depth_prev` right
        // before overwriting it (`ensure_depth_copy_synced`); until then `depth_copy` keeps this
        // frame's depth for between-frame readers such as marquee visibility filtering.
        if frame.options.postfx.enable_taa {
            self.scratch.depth_prev_swap_pending = true;
            self.post.mark_depth_prev_valid();
        } else {
            self.scratch.depth_prev_swap_pending = false;
            self.post.invalidate_depth_prev();
        }
        self.profile_end(ProfilePass::ToneAdjust);
        Ok(())
    }
}
