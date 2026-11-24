use super::*;

struct VfxTarget {
    bucket: ApricotRenderBucket,
    target_rtv: ID3D11RenderTargetView,
    bind_depth: bool,
    bind_dof_mask: bool,
    tm_blend: f32,
    unbind_after: bool,
    set_viewport: bool,
}

impl Renderer {
    pub(in crate::renderer) fn capture_pass7_glare(
        &mut self,
        frame: &FrameInputs<'_>,
    ) -> Result<()> {
        use crate::renderer::posteffect::GlareSourceFrame;
        self.post.capture_glare_source(
            &self.gpu.ctx,
            GlareSourceFrame {
                hdr_srv: &self.gpu.targets.hdr_srv,
                view_pos_srv: &self.gpu.targets.view_pos_srv,
                depth_prev_srv: &self.gpu.targets.depth_prev_srv,
                velocity_srv: self.gtao.velocity_srv(),
                linear_clamp: &self.states.linear_clamp,
                point_clamp: &self.states.point_clamp,
                rs_cull_none: &self.states.raster.cull_none,
                prev_proj_inv: self.history.prev_proj.unwrap_or(frame.proj).inverse(),
                enable_taa: frame.options.enable_taa,
            },
        )
    }

    fn dispatch_vfx_to_target(&mut self, frame: &FrameInputs<'_>, target: VfxTarget) -> Result<()> {
        let FrameInputs {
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
            ..
        } = *frame;
        let VfxTarget {
            bucket,
            target_rtv,
            bind_depth,
            bind_dof_mask,
            tm_blend,
            unbind_after,
            set_viewport,
        } = target;
        let vp = set_viewport.then_some(frame.vp);

        if !options.enable_vfx || !self.vfx.has_bucket(bucket) {
            return Ok(());
        }
        let hiz_opt = if use_hiz {
            Some(&self.scene_gpu.hiz)
        } else {
            None
        };
        unbind_ps_srvs(&self.gpu.ctx);
        if !options.legacy_vfx_hlsl
            && self.vfx.bucket_has_visible_hdr_copy(
                bucket,
                camera.pos,
                frustum,
                hiz_opt,
                options.show_furniture,
                level_scale,
            )
        {
            // SAFETY: The matching full-resolution HDR copy is distinct from the HDR color target;
            // output and PS input bindings are removed before copying.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
                self.gpu
                    .ctx
                    .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
            }
        }
        let dsv: Option<&ID3D11DepthStencilView> =
            bind_depth.then_some(&self.gpu.targets.depth_dsv);
        // SAFETY: The optional DoF color target and optional frame DSV match the bucket target
        // dimensions. The viewport and local RTV array live through their respective bind calls.
        unsafe {
            if let Some(v) = vp {
                self.gpu.ctx.RSSetViewports(Some(&[*v]));
            }
            if bind_dof_mask {
                let rtvs = [Some(target_rtv), Some(self.vfx.dof_mask_rtv().clone())];
                self.gpu.ctx.OMSetRenderTargets(Some(&rtvs), dsv);
            } else {
                self.gpu
                    .ctx
                    .OMSetRenderTargets(Some(&[Some(target_rtv)]), dsv);
            }
        }
        let env_level = 0.1 + 0.9 * level_scale;
        let ambient_lin =
            if self.scene_gpu.env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4 {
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
        let dir_col_lin = if self.scene_gpu.territory_id != 0 {
            [0.12, 0.12, 0.12]
        } else {
            eval_env.dir_light_color_sq
        };
        let dir_toward_surface = -eval_env.sun_dir;
        let hdr_scale = self.post.current_hdr_scale();
        let dof_lut_override = options
            .enable_dof
            .then(|| self.post.dof_coc_lut_srv())
            .flatten()
            .map(|srv| (srv, camera.near, 1.0 / DOF_COC_LUT_RANGE));
        self.scratch.last_draw_calls += self.vfx.render(
            &self.gpu.device,
            &self.gpu.ctx,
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
            &self.gpu.targets.depth_copy_srv,
            &self.gpu.targets.hdr_copy_srv,
            &self.scene_gpu.reflection_cube_srv,
            self.post
                .current_adapted_lum_srv(options.enable_auto_exposure),
            &self.scene_gpu.scene_lights,
            ambient_lin,
            dir_toward_surface,
            dir_col_lin,
            hdr_scale,
            tm_blend,
            level_scale,
            &self.states.ds_depth_read_only,
            &self.states.ds_disabled,
            &self.states.raster.cull_back,
            &self.states.raster.cull_front,
            &self.states.raster.cull_none,
            &self.states.point_clamp,
            &self.states.linear_clamp,
            elapsed_sec,
            options.show_furniture,
            options.legacy_vfx_hlsl,
            Some(bucket),
            dof_lut_override,
        )?;
        if unbind_after {
            unbind_ps_srvs(&self.gpu.ctx);
            // SAFETY: The requested post-bucket unbind detaches its writable target so later passes can
            // sample it.
            unsafe {
                self.gpu.ctx.OMSetRenderTargets(None, None);
            }
        }
        Ok(())
    }

    pub(in crate::renderer) fn dispatch_vfx_bucket(
        &mut self,
        frame: &FrameInputs<'_>,
        bucket: ApricotRenderBucket,
        bind_dof_mask: bool,
    ) -> Result<()> {
        let FrameInputs { eval_env, .. } = *frame;

        let hdr_rtv = self.gpu.targets.hdr_rtv.clone();
        self.dispatch_vfx_to_target(
            frame,
            VfxTarget {
                bucket,
                target_rtv: hdr_rtv,
                bind_depth: true,
                bind_dof_mask,
                tm_blend: eval_env.tonemap_blend,
                unbind_after: false,
                set_viewport: false,
            },
        )
    }

    pub(in crate::renderer) fn dispatch_vfx_post_bucket(
        &mut self,
        frame: &FrameInputs<'_>,
        bucket: ApricotRenderBucket,
        target_rtv: ID3D11RenderTargetView,
        bind_depth: bool,
    ) -> Result<()> {
        self.dispatch_vfx_to_target(
            frame,
            VfxTarget {
                bucket,
                target_rtv,
                bind_depth,
                bind_dof_mask: frame.options.enable_dof,
                tm_blend: 0.0,
                unbind_after: true,
                set_viewport: true,
            },
        )
    }
}
