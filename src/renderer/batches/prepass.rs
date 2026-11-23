use super::*;

impl Renderer {
    pub(in crate::renderer) fn collect_visible_opaque_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
    ) {
        self.visible_inst_pool.clear();
        self.visible_prepass_spans.clear();
        self.visible_discard_spans.clear();

        for (batch_idx, batch) in self.batches.iter().enumerate() {
            if batch.mesh_index_count == 0 || batch.is_transparent || batch.is_decal {
                continue;
            }
            if !batch.any_always_visible {
                if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                    continue;
                }
                if use_hiz
                    && self.hiz.is_aabb_occluded(
                        batch.batch_aabb_min,
                        batch.batch_aabb_max,
                        cam_pos,
                    )
                {
                    continue;
                }
            }

            let start = self.visible_inst_pool.len();
            let mut min_dist_sq = f32::INFINITY;
            for (ii, inst) in batch.instances.iter().enumerate() {
                if !inst.visible || (!show_furniture && inst.is_furniture) {
                    continue;
                }
                let d2 = dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max);
                if inst.clip_distance >= 1.0 && d2 > inst.clip_distance * inst.clip_distance {
                    continue;
                }
                if !inst.always_visible {
                    if !frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                        continue;
                    }
                    if use_hiz
                        && !inst.is_animated
                        && self
                            .hiz
                            .is_aabb_occluded(inst.aabb_min, inst.aabb_max, cam_pos)
                    {
                        continue;
                    }
                }
                self.visible_inst_pool.push(ii);
                if d2 < min_dist_sq {
                    min_dist_sq = d2;
                }
            }
            let len = self.visible_inst_pool.len() - start;
            if len > 0 {
                let span = VisibleBatchSpan {
                    batch_idx,
                    start,
                    len,
                    dist_sq: min_dist_sq,
                };
                if batch.uses_discard {
                    self.visible_discard_spans.push(span);
                } else {
                    self.visible_prepass_spans.push(span);
                }
            }
        }

        self.visible_prepass_spans.sort_by(|a, b| {
            a.dist_sq
                .total_cmp(&b.dist_sq)
                .then_with(|| a.batch_idx.cmp(&b.batch_idx))
        });
        self.visible_discard_spans.sort_by(|a, b| {
            a.dist_sq
                .total_cmp(&b.dist_sq)
                .then_with(|| a.batch_idx.cmp(&b.batch_idx))
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: pass inputs are shared with legacy scheduling"
    )]
    pub(in crate::renderer) fn draw_depth_prepass_batches(
        &mut self,
        view: Mat4,
        prev_view: Mat4,
        cam_pos: Vec3,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let span_count = self.visible_prepass_spans.len();
        for span_i in 0..span_count {
            let span = self.visible_prepass_spans[span_i];
            let (mesh_index_count, mesh_start_index, uses_prev) = {
                let batch = &self.batches[span.batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, false, &mut cache);
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.uses_prev_instancing,
                )
            };
            let mut off = 0usize;
            while off < span.len {
                let count = (span.len - off).min(33);
                fill_instance_chunk(
                    &self.visible_inst_pool[span.start + off..span.start + off + count],
                    &self.batches[span.batch_idx].instances,
                    &mut self.instance_scratch,
                    view,
                    cam_pos,
                    level_scale,
                    sky_vis,
                    options.enable_housing_ssao,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.ctx,
                    &self.cb_instancing,
                    cast_slice(&self.instance_scratch),
                )?;
                if uses_prev {
                    fill_prev_instance_chunk(
                        &self.visible_inst_pool[span.start + off..span.start + off + count],
                        &self.batches[span.batch_idx].instances,
                        &mut self.prev_instance_scratch,
                        prev_view,
                        cam_pos,
                        sky_vis,
                        options.enable_housing_ssao,
                        prev_elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.ctx,
                        &self.cb_prev_instancing,
                        cast_slice(&self.prev_instance_scratch),
                    )?;
                }
                // SAFETY: Prepared index buffers and a bounded instance chunk are bound on this device.
                unsafe {
                    self.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
                off += count;
            }
        }
        Ok(draws)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: pass inputs are shared with legacy scheduling"
    )]
    pub(in crate::renderer) fn draw_gbuffer_span_list(
        &mut self,
        prepass_list: bool,
        view: Mat4,
        prev_view: Mat4,
        cam_pos: Vec3,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let span_count = if prepass_list {
            self.visible_prepass_spans.len()
        } else {
            self.visible_discard_spans.len()
        };
        for span_i in 0..span_count {
            let span = if prepass_list {
                self.visible_prepass_spans[span_i]
            } else {
                self.visible_discard_spans[span_i]
            };
            let (mesh_index_count, mesh_start_index, uses_prev) = {
                let batch = &self.batches[span.batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, true, &mut cache);
                if !batch.sys_tex_slots.is_empty() {
                    self.bind_ps_with_sys(
                        &batch.ps_srvs,
                        &batch.ps_samplers,
                        batch.max_srv_slot,
                        batch.max_sampler_slot,
                        &batch.sys_tex_slots,
                        &batch.sys_sampler_slots,
                    );
                } else {
                    if batch.max_srv_slot > 0 {
                        // SAFETY: The validated SRV slice stays alive through the immediate-context binding call.
                        unsafe {
                            self.ctx.PSSetShaderResources(
                                0,
                                Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                            );
                        }
                    }
                    if batch.max_sampler_slot > 0 {
                        // SAFETY: The bounded sampler slice owns live states created on the same device.
                        unsafe {
                            self.ctx.PSSetSamplers(
                                0,
                                Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                            );
                        }
                    }
                }
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.uses_prev_instancing,
                )
            };
            let mut off = 0usize;
            while off < span.len {
                let count = (span.len - off).min(33);
                fill_instance_chunk(
                    &self.visible_inst_pool[span.start + off..span.start + off + count],
                    &self.batches[span.batch_idx].instances,
                    &mut self.instance_scratch,
                    view,
                    cam_pos,
                    level_scale,
                    sky_vis,
                    options.enable_housing_ssao,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.ctx,
                    &self.cb_instancing,
                    cast_slice(&self.instance_scratch),
                )?;
                if uses_prev {
                    fill_prev_instance_chunk(
                        &self.visible_inst_pool[span.start + off..span.start + off + count],
                        &self.batches[span.batch_idx].instances,
                        &mut self.prev_instance_scratch,
                        prev_view,
                        cam_pos,
                        sky_vis,
                        options.enable_housing_ssao,
                        prev_elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.ctx,
                        &self.cb_prev_instancing,
                        cast_slice(&self.prev_instance_scratch),
                    )?;
                }
                // SAFETY: The mesh range and 33-instance constant-buffer chunk were prepared before this draw.
                unsafe {
                    self.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
                off += count;
            }
        }
        Ok(draws)
    }
}
