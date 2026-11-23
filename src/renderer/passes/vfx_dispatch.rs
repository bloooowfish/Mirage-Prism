use super::*;

impl Renderer {
    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: pass inputs are shared with legacy scheduling"
    )]
    pub(in crate::renderer) fn dispatch_vfx_to_target(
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
            // SAFETY: Both textures have matching frame-target descriptors and have been unbound before the copy.
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx
                    .CopyResource(&self.targets.hdr_copy_tex, &self.targets.hdr_tex);
            }
        }
        let dsv: Option<&ID3D11DepthStencilView> = bind_depth.then_some(&self.targets.depth_dsv);
        // SAFETY: The local viewport and live frame render/depth views outlive all immediate-context binds.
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
        let ambient_lin = if self.env.is_indoor_housing && eval_env.extra_ambient_intensity > 1e-4 {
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
            // SAFETY: Null render targets only clear bindings on the retained immediate context.
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: pass inputs are shared with legacy scheduling"
    )]
    pub(in crate::renderer) fn dispatch_vfx_bucket(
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

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: pass inputs are shared with legacy scheduling"
    )]
    pub(in crate::renderer) fn dispatch_vfx_post_bucket(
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
}
