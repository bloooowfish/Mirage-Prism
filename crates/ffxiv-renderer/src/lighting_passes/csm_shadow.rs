use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{D3D11_CLEAR_DEPTH, D3D11_VIEWPORT};

use super::csm_casters::{CascadeView, CasterLayer};
use super::csm_static::{CascadeUpdate, StaticCopy, plan_cascade_update};
use crate::renderer::culling::Frustum;
use crate::renderer::d3d_helpers::{
    create_shadow_depth_target, unbind_ps_srvs, update_dynamic_buffer,
};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::{
    DirShadowContext, compute_directional_shadow_plan, compute_shadow_matrices_from_focus,
    pack_csm_resolve_param, pack_directional_shadow_param,
};
use crate::renderer::types::DIR_SHADOW_CASCADE_COUNT;
use crate::renderer::{CachedDirShadow, CachedDirShadowCascade, Renderer};

impl Renderer {
    pub(super) fn render_directional_shadow_mask(
        &mut self,
        frame: &FrameInputs<'_>,
        key_dir: Vec3,
    ) -> Result<()> {
        let target_size = frame.options.shadow.resolution.dir_map_size();
        if self.scene_gpu.shadow_map_size != target_size {
            let (shadow_dsvs, shadow_srv) =
                create_shadow_depth_target(&self.gpu.device, target_size)?;
            self.scene_gpu.shadow_dsvs = shadow_dsvs;
            self.scene_gpu.shadow_srv = shadow_srv;
            self.scene_gpu.shadow_map_size = target_size;
            self.scene_gpu.cached_dir_shadow = None;
        }
        let (shadow_from_view, count, fade_start, fade_end) =
            self.update_dir_shadow_cascades(frame, key_dir)?;
        let resolve_bytes = pack_csm_resolve_param(
            &shadow_from_view,
            count,
            fade_start,
            fade_end,
            self.scene_gpu.shadow_map_size,
            frame.options.shadow.softness,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_csm_resolve, &resolve_bytes)?;
        let dir_shadow_bytes = pack_directional_shadow_param(shadow_from_view[0]);
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_dir_shadow,
            &dir_shadow_bytes,
        )?;

        // SAFETY: All shadow cascade DSVs are detached before binding the shadow array SRV; the
        // fullscreen triangle matches the frame RTV and DSV dimensions.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
            self.gpu.ctx.OMSetRenderTargets(
                Some(&[Some(self.gpu.targets.shadow_mask_rtv.clone())]),
                Some(&self.gpu.targets.depth_dsv),
            );
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_local_light, 0);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(None);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu
                .ctx
                .VSSetShader(&self.shaders.dir_shadow_csm_vs, None);
            self.gpu
                .ctx
                .PSSetShader(&self.shaders.dir_shadow_csm_ps, None);
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                    Some(self.scratch.cb_csm_resolve.clone()),
                ]),
            );
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.gpu.targets.depth_copy_srv.clone()),
                    Some(self.scene_gpu.shadow_srv.clone()),
                ]),
            );
            self.gpu
                .ctx
                .PSSetSamplers(0, Some(&[Some(self.states.shadow_cmp_sampler.clone())]));
            self.gpu.ctx.Draw(3, 0);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }

    fn update_dir_shadow_cascades(
        &mut self,
        frame: &FrameInputs<'_>,
        key_dir: Vec3,
    ) -> Result<([Mat4; DIR_SHADOW_CASCADE_COUNT], usize, f32, f32)> {
        let aspect = frame.w / frame.h.max(1.0);
        let plan = compute_directional_shadow_plan(&DirShadowContext {
            camera: frame.camera,
            aspect,
            key_dir,
            bounds_min: self.scene_gpu.bounds_min,
            bounds_max: self.scene_gpu.bounds_max,
            territory_id: self.scene_gpu.territory_id,
            is_indoor_housing: self.scene_gpu.env.is_indoor_housing,
            map_size: self.scene_gpu.shadow_map_size,
            max_cascades: frame.options.shadow.cascades.cascade_count(),
        });
        let show_furniture = frame.options.scene.show_furniture;
        let anim_epoch = self.scene_gpu.dir_shadow_anim_epoch;
        let static_epoch = self.scene_gpu.dir_shadow_static_epoch;
        let layered = self.dir_shadow_uses_static_layer();
        let mut next_cascades = self
            .scene_gpu
            .cached_dir_shadow
            .as_ref()
            .map_or([None; DIR_SHADOW_CASCADE_COUNT], |c| c.cascades);
        for slot in &mut next_cascades[plan.count..] {
            *slot = None;
        }

        let inv_view = frame.view.inverse();
        let tex_bias = Mat4::from_cols(
            Vec4::new(0.5, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.5, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.5, 0.5, 0.0, 1.0),
        );
        let mut shadow_from_view = [Mat4::IDENTITY; DIR_SHADOW_CASCADE_COUNT];

        for ci in 0..plan.count {
            let spec = plan.cascades[ci];
            // Same view as the cached cascade: everything but the epochs still matches.
            let same_view = next_cascades[ci].filter(|c| {
                c.show_furniture == show_furniture
                    && c.key_dir.dot(key_dir) >= 0.99999
                    && c.focus.distance(spec.focus) <= spec.cache_tol_center
                    && (c.ext - spec.ext).abs() <= spec.cache_tol_ext
            });
            let update = plan_cascade_update(
                same_view.map(|c| (c.anim_epoch, c.static_epoch)),
                anim_epoch,
                static_epoch,
                layered,
            );
            let (sv, sp) = match (update, same_view) {
                (CascadeUpdate::Reuse, Some(c)) => (c.shadow_view, c.shadow_proj),
                (CascadeUpdate::AnimatedLayer, Some(mut c)) => {
                    // Only animated casters moved: restore the static layer, redraw the rest.
                    let pass = CascadePass {
                        cascade_idx: ci,
                        shadow_view: c.shadow_view,
                        shadow_proj: c.shadow_proj,
                        show_furniture,
                    };
                    self.render_dir_shadow_animated_layer(&pass)?;
                    c.anim_epoch = anim_epoch;
                    next_cascades[ci] = Some(c);
                    (c.shadow_view, c.shadow_proj)
                }
                _ => {
                    let (sv, sp) = compute_shadow_matrices_from_focus(
                        spec.focus,
                        spec.ext,
                        spec.eye_dist,
                        spec.far_z,
                        key_dir,
                    );
                    let pass = CascadePass {
                        cascade_idx: ci,
                        shadow_view: sv,
                        shadow_proj: sp,
                        show_furniture,
                    };
                    self.render_dir_shadow_cascade(&pass, layered)?;
                    next_cascades[ci] = Some(CachedDirShadowCascade {
                        shadow_view: sv,
                        shadow_proj: sp,
                        focus: spec.focus,
                        ext: spec.ext,
                        key_dir,
                        show_furniture,
                        anim_epoch,
                        static_epoch: layered.then_some(static_epoch),
                    });
                    (sv, sp)
                }
            };
            shadow_from_view[ci] = tex_bias * sp * sv * inv_view;
        }
        self.scene_gpu.cached_dir_shadow = Some(CachedDirShadow {
            cascades: next_cascades,
        });
        Ok((shadow_from_view, plan.count, plan.fade_start, plan.fade_end))
    }

    /// Redraws every caster of one cascade. With `layered`, the static casters are drawn first
    /// and saved as the cascade's static layer before the animated casters go on top.
    fn render_dir_shadow_cascade(&mut self, pass: &CascadePass, layered: bool) -> Result<()> {
        let shadow_frustum = self.begin_dir_shadow_cascade(pass, true)?;
        let mut view = CascadeView {
            shadow_view: pass.shadow_view,
            frustum: &shadow_frustum,
            show_furniture: pass.show_furniture,
            layer: CasterLayer::All,
        };
        if layered {
            view.layer = CasterLayer::Static;
            self.submit_dir_shadow_casters(&view)?;
            self.copy_static_cascade(pass.cascade_idx, StaticCopy::Save)?;
            self.bind_dir_shadow_cascade_target(pass.cascade_idx);
            view.layer = CasterLayer::Dynamic;
        }
        self.submit_dir_shadow_casters(&view)?;
        let _ = self.draw_character_dir_shadow(pass.shadow_view, &shadow_frustum)?;
        Ok(())
    }

    /// Restores the cascade's saved static layer and redraws its animated casters and
    /// characters with the cached view.
    fn render_dir_shadow_animated_layer(&mut self, pass: &CascadePass) -> Result<()> {
        self.copy_static_cascade(pass.cascade_idx, StaticCopy::Restore)?;
        let shadow_frustum = self.begin_dir_shadow_cascade(pass, false)?;
        self.submit_dir_shadow_casters(&CascadeView {
            shadow_view: pass.shadow_view,
            frustum: &shadow_frustum,
            show_furniture: pass.show_furniture,
            layer: CasterLayer::Dynamic,
        })?;
        let _ = self.draw_character_dir_shadow(pass.shadow_view, &shadow_frustum)?;
        Ok(())
    }

    /// Uploads the cascade projection, optionally clears its depth, and binds the depth-only
    /// caster pipeline. Returns the cascade frustum.
    fn begin_dir_shadow_cascade(&mut self, pass: &CascadePass, clear: bool) -> Result<Frustum> {
        let sp_t = pass.shadow_proj.transpose();
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_shadow_proj,
            cast_slice(&sp_t.to_cols_array()),
        )?;
        if clear {
            // SAFETY: The cascade slice DSV is a live view owned by `scene_gpu`.
            unsafe {
                self.gpu.ctx.ClearDepthStencilView(
                    &self.scene_gpu.shadow_dsvs[pass.cascade_idx],
                    D3D11_CLEAR_DEPTH.0,
                    1.0,
                    0,
                );
            }
        }
        self.bind_dir_shadow_cascade_target(pass.cascade_idx);
        // SAFETY: The caster pipeline is depth-only: no pixel shader and no color output.
        unsafe {
            self.gpu
                .ctx
                .VSSetShader(&self.shaders.shadow_depth_vs, None);
            self.gpu.ctx.PSSetShader(None, None);
            self.gpu.ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_shadow_proj.clone()),
                    Some(self.scratch.cb_instancing.clone()),
                ]),
            );
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        Ok(Frustum::from_view_proj(pass.shadow_proj * pass.shadow_view))
    }

    /// Binds cascade `cascade_idx` as the depth-only target with its viewport and depth state.
    fn bind_dir_shadow_cascade_target(&self, cascade_idx: usize) {
        let map_size = self.scene_gpu.shadow_map_size as f32;
        let shadow_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: map_size,
            Height: map_size,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: The cascade slice DSV is bound as a depth-only target at its own viewport size.
        unsafe {
            self.gpu.ctx.RSSetViewports(Some(&[shadow_vp]));
            self.gpu
                .ctx
                .OMSetRenderTargets(None, Some(&self.scene_gpu.shadow_dsvs[cascade_idx]));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_shadow_depth, 0);
        }
    }
}

/// One cascade to draw and the view it is drawn with.
struct CascadePass {
    cascade_idx: usize,
    shadow_view: Mat4,
    shadow_proj: Mat4,
    show_furniture: bool,
}
