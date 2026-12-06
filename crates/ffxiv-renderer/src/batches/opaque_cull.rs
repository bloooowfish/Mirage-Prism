//! Per-frame opaque visibility: which instances of which opaque batches the G-buffer draws.
//!
//! Outdoors the same mesh is scattered over the whole territory, so batch bounds rarely cull and
//! about 120,000 instances are tested every frame. Batches are culled independently, so ranges of
//! the opaque bucket run in parallel ([`par_chunks_with`]) into per-range outputs that are merged
//! in bucket order. The merged pool and spans equal the serial pass.

use glam::Vec3;

use super::VisibleBatchSpan;
use super::instance_pack::instance_dither_alpha_from_d2;
use crate::renderer::Renderer;
use crate::renderer::culling::{Frustum, HiZOcclusion, dist_sq_point_to_aabb};
use crate::renderer::frame_parallel::{frame_thread_count, par_chunks_with};
use crate::renderer::scene_gpu::SceneGpuData;
use crate::renderer::types::{BatchInstance, DiscardMode, PreparedBatch};

/// Scenes with fewer opaque instances are culled on the calling thread.
const MIN_PARALLEL_INSTANCES: usize = 16_384;

/// Visible instances and spans of one range of opaque batches; span starts index `pool`.
#[derive(Default)]
pub(crate) struct OpaqueCullChunk {
    pool: Vec<usize>,
    prepass: Vec<VisibleBatchSpan>,
    discard: Vec<VisibleBatchSpan>,
    scratch_discard: Vec<usize>,
}

/// Camera state every opaque visibility test reads.
struct OpaqueCullView<'a> {
    frustum: &'a Frustum,
    cam_pos: Vec3,
    use_hiz: bool,
    show_furniture: bool,
    hiz: &'a HiZOcclusion,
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

/// Whether the whole batch can be skipped before testing its instances.
fn batch_is_culled(view: &OpaqueCullView<'_>, batch: &PreparedBatch) -> bool {
    // Batches with animated instances skip only the Hi-Z test, which those instances skip too;
    // the frustum test of the bounds union stays exact for them.
    if !batch.any_unbounded
        && !view
            .frustum
            .intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
    {
        return true;
    }
    !batch.any_always_visible
        && view.use_hiz
        && view
            .hiz
            .is_aabb_occluded(batch.batch_aabb_min, batch.batch_aabb_max, view.cam_pos)
}

fn is_instance_visible(view: &OpaqueCullView<'_>, inst: &BatchInstance) -> Option<f32> {
    if !inst.visible || (!view.show_furniture && inst.is_furniture) {
        return None;
    }
    let d2 = dist_sq_point_to_aabb(view.cam_pos, inst.aabb_min, inst.aabb_max);
    if inst.clip_distance >= 1.0 && d2 > inst.clip_distance * inst.clip_distance {
        return None;
    }
    if !inst.always_visible {
        if !view.frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
            return None;
        }
        if view.use_hiz
            && !inst.is_animated
            && view
                .hiz
                .is_aabb_occluded(inst.aabb_min, inst.aabb_max, view.cam_pos)
        {
            return None;
        }
    }
    Some(d2)
}

fn push_span(
    out: &mut Vec<VisibleBatchSpan>,
    batch_idx: usize,
    start: usize,
    len: usize,
    dist_sq: f32,
) {
    if len > 0 {
        out.push(VisibleBatchSpan {
            batch_idx,
            start,
            len,
            dist_sq,
            chunk_start: 0,
            chunk_count: 0,
        });
    }
}

/// Appends the visible instances of `batch` to `out.pool` and its span, if any.
fn cull_opaque_batch(
    view: &OpaqueCullView<'_>,
    batch_idx: usize,
    batch: &PreparedBatch,
    out: &mut OpaqueCullChunk,
) {
    if batch_is_culled(view, batch) {
        return;
    }
    if batch.discard_mode == DiscardMode::DitherOnly {
        let prepass_start = out.pool.len();
        let mut prepass_min_d2 = f32::INFINITY;
        let mut discard_min_d2 = f32::INFINITY;
        out.scratch_discard.clear();
        for (ii, inst) in batch.instances.iter().enumerate() {
            let Some(d2) = is_instance_visible(view, inst) else {
                continue;
            };
            if instance_dither_alpha_from_d2(d2, inst.clip_distance) >= 1.0 {
                out.pool.push(ii);
                prepass_min_d2 = prepass_min_d2.min(d2);
            } else {
                out.scratch_discard.push(ii);
                discard_min_d2 = discard_min_d2.min(d2);
            }
        }
        push_span(
            &mut out.prepass,
            batch_idx,
            prepass_start,
            out.pool.len() - prepass_start,
            prepass_min_d2,
        );
        if !out.scratch_discard.is_empty() {
            let discard_start = out.pool.len();
            let discard_len = out.scratch_discard.len();
            out.pool.extend_from_slice(&out.scratch_discard);
            out.scratch_discard.clear();
            push_span(
                &mut out.discard,
                batch_idx,
                discard_start,
                discard_len,
                discard_min_d2,
            );
        }
        return;
    }

    let start = out.pool.len();
    let mut min_dist_sq = f32::INFINITY;
    for (ii, inst) in batch.instances.iter().enumerate() {
        let Some(d2) = is_instance_visible(view, inst) else {
            continue;
        };
        out.pool.push(ii);
        min_dist_sq = min_dist_sq.min(d2);
    }
    let target = match batch.discard_mode {
        DiscardMode::None => &mut out.prepass,
        DiscardMode::Always | DiscardMode::DitherOnly => &mut out.discard,
    };
    push_span(
        target,
        batch_idx,
        start,
        out.pool.len() - start,
        min_dist_sq,
    );
}

fn sort_spans_by_distance(spans: &mut [VisibleBatchSpan]) {
    spans.sort_by(|a, b| {
        a.dist_sq
            .total_cmp(&b.dist_sq)
            .then_with(|| a.batch_idx.cmp(&b.batch_idx))
    });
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

        let scratch = &mut self.scratch;
        scratch.opaque_ring_packed = false;
        scratch.opaque_ring_valid = false;
        scratch.prev_ring_packed = false;
        scratch.prev_ring_valid = false;
        scratch.visible_decal_cached = false;
        scratch.visible_transparent_cached = false;
        scratch.visible_lightshaft_cached = false;

        let batches = &self.scene_gpu.batches;
        let opaque = &scratch
            .batch_buckets
            .get_or_init(|| crate::renderer::scene_gpu::BatchBuckets::from_batches(batches))
            .opaque;
        let instances: usize = opaque.iter().map(|&bi| batches[bi].instances.len()).sum();
        let threads = if instances >= MIN_PARALLEL_INSTANCES {
            frame_thread_count()
        } else {
            1
        };
        let view = OpaqueCullView {
            frustum,
            cam_pos,
            use_hiz,
            show_furniture,
            hiz: &self.scene_gpu.hiz,
        };
        let used = par_chunks_with(
            opaque.len(),
            &mut scratch.opaque_cull_chunks,
            threads,
            0,
            |range, out| {
                out.pool.clear();
                out.prepass.clear();
                out.discard.clear();
                for &bi in &opaque[range] {
                    cull_opaque_batch(&view, bi, &batches[bi], out);
                }
            },
        );

        scratch.visible_inst_pool.clear();
        scratch.visible_prepass_spans.clear();
        scratch.visible_discard_spans.clear();
        for chunk in &scratch.opaque_cull_chunks[..used] {
            let base = scratch.visible_inst_pool.len();
            scratch.visible_inst_pool.extend_from_slice(&chunk.pool);
            let rebase = |s: &VisibleBatchSpan| VisibleBatchSpan {
                start: s.start + base,
                ..*s
            };
            scratch
                .visible_prepass_spans
                .extend(chunk.prepass.iter().map(rebase));
            scratch
                .visible_discard_spans
                .extend(chunk.discard.iter().map(rebase));
        }
        sort_spans_by_distance(&mut scratch.visible_prepass_spans);
        sort_spans_by_distance(&mut scratch.visible_discard_spans);
    }
}
