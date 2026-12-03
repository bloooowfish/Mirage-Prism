use anyhow::Result;
use glam::{Mat4, Vec3};

use super::bind_cache::{InstancingBindings, PipelineBindCache, PsResourceBindings};
use super::instance_pack::{collect_filtered_indices, instance_dither_alpha};
use crate::renderer::Renderer;
use crate::renderer::culling::{Frustum, dist_sq_point_to_aabb};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::params::pack_decal_parameter_ex;
use crate::renderer::types::{BatchInstance, PreparedBatch, RenderOptions};

fn water_instance_top_clipped(inst: &BatchInstance, frustum: &Frustum, cam_pos: Vec3) -> bool {
    if cam_pos.y > inst.aabb_max.y + 0.5 {
        return false;
    }
    let top = frustum.planes[3];
    let n = top.truncate();
    let xs = [inst.aabb_min.x, inst.aabb_max.x];
    let zs = [inst.aabb_min.z, inst.aabb_max.z];
    let y = inst.aabb_max.y;
    for &x in &xs {
        for &z in &zs {
            if n.dot(Vec3::new(x, y, z)) + top.w < 0.0 {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ForwardBatchVis {
    None,
    NeedsWaterOccCheck,
    Visible,
}

impl Renderer {
    fn check_forward_batch_visibility(
        &self,
        batch: &PreparedBatch,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
        is_water: bool,
    ) -> ForwardBatchVis {
        if !batch.any_always_visible {
            if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                return ForwardBatchVis::None;
            }
            if use_hiz
                && self.scene_gpu.hiz.is_aabb_occluded(
                    batch.batch_aabb_min,
                    batch.batch_aabb_max,
                    cam_pos,
                )
            {
                return ForwardBatchVis::None;
            }
        }
        let mut any_visible = false;
        for inst in &batch.instances {
            if !inst.visible || (!show_furniture && inst.is_furniture) {
                continue;
            }
            let d2 = if inst.clip_distance >= 1.0 || is_water {
                dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
            } else {
                0.0
            };
            if inst.clip_distance >= 1.0 && d2 > inst.clip_distance * inst.clip_distance {
                continue;
            }
            let passes = inst.always_visible
                || (frustum.intersects_aabb(inst.aabb_min, inst.aabb_max)
                    && (!use_hiz
                        || inst.is_animated
                        || !self.scene_gpu.hiz.is_aabb_occluded(
                            inst.aabb_min,
                            inst.aabb_max,
                            cam_pos,
                        )));
            if !passes {
                continue;
            }
            if !is_water {
                return ForwardBatchVis::Visible;
            }
            any_visible = true;
            if inst.always_visible
                || inst.is_animated
                || d2 < 2.5 * 2.5
                || water_instance_top_clipped(inst, frustum, cam_pos)
            {
                return ForwardBatchVis::Visible;
            }
        }
        if any_visible {
            ForwardBatchVis::NeedsWaterOccCheck
        } else {
            ForwardBatchVis::None
        }
    }

    pub(crate) fn has_visible_water_batches(
        &self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
    ) -> bool {
        let buckets = self.scratch.buckets(&self.scene_gpu.batches);
        if buckets.water.is_empty() {
            return false;
        }
        let mut any_visible = false;
        for &batch_idx in &buckets.water {
            let batch = &self.scene_gpu.batches[batch_idx];
            match self.check_forward_batch_visibility(
                batch,
                frustum,
                cam_pos,
                use_hiz,
                show_furniture,
                true,
            ) {
                ForwardBatchVis::None => {}
                ForwardBatchVis::NeedsWaterOccCheck => any_visible = true,
                ForwardBatchVis::Visible => return true,
            }
        }
        if !any_visible {
            return false;
        }
        if use_hiz
            && self
                .scratch
                .water_occ
                .is_occluded_for(cam_pos, frustum, show_furniture)
        {
            return false;
        }
        true
    }

    pub(crate) fn has_visible_forward_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
        kind: &str,
    ) -> bool {
        if kind == "water" {
            return self.has_visible_water_batches(frustum, cam_pos, use_hiz, show_furniture);
        }

        let _ = self.scratch.buckets(&self.scene_gpu.batches);
        let (list_len, dst, cached_flag) = match kind {
            "decal" => {
                let n = self.scratch.buckets(&self.scene_gpu.batches).decal.len();
                self.scratch.visible_decal_batches.clear();
                (
                    n,
                    &mut self.scratch.visible_decal_batches,
                    &mut self.scratch.visible_decal_cached,
                )
            }
            "transparent" => {
                let n = self
                    .scratch
                    .buckets(&self.scene_gpu.batches)
                    .transparent
                    .len();
                self.scratch.visible_transparent_batches.clear();
                (
                    n,
                    &mut self.scratch.visible_transparent_batches,
                    &mut self.scratch.visible_transparent_cached,
                )
            }
            "lightshaft" => {
                let n = self
                    .scratch
                    .buckets(&self.scene_gpu.batches)
                    .lightshaft
                    .len();
                self.scratch.visible_lightshaft_batches.clear();
                (
                    n,
                    &mut self.scratch.visible_lightshaft_batches,
                    &mut self.scratch.visible_lightshaft_cached,
                )
            }
            _ => return false,
        };
        *cached_flag = true;
        let _ = dst;
        for bi in 0..list_len {
            let batch_idx = {
                let buckets = self.scratch.buckets(&self.scene_gpu.batches);
                match kind {
                    "decal" => buckets.decal[bi],
                    "transparent" => buckets.transparent[bi],
                    _ => buckets.lightshaft[bi],
                }
            };
            let vis = self.check_forward_batch_visibility(
                &self.scene_gpu.batches[batch_idx],
                frustum,
                cam_pos,
                use_hiz,
                show_furniture,
                false,
            );
            if vis == ForwardBatchVis::Visible {
                match kind {
                    "decal" => self.scratch.visible_decal_batches.push(batch_idx),
                    "transparent" => self.scratch.visible_transparent_batches.push(batch_idx),
                    _ => self.scratch.visible_lightshaft_batches.push(batch_idx),
                }
            }
        }
        match kind {
            "decal" => !self.scratch.visible_decal_batches.is_empty(),
            "transparent" => !self.scratch.visible_transparent_batches.is_empty(),
            _ => !self.scratch.visible_lightshaft_batches.is_empty(),
        }
    }

    pub(crate) fn draw_decal_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let use_cached = self.scratch.visible_decal_cached;
        let bucket_len = if use_cached {
            self.scratch.visible_decal_batches.len()
        } else {
            self.scratch.buckets(&self.scene_gpu.batches).decal.len()
        };
        for bi in 0..bucket_len {
            let batch_idx = if use_cached {
                self.scratch.visible_decal_batches[bi]
            } else {
                self.scratch.buckets(&self.scene_gpu.batches).decal[bi]
            };
            {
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
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            let (mesh_index_count, mesh_start_index, decal_param, decal_mat0, decal_mat1) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                self.prepare_batch_pipeline_cached(
                    batch,
                    options,
                    true,
                    InstancingBindings::default(),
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
                    batch.decal_param,
                    batch.decal_mat0,
                    batch.decal_mat1,
                )
            };
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let inst = &self.scene_gpu.batches[batch_idx].instances[inst_idx];
                let mut param = decal_param;
                param[2] = instance_dither_alpha(cam_pos, inst);
                let mat0 = [
                    decal_mat0[0] * inst.stain_linear[0],
                    decal_mat0[1] * inst.stain_linear[1],
                    decal_mat0[2] * inst.stain_linear[2],
                    decal_mat0[3],
                ];
                let mat1 = if inst.emissive_enabled {
                    decal_mat1
                } else {
                    [0.0; 4]
                };
                let decal_bytes =
                    pack_decal_parameter_ex(inst.world, view, proj, param, mat0, mat1);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_decal, &decal_bytes)?;
                // SAFETY: The bound decal mesh index range is drawn after uploading this
                // instance's projector and material constants.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
