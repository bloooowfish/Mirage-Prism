use super::*;
use crate::renderer::culling::dist_sq_point_to_aabb;
use crate::renderer::culling::light_volume::union_rects;
use crate::renderer::d3d_helpers::Bank1Targets;

impl Renderer {
    fn update_bank1_water_bounds(&mut self, frame: &FrameInputs<'_>) -> Option<ScissorRect> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            w,
            h,
            options,
            ..
        } = *frame;

        let sp = ScissorProjection {
            view,
            proj,
            near: camera.near,
            width: w.max(1.0) as u32,
            height: h.max(1.0) as u32,
        };
        let full_rect = ScissorRect {
            left: 0,
            top: 0,
            right: sp.width as i32,
            bottom: sp.height as i32,
        };

        let bounds = &mut self.omni_shadows.light_cache.bank1_water;
        bounds.clear();

        // Same batches, in the same order, as filtering every batch for drawable water with a
        // G-semi pass.
        let buckets = self.scratch.buckets(&self.scene_gpu.batches);
        for &bi in &buckets.water_g_semi {
            let batch = &self.scene_gpu.batches[bi];
            if !batch.any_always_visible {
                if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                    continue;
                }
                if use_hiz
                    && self.scene_gpu.hiz.is_aabb_occluded(
                        batch.batch_aabb_min,
                        batch.batch_aabb_max,
                        camera.pos,
                    )
                {
                    continue;
                }
            }
            for inst in &batch.instances {
                if !inst.visible || (!options.scene.show_furniture && inst.is_furniture) {
                    continue;
                }
                if inst.clip_distance >= 1.0
                    && dist_sq_point_to_aabb(camera.pos, inst.aabb_min, inst.aabb_max)
                        > inst.clip_distance * inst.clip_distance
                {
                    continue;
                }
                if inst.always_visible {
                    bounds.fullscreen = true;
                    bounds.scissor = Some(full_rect);
                    return bounds.scissor;
                }
                if !frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                    continue;
                }
                if use_hiz
                    && !inst.is_animated
                    && self
                        .scene_gpu
                        .hiz
                        .is_aabb_occluded(inst.aabb_min, inst.aabb_max, camera.pos)
                {
                    continue;
                }
                if let Some(sc) = project_aabb_scissor(inst.aabb_min, inst.aabb_max, sp, camera.pos)
                {
                    bounds.union_min = bounds.union_min.min(inst.aabb_min);
                    bounds.union_max = bounds.union_max.max(inst.aabb_max);
                    bounds.inst_aabbs.push((inst.aabb_min, inst.aabb_max));
                    bounds.scissor = Some(match bounds.scissor {
                        Some(prev) => union_rects(prev, sc),
                        None => sc,
                    });
                }
            }
        }
        bounds.scissor
    }

    fn bind_bank1_dir_targets(
        &self,
        bank1: &Bank1Targets,
        vp: &D3D11_VIEWPORT,
        scissor: Option<ScissorRect>,
    ) {
        unbind_ps_srvs(&self.gpu.ctx);
        let light_rtvs = [
            Some(bank1.light_diff_rtv.clone()),
            Some(bank1.light_spec_rtv.clone()),
        ];
        // SAFETY: The two Bank 1 light RTVs match the Bank 1 DSV; the retained fullscreen quad uses one
        // 12-byte stream and six u16 indices.
        unsafe {
            self.gpu
                .ctx
                .ClearRenderTargetView(&bank1.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .ClearRenderTargetView(&bank1.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            let Some(sc) = scissor else {
                return;
            };
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&bank1.depth_ro_dsv));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_dir_light, 1);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .RSSetState(&self.states.raster.cull_back_scissor);
            self.gpu.ctx.RSSetScissorRects(Some(&[scissor_to_rect(sc)]));
            self.gpu.ctx.RSSetViewports(Some(&[*vp]));
            self.gpu.ctx.IASetInputLayout(&self.native.dir.layout);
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
            self.gpu.ctx.VSSetShader(&self.native.dir.vs, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
        }
    }

    pub(crate) fn render_bank1_dir_lighting(
        &mut self,
        frame: &FrameInputs<'_>,
        bank1: &Bank1Targets,
    ) -> Result<()> {
        let FrameInputs {
            view,
            eval_env,
            level_scale,
            vp,
            options,
            ..
        } = *frame;

        let water_scissor = self.update_bank1_water_bounds(frame);
        self.bind_bank1_dir_targets(bank1, vp, water_scissor);
        if water_scissor.is_none() {
            return Ok(());
        }

        if options.atmosphere.is_indoor {
            if eval_env.fake_specular_count > 0 {
                let lp_dummy = pack_directional_light_param(Vec3::Y, [0.0; 3], [0.0; 3]);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_dummy)?;
                let fs_bytes = pack_fake_specular_param(
                    &eval_env.fake_specular_dirs_world,
                    &eval_env.fake_specular_colors,
                    view,
                );
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_fake_specular, &fs_bytes)?;
                let ps = &self.native.dir.fake_spec_ps[(eval_env.fake_specular_count - 1).min(2)];
                // SAFETY: The indoor shader receives its fake-specular CB and samples Bank 1
                // depth-copy/G-buffer views distinct from the two Bank 1 light outputs.
                unsafe {
                    self.gpu.ctx.PSSetShader(ps, None);
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(self.states.cb_light_draw_semi.clone()),
                            Some(self.scratch.cb_fake_specular.clone()),
                        ]),
                    );
                    self.gpu.ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(bank1.depth_srv.clone()),
                            Some(self.states.spm_srv.clone()),
                            Some(bank1.gbuf_srv[0].clone()),
                            Some(bank1.gbuf_srv[1].clone()),
                            Some(bank1.gbuf_srv[2].clone()),
                        ]),
                    );
                    self.gpu.ctx.PSSetSamplers(
                        0,
                        Some(&[
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                        ]),
                    );
                    self.gpu.ctx.DrawIndexed(6, 0, 0);
                }
            }
        } else {
            let key_diff = if self.scene_gpu.territory_id == 0 {
                [0.95 * level_scale, 0.90 * level_scale, 0.82 * level_scale]
            } else {
                [
                    eval_env.dir_light_color_sq[0] * level_scale,
                    eval_env.dir_light_color_sq[1] * level_scale,
                    eval_env.dir_light_color_sq[2] * level_scale,
                ]
            };
            let dir_spec_gain = if self.scene_gpu.territory_id == 0 {
                0.70
            } else {
                eval_env.local_specular_gain_sq.sqrt()
            };
            let key_spec = [
                key_diff[0] * dir_spec_gain,
                key_diff[1] * dir_spec_gain,
                key_diff[2] * dir_spec_gain,
            ];
            let key_dir_view = (view * Vec4::from((eval_env.sun_dir, 0.0)))
                .truncate()
                .normalize_or_zero();
            let lp_key = pack_directional_light_param(key_dir_view, key_diff, key_spec);
            update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_key)?;
            // SAFETY: The outdoor directional shader uses Bank 1 depth-copy/G-buffer inputs and the
            // dummy occlusion/SSS views while drawing the prepared six-index quad.
            unsafe {
                self.gpu.ctx.PSSetShader(&self.native.dir.ps, None);
                self.gpu.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.scratch.cb_common.clone()),
                        Some(self.scratch.cb_camera.clone()),
                        Some(self.scratch.cb_dir_light.clone()),
                        Some(self.states.cb_light_draw_semi.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(bank1.depth_srv.clone()),
                        Some(self.states.dummy_occlusion_srv.clone()),
                        Some(self.states.sss_zero_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(bank1.gbuf_srv[0].clone()),
                        Some(bank1.gbuf_srv[1].clone()),
                        Some(bank1.gbuf_srv[2].clone()),
                        Some(bank1.gbuf_srv[3].clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                    ]),
                );
                self.gpu.ctx.DrawIndexed(6, 0, 0);
            }
        }
        // SAFETY: Detaching Bank 1 light outputs releases their write bindings before they are sampled
        // downstream and restores non-scissored back-face rasterization.
        unsafe {
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }

    pub(crate) fn render_bank1_local_lights(
        &mut self,
        frame: &FrameInputs<'_>,
        bank1: &Bank1Targets,
    ) -> Result<()> {
        if self.omni_shadows.light_cache.bank1_water.scissor.is_none() {
            return Ok(());
        }
        let bank = LightBankTargets {
            light_diff_rtv: bank1.light_diff_rtv.clone(),
            light_spec_rtv: bank1.light_spec_rtv.clone(),
            depth_dsv: bank1.depth_ro_dsv.clone(),
            depth_copy_srv: bank1.depth_srv.clone(),
            occlusion_srv: self.states.dummy_occlusion_srv.clone(),
            gbuf_0: bank1.gbuf_srv[0].clone(),
            gbuf_1: bank1.gbuf_srv[1].clone(),
            gbuf_2: bank1.gbuf_srv[2].clone(),
            gbuf_3: self.states.dummy_occlusion_srv.clone(),
            gbuf_4: bank1.gbuf_srv[3].clone(),
            light_draw_cb: self.states.cb_light_draw_semi.clone(),
        };
        self.render_local_lights_for_bank(frame, &bank, true)
    }
}
