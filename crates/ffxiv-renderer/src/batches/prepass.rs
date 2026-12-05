use anyhow::Result;
use bytemuck::cast_slice;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::{D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE};

use windows::core::Interface;

use super::VisibleBatchSpan;
use super::bind_cache::{
    InstancingBindings, InstancingRange, PipelineBindCache, PsResourceBindings,
    bind_instancing_slot_cached, find_cb_slot,
};
use super::instance_pack::{
    InstancePackCtx, PrevInstancePackCtx, fill_prev_instance_chunk, pack_instance_record,
};
use super::transparent_sort::MAX_INSTANCES_PER_DRAW;
use crate::renderer::Renderer;
use crate::renderer::culling::{Frustum, dist_sq_point_to_aabb};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::gpu_cache::CbRole;
use crate::renderer::scene_gpu::SceneGpuData;
use crate::renderer::scratch::{
    INSTANCE_RING_MAX_CONSTANTS, PREV_INSTANCE_RING_MAX_CONSTANTS, PackedInstanceChunk,
};
use crate::renderer::types::PreparedBatch;

fn span_ring_constants(spans: &[VisibleBatchSpan]) -> u32 {
    let mut total = 0u32;
    for span in spans {
        let mut rem = span.len;
        while rem > 0 {
            let count = rem.min(MAX_INSTANCES_PER_DRAW) as u32;
            total = total.saturating_add((count * 6).div_ceil(16) * 16);
            rem -= count as usize;
        }
    }
    total
}

fn pack_spans_into_mapped(
    spans: &mut [VisibleBatchSpan],
    inst_pool: &[usize],
    batches: &[PreparedBatch],
    pack_ctx: &InstancePackCtx,
    mapped_f32: *mut f32,
    const_cursor: &mut u32,
    out_chunks: &mut Vec<PackedInstanceChunk>,
) {
    out_chunks.clear();
    for span in spans.iter_mut() {
        let chunk_start = out_chunks.len() as u32;
        let instances = &batches[span.batch_idx].instances;
        let mut off = 0usize;
        while off < span.len {
            let count = (span.len - off).min(MAX_INSTANCES_PER_DRAW);
            let first_const = *const_cursor;
            let num_consts = ((count as u32) * 6).div_ceil(16) * 16;
            let base_f32 = (first_const as usize) * 4;
            for ci in 0..count {
                let inst_idx = inst_pool[span.start + off + ci];
                let rec = pack_instance_record(&instances[inst_idx], inst_idx, pack_ctx);
                // SAFETY: Caller mapped at least `INSTANCE_RING_MAX_CONSTANTS * 4` floats and
                // verified total required constants fit within the ring CB allocation.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        rec.as_ptr(),
                        mapped_f32.add(base_f32 + ci * 24),
                        24,
                    );
                }
            }
            out_chunks.push(PackedInstanceChunk {
                first_const,
                num_consts,
                prev_first_const: 0,
                prev_num_consts: 0,
                inst_start: span.start + off,
                inst_count: count as u32,
            });
            *const_cursor += num_consts;
            off += count;
        }
        span.chunk_start = chunk_start;
        span.chunk_count = (out_chunks.len() as u32) - chunk_start;
    }
}

fn pack_spans_into_cpu(
    spans: &mut [VisibleBatchSpan],
    inst_pool: &[usize],
    batches: &[PreparedBatch],
    pack_ctx: &InstancePackCtx,
    cpu_buf: &mut Vec<f32>,
    out_chunks: &mut Vec<PackedInstanceChunk>,
) {
    out_chunks.clear();
    for span in spans.iter_mut() {
        let chunk_start = out_chunks.len() as u32;
        let instances = &batches[span.batch_idx].instances;
        let mut off = 0usize;
        while off < span.len {
            let count = (span.len - off).min(MAX_INSTANCES_PER_DRAW);
            let float_off = cpu_buf.len() as u32;
            for ci in 0..count {
                let inst_idx = inst_pool[span.start + off + ci];
                let rec = pack_instance_record(&instances[inst_idx], inst_idx, pack_ctx);
                cpu_buf.extend_from_slice(&rec);
            }
            out_chunks.push(PackedInstanceChunk {
                first_const: float_off,
                num_consts: (count * 24) as u32,
                prev_first_const: 0,
                prev_num_consts: 0,
                inst_start: span.start + off,
                inst_count: count as u32,
            });
            off += count;
        }
        span.chunk_start = chunk_start;
        span.chunk_count = (out_chunks.len() as u32) - chunk_start;
    }
}

/// Whether an animated opaque instance moved inside the frustum this frame.
fn has_moved_animated_opaque_in_frustum(
    scene_gpu: &SceneGpuData,
    frustum: &Frustum,
    show_furniture: bool,
) -> bool {
    for &bi in &scene_gpu.animated_batches {
        let batch = &scene_gpu.batches[bi];
        if batch.mesh_index_count == 0 || batch.is_transparent || batch.is_decal {
            continue;
        }
        if !batch.any_always_visible
            && !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            continue;
        }
        for inst in &batch.instances {
            if !show_furniture && inst.is_furniture {
                continue;
            }
            if !inst.world.abs_diff_eq(inst.prev_world, 1e-4)
                && (inst.always_visible || frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
            {
                return true;
            }
        }
    }
    false
}

impl Renderer {
    pub(crate) fn collect_visible_opaque_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
    ) {
        self.scratch
            .water_occ
            .observe_hiz_generation(self.scene_gpu.hiz.generation());
        // The animated-instance scan only runs when a cached "water hidden" result could go stale.
        let scene_gpu = &self.scene_gpu;
        self.scratch.water_occ.begin_frame(
            &self.gpu.ctx,
            cam_pos,
            frustum,
            show_furniture,
            scene_gpu.anim_motion_epoch,
            || has_moved_animated_opaque_in_frustum(scene_gpu, frustum, show_furniture),
        );

        self.scratch.visible_inst_pool.clear();
        self.scratch.visible_prepass_spans.clear();
        self.scratch.visible_discard_spans.clear();
        self.scratch.opaque_ring_packed = false;
        self.scratch.opaque_ring_valid = false;
        self.scratch.prev_ring_packed = false;
        self.scratch.prev_ring_valid = false;
        self.scratch.visible_decal_cached = false;
        self.scratch.visible_transparent_cached = false;
        self.scratch.visible_lightshaft_cached = false;

        let buckets = self.scratch.batch_buckets.get_or_init(|| {
            crate::renderer::scene_gpu::BatchBuckets::from_batches(&self.scene_gpu.batches)
        });
        for &batch_idx in &buckets.opaque {
            let batch = &self.scene_gpu.batches[batch_idx];
            if !batch.any_always_visible {
                if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                    continue;
                }
                if use_hiz
                    && self.scene_gpu.hiz.is_aabb_occluded(
                        batch.batch_aabb_min,
                        batch.batch_aabb_max,
                        cam_pos,
                    )
                {
                    continue;
                }
            }

            let start = self.scratch.visible_inst_pool.len();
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
                        && self.scene_gpu.hiz.is_aabb_occluded(
                            inst.aabb_min,
                            inst.aabb_max,
                            cam_pos,
                        )
                    {
                        continue;
                    }
                }
                self.scratch.visible_inst_pool.push(ii);
                if d2 < min_dist_sq {
                    min_dist_sq = d2;
                }
            }
            let len = self.scratch.visible_inst_pool.len() - start;
            if len > 0 {
                let span = VisibleBatchSpan {
                    batch_idx,
                    start,
                    len,
                    dist_sq: min_dist_sq,
                    chunk_start: 0,
                    chunk_count: 0,
                };
                if batch.uses_discard {
                    self.scratch.visible_discard_spans.push(span);
                } else {
                    self.scratch.visible_prepass_spans.push(span);
                }
            }
        }

        self.scratch.visible_prepass_spans.sort_by(|a, b| {
            a.dist_sq
                .total_cmp(&b.dist_sq)
                .then_with(|| a.batch_idx.cmp(&b.batch_idx))
        });
        self.scratch.visible_discard_spans.sort_by(|a, b| {
            a.dist_sq
                .total_cmp(&b.dist_sq)
                .then_with(|| a.batch_idx.cmp(&b.batch_idx))
        });
    }

    fn ensure_opaque_chunks_packed(&mut self, pack_ctx: &InstancePackCtx) -> Result<()> {
        if self.scratch.opaque_ring_packed {
            return Ok(());
        }
        let needed_consts = span_ring_constants(&self.scratch.visible_prepass_spans)
            .saturating_add(span_ring_constants(&self.scratch.visible_discard_spans));
        let can_use_ring = needed_consts > 0
            && needed_consts <= INSTANCE_RING_MAX_CONSTANTS
            && self.scratch.cb_instancing_ring.is_some()
            && self.scratch.device_context1(&self.gpu.ctx).is_some();

        if can_use_ring {
            let ring_buf = self.scratch.cb_instancing_ring.as_ref().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            crate::renderer::profiler::note_dynamic_upload();
            // SAFETY: `ring_buf` is a dynamic CB of `INSTANCE_RING_MAX_CONSTANTS * 16` bytes;
            // write-discard mapping stays valid until `Unmap` below and `needed_consts` fits inside.
            unsafe {
                self.gpu
                    .ctx
                    .Map(ring_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            }
            let mapped_f32 = mapped.pData.cast::<f32>();
            let mut cursor = 0u32;
            pack_spans_into_mapped(
                &mut self.scratch.visible_prepass_spans,
                &self.scratch.visible_inst_pool,
                &self.scene_gpu.batches,
                pack_ctx,
                mapped_f32,
                &mut cursor,
                &mut self.scratch.packed_prepass_chunks,
            );
            pack_spans_into_mapped(
                &mut self.scratch.visible_discard_spans,
                &self.scratch.visible_inst_pool,
                &self.scene_gpu.batches,
                pack_ctx,
                mapped_f32,
                &mut cursor,
                &mut self.scratch.packed_discard_chunks,
            );
            // SAFETY: Matches the successful `Map` on `ring_buf` immediately above.
            unsafe {
                self.gpu.ctx.Unmap(ring_buf, 0);
            }
            self.scratch.opaque_ring_valid = true;
            self.scratch.opaque_ring_packed = true;
            return Ok(());
        }

        self.scratch.packed_cpu_fallback.clear();
        pack_spans_into_cpu(
            &mut self.scratch.visible_prepass_spans,
            &self.scratch.visible_inst_pool,
            &self.scene_gpu.batches,
            pack_ctx,
            &mut self.scratch.packed_cpu_fallback,
            &mut self.scratch.packed_prepass_chunks,
        );
        pack_spans_into_cpu(
            &mut self.scratch.visible_discard_spans,
            &self.scratch.visible_inst_pool,
            &self.scene_gpu.batches,
            pack_ctx,
            &mut self.scratch.packed_cpu_fallback,
            &mut self.scratch.packed_discard_chunks,
        );
        self.scratch.opaque_ring_valid = false;
        self.scratch.opaque_ring_packed = true;
        Ok(())
    }

    pub(crate) fn draw_depth_prepass_batches(&mut self, frame: &FrameInputs<'_>) -> Result<usize> {
        let FrameInputs {
            camera,
            view,
            level_scale,
            sky_vis,
            elapsed_sec,
            options,
            ..
        } = *frame;
        let span_count = self.scratch.visible_prepass_spans.len();
        if span_count == 0 {
            return Ok(0);
        }
        let pack_ctx = InstancePackCtx {
            view,
            cam_pos: camera.pos,
            level_scale,
            sky_vis,
            enable_housing_ssao: options.postfx.enable_housing_ssao,
            elapsed_sec,
        };
        self.ensure_opaque_chunks_packed(&pack_ctx)?;

        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let use_ring = self.scratch.opaque_ring_valid;
        for span_i in 0..span_count {
            let span = self.scratch.visible_prepass_spans[span_i];
            if span.chunk_count == 0 {
                continue;
            }
            let first_chunk = self.scratch.packed_prepass_chunks[span.chunk_start as usize];
            let (mesh_index_count, mesh_start_index, vs_inst_slot) = {
                let batch = &self.scene_gpu.batches[span.batch_idx];
                let inst_range = use_ring.then(|| InstancingRange {
                    buf: self.scratch.cb_instancing_ring.as_ref().unwrap(),
                    first_const: first_chunk.first_const,
                    num_consts: first_chunk.num_consts,
                });
                self.prepare_batch_pipeline_cached(
                    batch,
                    options,
                    false,
                    InstancingBindings {
                        curr: inst_range,
                        prev: None,
                    },
                    &mut cache,
                );
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    find_cb_slot(&batch.vs_cbs, CbRole::Instancing),
                )
            };

            for ci in 0..span.chunk_count as usize {
                let chunk = self.scratch.packed_prepass_chunks[span.chunk_start as usize + ci];
                if use_ring {
                    if ci > 0
                        && let (Some(c1), Some(slot), Some(ring)) = (
                            self.scratch.device_context1(&self.gpu.ctx),
                            vs_inst_slot,
                            self.scratch.cb_instancing_ring.as_ref(),
                        )
                    {
                        bind_instancing_slot_cached(
                            c1,
                            true,
                            slot,
                            InstancingRange {
                                buf: ring,
                                first_const: chunk.first_const,
                                num_consts: chunk.num_consts,
                            },
                            &mut cache.vs_cbs,
                        );
                    }
                } else {
                    let f0 = chunk.first_const as usize;
                    let f1 = f0 + chunk.num_consts as usize;
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_instancing,
                        cast_slice(&self.scratch.packed_cpu_fallback[f0..f1]),
                    )?;
                }
                // SAFETY: The sorted visible span indexes this batch. Its bound index range and
                // packed chunk of at most 33 transforms describe this prepass draw.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        chunk.inst_count,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
            }
        }
        Ok(draws)
    }

    fn ensure_prev_opaque_chunks_packed(&mut self, prev_ctx: &PrevInstancePackCtx) -> Result<()> {
        if self.scratch.prev_ring_packed {
            return Ok(());
        }
        let mut needed_consts = 0u32;
        for (spans, chunks) in [
            (
                &self.scratch.visible_prepass_spans,
                &self.scratch.packed_prepass_chunks,
            ),
            (
                &self.scratch.visible_discard_spans,
                &self.scratch.packed_discard_chunks,
            ),
        ] {
            for span in spans {
                if !self.scene_gpu.batches[span.batch_idx].uses_prev_instancing {
                    continue;
                }
                let start = span.chunk_start as usize;
                let end = start + span.chunk_count as usize;
                for chunk in &chunks[start..end] {
                    needed_consts =
                        needed_consts.saturating_add((chunk.inst_count * 4).div_ceil(16) * 16);
                }
            }
        }
        self.scratch.prev_ring_packed = true;
        if needed_consts == 0
            || needed_consts > PREV_INSTANCE_RING_MAX_CONSTANTS
            || self.scratch.cb_prev_instancing_ring.is_none()
            || self.scratch.device_context1(&self.gpu.ctx).is_none()
        {
            self.scratch.prev_ring_valid = false;
            return Ok(());
        }

        let ring_buf = self.scratch.cb_prev_instancing_ring.as_ref().unwrap();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        crate::renderer::profiler::note_dynamic_upload();
        // SAFETY: `ring_buf` is a dynamic CB of `PREV_INSTANCE_RING_MAX_CONSTANTS * 16` bytes;
        // `needed_consts` fits inside and mapping stays valid until `Unmap` below.
        unsafe {
            self.gpu
                .ctx
                .Map(ring_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        }
        let mapped_f32 = mapped.pData.cast::<f32>();
        let mut cursor = 0u32;
        for (spans, chunks) in [
            (
                &self.scratch.visible_prepass_spans,
                &mut self.scratch.packed_prepass_chunks,
            ),
            (
                &self.scratch.visible_discard_spans,
                &mut self.scratch.packed_discard_chunks,
            ),
        ] {
            for span in spans {
                let batch = &self.scene_gpu.batches[span.batch_idx];
                if !batch.uses_prev_instancing {
                    continue;
                }
                let start = span.chunk_start as usize;
                let end = start + span.chunk_count as usize;
                for chunk in &mut chunks[start..end] {
                    let num_consts = (chunk.inst_count * 4).div_ceil(16) * 16;
                    let first_const = cursor;
                    // SAFETY: Caller verified `needed_consts` fits inside the mapped buffer.
                    let dst = unsafe {
                        std::slice::from_raw_parts_mut(
                            mapped_f32.add((first_const as usize) * 4),
                            chunk.inst_count as usize * 16,
                        )
                    };
                    fill_prev_instance_chunk(
                        &self.scratch.visible_inst_pool
                            [chunk.inst_start..chunk.inst_start + chunk.inst_count as usize],
                        &batch.instances,
                        dst,
                        prev_ctx,
                    );
                    chunk.prev_first_const = first_const;
                    chunk.prev_num_consts = num_consts;
                    cursor += num_consts;
                }
            }
        }
        // SAFETY: Matches the successful `Map` on `ring_buf` immediately above.
        unsafe {
            self.gpu.ctx.Unmap(ring_buf, 0);
        }
        self.scratch.prev_ring_valid = true;
        Ok(())
    }

    fn upload_gbuffer_chunk_buffers(
        &mut self,
        batch_idx: usize,
        chunk: PackedInstanceChunk,
        uses_prev: bool,
        prev_ctx: &PrevInstancePackCtx,
    ) -> Result<()> {
        if !self.scratch.opaque_ring_valid {
            let f0 = chunk.first_const as usize;
            let f1 = f0 + chunk.num_consts as usize;
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_instancing,
                cast_slice(&self.scratch.packed_cpu_fallback[f0..f1]),
            )?;
        }
        if uses_prev && (!self.scratch.prev_ring_valid || chunk.prev_num_consts == 0) {
            let count = chunk.inst_count as usize;
            let prev_floats = fill_prev_instance_chunk(
                &self.scratch.visible_inst_pool[chunk.inst_start..chunk.inst_start + count],
                &self.scene_gpu.batches[batch_idx].instances,
                &mut self.scratch.prev_instance_scratch,
                prev_ctx,
            );
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_prev_instancing,
                cast_slice(&self.scratch.prev_instance_scratch[..prev_floats]),
            )?;
        }
        Ok(())
    }

    fn rebind_chunk_rings(
        &self,
        chunk: PackedInstanceChunk,
        vs_inst_slot: Option<u32>,
        ps_inst_slot: Option<u32>,
        vs_prev_slot: Option<u32>,
        ps_prev_slot: Option<u32>,
        cache: &mut PipelineBindCache,
    ) {
        let Some(c1) = self.scratch.device_context1(&self.gpu.ctx) else {
            return;
        };
        if self.scratch.opaque_ring_valid
            && let Some(ring) = self.scratch.cb_instancing_ring.as_ref()
        {
            let range = InstancingRange {
                buf: ring,
                first_const: chunk.first_const,
                num_consts: chunk.num_consts,
            };
            if let Some(slot) = vs_inst_slot {
                bind_instancing_slot_cached(c1, true, slot, range, &mut cache.vs_cbs);
            }
            if let Some(slot) = ps_inst_slot {
                bind_instancing_slot_cached(c1, false, slot, range, &mut cache.ps_cbs);
            }
        }
        if self.scratch.prev_ring_valid
            && chunk.prev_num_consts > 0
            && let Some(prev_ring) = self.scratch.cb_prev_instancing_ring.as_ref()
        {
            let range = InstancingRange {
                buf: prev_ring,
                first_const: chunk.prev_first_const,
                num_consts: chunk.prev_num_consts,
            };
            if let Some(slot) = vs_prev_slot {
                bind_instancing_slot_cached(c1, true, slot, range, &mut cache.vs_cbs);
            }
            if let Some(slot) = ps_prev_slot {
                bind_instancing_slot_cached(c1, false, slot, range, &mut cache.ps_cbs);
            }
        }
    }

    fn sort_prepass_spans_for_gbuffer(&mut self) {
        let batches = &self.scene_gpu.batches;
        self.scratch
            .visible_prepass_spans
            .sort_unstable_by_key(|s| {
                let b = &batches[s.batch_idx];
                (
                    b.vs.as_raw() as usize,
                    b.ps.as_raw() as usize,
                    b.layout.as_raw() as usize,
                    b.two_sided,
                    b.ps_srvs[0]
                        .as_ref()
                        .map_or(0usize, |v| v.as_raw() as usize),
                    s.batch_idx,
                )
            });
    }

    pub(crate) fn draw_gbuffer_span_list(
        &mut self,
        prepass_list: bool,
        frame: &FrameInputs<'_>,
    ) -> Result<usize> {
        let FrameInputs {
            camera,
            view,
            prev_view,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_sec,
            options,
            ..
        } = *frame;
        let cam_pos = camera.pos;
        let span_count = if prepass_list {
            self.scratch.visible_prepass_spans.len()
        } else {
            self.scratch.visible_discard_spans.len()
        };
        if span_count == 0 {
            return Ok(0);
        }
        let pack_ctx = InstancePackCtx {
            view,
            cam_pos,
            level_scale,
            sky_vis,
            enable_housing_ssao: options.postfx.enable_housing_ssao,
            elapsed_sec,
        };
        let prev_ctx = PrevInstancePackCtx {
            prev_view,
            cam_pos,
            sky_vis,
            enable_housing_ssao: options.postfx.enable_housing_ssao,
            prev_elapsed_sec,
        };
        self.ensure_opaque_chunks_packed(&pack_ctx)?;
        self.ensure_prev_opaque_chunks_packed(&prev_ctx)?;

        if prepass_list && options.scene.debug_mode != 7 && span_count > 1 {
            self.sort_prepass_spans_for_gbuffer();
        }

        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let use_ring = self.scratch.opaque_ring_valid;
        let use_prev_ring = self.scratch.prev_ring_valid;
        for span_i in 0..span_count {
            let span = if prepass_list {
                self.scratch.visible_prepass_spans[span_i]
            } else {
                self.scratch.visible_discard_spans[span_i]
            };
            if span.chunk_count == 0 {
                continue;
            }
            let first_chunk = if prepass_list {
                self.scratch.packed_prepass_chunks[span.chunk_start as usize]
            } else {
                self.scratch.packed_discard_chunks[span.chunk_start as usize]
            };
            let (
                mesh_index_count,
                mesh_start_index,
                uses_prev,
                vs_inst_slot,
                ps_inst_slot,
                vs_prev_slot,
                ps_prev_slot,
            ) = {
                let batch = &self.scene_gpu.batches[span.batch_idx];
                let inst_range = use_ring.then(|| InstancingRange {
                    buf: self.scratch.cb_instancing_ring.as_ref().unwrap(),
                    first_const: first_chunk.first_const,
                    num_consts: first_chunk.num_consts,
                });
                let prev_range =
                    (use_prev_ring && first_chunk.prev_num_consts > 0).then(|| InstancingRange {
                        buf: self.scratch.cb_prev_instancing_ring.as_ref().unwrap(),
                        first_const: first_chunk.prev_first_const,
                        num_consts: first_chunk.prev_num_consts,
                    });
                self.prepare_batch_pipeline_cached(
                    batch,
                    options,
                    true,
                    InstancingBindings {
                        curr: inst_range,
                        prev: prev_range,
                    },
                    &mut cache,
                );
                self.bind_ps_resources_cached(
                    &PsResourceBindings {
                        base_srvs: &batch.ps_srvs,
                        base_samps: &batch.ps_samplers,
                        max_srv: batch.max_srv_slot,
                        max_samp: batch.max_sampler_slot,
                        sys_tex_slots: &batch.sys_tex_slots,
                        sys_sampler_slots: &batch.sys_sampler_slots,
                    },
                    &mut cache,
                );
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.uses_prev_instancing,
                    find_cb_slot(&batch.vs_cbs, CbRole::Instancing),
                    find_cb_slot(&batch.ps_cbs, CbRole::Instancing),
                    find_cb_slot(&batch.vs_cbs, CbRole::PrevInstancing),
                    find_cb_slot(&batch.ps_cbs, CbRole::PrevInstancing),
                )
            };

            for ci in 0..span.chunk_count as usize {
                let chunk = if prepass_list {
                    self.scratch.packed_prepass_chunks[span.chunk_start as usize + ci]
                } else {
                    self.scratch.packed_discard_chunks[span.chunk_start as usize + ci]
                };
                if ci > 0 && (use_ring || (use_prev_ring && chunk.prev_num_consts > 0)) {
                    self.rebind_chunk_rings(
                        chunk,
                        vs_inst_slot,
                        ps_inst_slot,
                        vs_prev_slot,
                        ps_prev_slot,
                        &mut cache,
                    );
                }
                self.upload_gbuffer_chunk_buffers(span.batch_idx, chunk, uses_prev, &prev_ctx)?;
                // SAFETY: The bound mesh supplies this index range; the active chunk corresponds
                // to exactly `chunk.inst_count` visible instances in the span.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        chunk.inst_count,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
