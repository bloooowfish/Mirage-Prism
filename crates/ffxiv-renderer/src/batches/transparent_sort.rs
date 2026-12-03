use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};

use super::bind_cache::{InstancingBindings, PipelineBindCache, PsResourceBindings};
use super::instance_pack::{
    InstancePackCtx, PrevInstancePackCtx, collect_filtered_indices, fill_instance_chunk,
    fill_prev_instance_chunk,
};
use crate::renderer::Renderer;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::frame_state::FrameInputs;

pub(super) const MAX_INSTANCES_PER_DRAW: usize = 33;

pub(crate) struct TransparentScratch {
    visible: Vec<VisibleInstance>,
}

impl TransparentScratch {
    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            visible: Vec::with_capacity(cap),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct VisibleInstance {
    pub batch_idx: usize,
    pub instance_idx: usize,
    depth: f32,
}

impl VisibleInstance {
    pub fn new(batch_idx: usize, instance_idx: usize, center: Vec3, view: Mat4) -> Self {
        let depth = -view.transform_point3(center).z;
        Self {
            batch_idx,
            instance_idx,
            depth: if depth.is_finite() {
                depth
            } else {
                f32::NEG_INFINITY
            },
        }
    }
}

pub(super) fn sort_back_to_front(visible: &mut [VisibleInstance]) {
    visible.sort_unstable_by(|a, b| {
        b.depth
            .total_cmp(&a.depth)
            .then_with(|| a.batch_idx.cmp(&b.batch_idx))
            .then_with(|| a.instance_idx.cmp(&b.instance_idx))
    });
}

pub(super) fn consecutive_batches(
    visible: &[VisibleInstance],
) -> impl Iterator<Item = &[VisibleInstance]> {
    visible.chunk_by(|a, b| a.batch_idx == b.batch_idx)
}

impl Renderer {
    fn draw_transparent_run_chunks(
        &mut self,
        run: &[VisibleInstance],
        pack_ctx: &InstancePackCtx,
        prev_ctx: &PrevInstancePackCtx,
        cache: &mut PipelineBindCache,
        options: crate::renderer::types::RenderOptions,
    ) -> Result<usize> {
        let batch_idx = run[0].batch_idx;
        let (mesh_index_count, mesh_start_index, uses_prev) = {
            let batch = &self.scene_gpu.batches[batch_idx];
            self.prepare_batch_pipeline_cached(
                batch,
                options,
                true,
                InstancingBindings::default(),
                cache,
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
                cache,
            );
            (
                batch.mesh_index_count,
                batch.mesh_start_index,
                batch.uses_prev_instancing,
            )
        };

        let mut draws = 0usize;
        let mut indices = [0usize; MAX_INSTANCES_PER_DRAW];
        for chunk in run.chunks(MAX_INSTANCES_PER_DRAW) {
            let count = chunk.len();
            for (dst, src) in indices.iter_mut().zip(chunk) {
                *dst = src.instance_idx;
            }
            let floats = fill_instance_chunk(
                &indices[..count],
                &self.scene_gpu.batches[batch_idx].instances,
                &mut self.scratch.instance_scratch,
                pack_ctx,
            );
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_instancing,
                cast_slice(&self.scratch.instance_scratch[..floats]),
            )?;
            if uses_prev {
                let prev_floats = fill_prev_instance_chunk(
                    &indices[..count],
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
            // SAFETY: The instance count is at most 33 and matches the uploaded transform chunk;
            // this mesh supplies the bound index range.
            unsafe {
                self.gpu.ctx.DrawIndexedInstanced(
                    mesh_index_count,
                    count as u32,
                    mesh_start_index,
                    0,
                    0,
                );
            }
            draws += 1;
        }
        Ok(draws)
    }

    pub(crate) fn draw_transparent_batches(&mut self, frame: &FrameInputs<'_>) -> Result<usize> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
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
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        self.scratch.visible_material_scratch.visible.clear();
        let use_cached = self.scratch.visible_transparent_cached;
        let list_len = if use_cached {
            self.scratch.visible_transparent_batches.len()
        } else {
            self.scratch
                .buckets(&self.scene_gpu.batches)
                .transparent
                .len()
        };
        for bi in 0..list_len {
            let batch_idx = if use_cached {
                self.scratch.visible_transparent_batches[bi]
            } else {
                self.scratch.buckets(&self.scene_gpu.batches).transparent[bi]
            };
            let batch = &self.scene_gpu.batches[batch_idx];
            collect_filtered_indices(
                batch,
                frustum,
                &self.scene_gpu.hiz,
                cam_pos,
                use_hiz,
                options.scene.show_furniture,
                &mut self.scratch.active_indices_scratch,
            );
            for &instance_idx in &self.scratch.active_indices_scratch {
                let inst = &batch.instances[instance_idx];
                let center = if inst.local_bounds.is_some() && !inst.always_visible {
                    0.5 * inst.aabb_min + 0.5 * inst.aabb_max
                } else {
                    inst.world.w_axis.truncate()
                };
                self.scratch
                    .visible_material_scratch
                    .visible
                    .push(VisibleInstance::new(batch_idx, instance_idx, center, view));
            }
        }
        sort_back_to_front(&mut self.scratch.visible_material_scratch.visible);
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
        let mut visible = std::mem::take(&mut self.scratch.visible_material_scratch.visible);
        for run in consecutive_batches(&visible) {
            draws +=
                self.draw_transparent_run_chunks(run, &pack_ctx, &prev_ctx, &mut cache, options)?;
        }
        visible.clear();
        self.scratch.visible_material_scratch.visible = visible;
        Ok(draws)
    }
}

#[cfg(test)]
#[path = "../transparent_sort_tests.rs"]
mod tests;
