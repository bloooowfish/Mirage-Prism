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
    pub(crate) fn capture_pass7_glare(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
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
                enable_taa: frame.options.postfx.enable_taa,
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

        if !options.scene.enable_vfx || !self.vfx.has_bucket(bucket) {
            return Ok(());
        }
        let hiz_opt = if use_hiz {
            Some(&self.scene_gpu.hiz)
        } else {
            None
        };
        unbind_ps_srvs(&self.gpu.ctx);
        if !options.scene.legacy_vfx_hlsl
            && self.vfx.bucket_has_visible_hdr_copy(
                bucket,
                camera.pos,
                frustum,
                hiz_opt,
                options.scene.show_furniture,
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
        let amb_scale_sq = eval_env.ambient_scale.powi(2) * env_level;
        let ambient_lin = [
            (eval_env.amb_sh_r[3].max(0.0) * amb_scale_sq).max(0.04),
            (eval_env.amb_sh_g[3].max(0.0) * amb_scale_sq).max(0.04),
            (eval_env.amb_sh_b[3].max(0.0) * amb_scale_sq).max(0.04),
        ];
        let dir_col_lin = eval_env.dir_light_color_sq;
        let dir_toward_surface = -eval_env.sun_dir;
        let hdr_scale = self.post.current_hdr_scale();
        let dof_lut_override = options
            .postfx
            .enable_dof
            .then(|| self.post.dof_coc_lut_srv())
            .flatten()
            .map(|srv| (srv, camera.near, 1.0 / DOF_COC_LUT_RANGE));
        use crate::renderer::vfx::VfxRenderFrame;
        self.scratch.last_draw_calls += self.vfx.render(&VfxRenderFrame {
            device: &self.gpu.device,
            ctx: &self.gpu.ctx,
            camera_pos: camera.pos,
            inv_view: view.inverse(),
            vp_mat: proj * view,
            proj,
            frustum,
            hiz: hiz_opt,
            cam_near: camera.near,
            cam_far: camera.far,
            width: w,
            height: h,
            depth_copy_srv: &self.gpu.targets.depth_copy_srv,
            hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
            reflection_cube_srv: &self.scene_gpu.reflection_cube_srv,
            adapted_lum_srv: self
                .post
                .current_adapted_lum_srv(options.postfx.enable_auto_exposure),
            scene_lights: &self.scene_gpu.scene_lights,
            ambient_lin,
            dir_toward_surface,
            dir_col_lin,
            hdr_scale,
            tm_blend,
            level_scale,
            ds_read_only: &self.states.ds_depth_read_only,
            ds_disabled: &self.states.ds_disabled,
            rs_cull_back: &self.states.raster.cull_back,
            rs_cull_front: &self.states.raster.cull_front,
            rs_cull_none: &self.states.raster.cull_none,
            point_clamp: &self.states.point_clamp,
            linear_clamp: &self.states.linear_clamp,
            elapsed_sec,
            show_furniture: options.scene.show_furniture,
            legacy_vfx_hlsl: options.scene.legacy_vfx_hlsl,
            bucket_filter: Some(bucket),
            dof_lut_override,
        })?;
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

    pub(crate) fn dispatch_vfx_bucket(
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

    pub(crate) fn dispatch_vfx_post_bucket(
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
                bind_dof_mask: frame.options.postfx.enable_dof,
                tm_blend: 0.0,
                unbind_after: true,
                set_viewport: true,
            },
        )
    }
}
