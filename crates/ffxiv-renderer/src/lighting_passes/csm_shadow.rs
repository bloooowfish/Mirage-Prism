use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{D3D11_CLEAR_DEPTH, D3D11_VIEWPORT};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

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
        let anim_epoch = self.scene_gpu.anim_motion_epoch;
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
            let hit = next_cascades[ci].filter(|c| {
                c.show_furniture == show_furniture
                    && c.anim_epoch == anim_epoch
                    && c.key_dir.dot(key_dir) >= 0.99999
                    && c.focus.distance(spec.focus) <= spec.cache_tol_center
                    && (c.ext - spec.ext).abs() <= spec.cache_tol_ext
            });
            let (sv, sp) = if let Some(c) = hit {
                (c.shadow_view, c.shadow_proj)
            } else {
                let (sv, sp) = compute_shadow_matrices_from_focus(
                    spec.focus,
                    spec.ext,
                    spec.eye_dist,
                    spec.far_z,
                    key_dir,
                );
                self.render_dir_shadow_cascade(ci, sv, sp, show_furniture)?;
                next_cascades[ci] = Some(CachedDirShadowCascade {
                    shadow_view: sv,
                    shadow_proj: sp,
                    focus: spec.focus,
                    ext: spec.ext,
                    key_dir,
                    show_furniture,
                    anim_epoch,
                });
                (sv, sp)
            };
            shadow_from_view[ci] = tex_bias * sp * sv * inv_view;
        }
        self.scene_gpu.cached_dir_shadow = Some(CachedDirShadow {
            cascades: next_cascades,
        });
        Ok((shadow_from_view, plan.count, plan.fade_start, plan.fade_end))
    }

    fn render_dir_shadow_cascade(
        &mut self,
        cascade_idx: usize,
        shadow_view: Mat4,
        shadow_proj: Mat4,
        show_furniture: bool,
    ) -> Result<()> {
        let sp_t = shadow_proj.transpose();
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_shadow_proj,
            cast_slice(&sp_t.to_cols_array()),
        )?;

        let shadow_frustum = Frustum::from_view_proj(shadow_proj * shadow_view);
        let map_size = self.scene_gpu.shadow_map_size as f32;
        let shadow_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: map_size,
            Height: map_size,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: The cascade slice DSV is bound as a depth-only target at its own viewport size,
        // with no pixel shader or color output.
        unsafe {
            self.gpu.ctx.ClearDepthStencilView(
                &self.scene_gpu.shadow_dsvs[cascade_idx],
                D3D11_CLEAR_DEPTH.0,
                1.0,
                0,
            );
            self.gpu.ctx.RSSetViewports(Some(&[shadow_vp]));
            self.gpu
                .ctx
                .OMSetRenderTargets(None, Some(&self.scene_gpu.shadow_dsvs[cascade_idx]));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_shadow_depth, 0);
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

        let mut cur_cutout = false;
        for batch_idx in 0..self.scene_gpu.batches.len() {
            self.submit_dir_shadow_batch(
                batch_idx,
                shadow_view,
                &shadow_frustum,
                show_furniture,
                &mut cur_cutout,
            )?;
        }
        if cur_cutout {
            // SAFETY: Removing the cutout PS and its texture at slot zero ends the alpha-tested
            // shadow path before reuse.
            unsafe {
                self.gpu.ctx.PSSetShader(None, None);
                self.gpu.ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
        let _ = self.draw_character_dir_shadow(shadow_view, &shadow_frustum)?;
        Ok(())
    }

    fn submit_dir_shadow_batch(
        &mut self,
        batch_idx: usize,
        shadow_view: Mat4,
        shadow_frustum: &Frustum,
        show_furniture: bool,
        cur_cutout: &mut bool,
    ) -> Result<()> {
        self.scratch.active_indices_scratch.clear();
        {
            let batch = &self.scene_gpu.batches[batch_idx];
            if batch.mesh_index_count == 0 || batch.is_transparent {
                return Ok(());
            }
            if !batch.any_always_visible
                && !shadow_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
            {
                return Ok(());
            }
            for (i, inst) in batch.instances.iter().enumerate() {
                if inst.visible
                    && inst.cast_dir_shadow
                    && (show_furniture || !inst.is_furniture)
                    && (inst.always_visible
                        || shadow_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
                {
                    self.scratch.active_indices_scratch.push(i);
                }
            }
        }
        let active_len = self.scratch.active_indices_scratch.len();
        if active_len == 0 {
            return Ok(());
        }
        let (mesh_index_count, mesh_start_index) = {
            let batch = &self.scene_gpu.batches[batch_idx];
            let rs = if batch.two_sided {
                &self.states.raster.shadow_none
            } else {
                &self.states.raster.shadow_back
            };
            let cutout_setup = if batch.uses_discard {
                batch
                    .shadow_cutout_layout
                    .as_ref()
                    .zip(batch.cutout_srv.as_ref())
                    .zip(batch.cutout_sampler.as_ref())
            } else {
                None
            };
            // SAFETY: Cutout and depth-only shaders select their corresponding mesh layouts. All
            // three vertex streams have matching strides/offsets and the mesh owns its u16 indices.
            unsafe {
                self.gpu.ctx.RSSetState(rs);
                if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                    if !*cur_cutout {
                        self.gpu
                            .ctx
                            .VSSetShader(&self.shaders.shadow_cutout_vs, None);
                        self.gpu
                            .ctx
                            .PSSetShader(&self.shaders.shadow_cutout_ps, None);
                        *cur_cutout = true;
                    }
                    self.gpu.ctx.IASetInputLayout(cutout_layout);
                    self.gpu
                        .ctx
                        .PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    self.gpu.ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
                } else {
                    if *cur_cutout {
                        self.gpu
                            .ctx
                            .VSSetShader(&self.shaders.shadow_depth_vs, None);
                        self.gpu.ctx.PSSetShader(None, None);
                        self.gpu.ctx.PSSetShaderResources(0, Some(&[None]));
                        *cur_cutout = false;
                    }
                    self.gpu.ctx.IASetInputLayout(&batch.shadow_layout);
                }
                let vbs = [
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                ];
                self.gpu.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            }
            (batch.mesh_index_count, batch.mesh_start_index)
        };

        let mut off = 0usize;
        while off < active_len {
            let count = (active_len - off).min(33);
            self.scratch.instance_scratch.fill(0.0);
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                for (ci, &inst_idx) in self.scratch.active_indices_scratch[off..off + count]
                    .iter()
                    .enumerate()
                {
                    let inst = &batch.instances[inst_idx];
                    let mv_t = (shadow_view * inst.world).transpose();
                    let s_off = ci * 24;
                    self.scratch.instance_scratch[s_off..s_off + 4]
                        .copy_from_slice(&mv_t.x_axis.to_array());
                    self.scratch.instance_scratch[s_off + 4..s_off + 8]
                        .copy_from_slice(&mv_t.y_axis.to_array());
                    self.scratch.instance_scratch[s_off + 8..s_off + 12]
                        .copy_from_slice(&mv_t.z_axis.to_array());
                }
            }
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_instancing,
                cast_slice(&self.scratch.instance_scratch),
            )?;
            // SAFETY: The shadow matrix buffer contains this chunk of up to 33 caster transforms
            // and the draw references the selected mesh's bound indices.
            unsafe {
                self.gpu.ctx.DrawIndexedInstanced(
                    mesh_index_count,
                    count as u32,
                    mesh_start_index,
                    0,
                    0,
                );
            }
            off += count;
        }
        Ok(())
    }
}
