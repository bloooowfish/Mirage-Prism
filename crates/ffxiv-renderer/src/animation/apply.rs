//! Evaluating and applying a frame's animated instances.
//!
//! Outdoors about 13,600 animated instances are evaluated and written every frame. Each
//! instance's evaluation reads only that instance and its writes touch only it; the ordered
//! outputs are the bounds-union refresh of its batch and the local-shadow caster changes. Runs
//! of whole batches therefore evaluate and apply in parallel, each into its own output, and the
//! outputs are merged in run order, which reproduces the serial order exactly. Live edits leave
//! the list unsorted (see [`anim_run_target`]); it then runs as one serial run in list order.

use std::ops::Range;

use glam::Vec3;

use super::{InstanceAnimEval, eval_instance_anim};
use crate::renderer::frame_parallel::{MIN_PARALLEL_ITEMS, par_for_each_mut};
use crate::renderer::omni_shadow::ShadowChanges;
use crate::renderer::types::PreparedBatch;

/// What one run produced, kept between frames for its allocations.
#[derive(Default)]
pub(crate) struct AnimRunOut {
    /// Batches whose bounds union this run refreshed, ascending.
    dirty_batches: Vec<usize>,
    pub(super) shadow_changes: ShadowChanges,
    pub(super) any_motion: bool,
    pub(super) any_dir_shadow_motion: bool,
}

/// Splits `insts` into runs of about `target` entries that never split a batch. With
/// `target < insts.len()` the list must be sorted by batch, so every run touches its own
/// contiguous range of batches; a `target` of at least the length yields one run.
pub(crate) fn plan_anim_runs(
    insts: &[(usize, usize)],
    target: usize,
    runs: &mut Vec<Range<usize>>,
) {
    debug_assert!(target >= insts.len() || insts.is_sorted_by_key(|&(bi, _)| bi));
    runs.clear();
    let target = target.max(1);
    let mut start = 0;
    while start < insts.len() {
        let mut end = (start + target).min(insts.len());
        while end < insts.len() && insts[end].0 == insts[end - 1].0 {
            end += 1;
        }
        runs.push(start..end);
        start = end;
    }
}

/// Run length for the animated instances `insts` on `threads` threads: everything in one run
/// unless the parallel pool pays off and the list is sorted by batch. Live edits append and
/// swap-remove entries (their indices are referenced from the instances, so the list is never
/// reordered); an unsorted list runs serially in list order.
pub(super) fn anim_run_target(insts: &[(usize, usize)], threads: usize) -> usize {
    let len = insts.len();
    if threads <= 1 || len < MIN_PARALLEL_ITEMS || !insts.is_sorted_by_key(|&(bi, _)| bi) {
        len
    } else {
        len.div_ceil(threads * 4)
    }
}

/// Inputs shared by every run of one frame.
#[derive(Clone, Copy)]
pub(super) struct AnimFrameParams {
    pub(super) time_sec: f32,
    pub(super) eorzea_hour: f32,
    pub(super) weather: u16,
    /// Set `prev_world` to the new world (first evaluation or velocity reset).
    pub(super) snap_prev_world: bool,
    /// Refresh the bounds union of every animated batch, not only those with a bounds change
    /// (first evaluation, after which a moved owner may have left stale unions).
    pub(super) refresh_all_bounds: bool,
    pub(super) show_furniture: bool,
}

/// One run: the batches `base..base + batches.len()` and the animated instances in them.
struct AnimRun<'a> {
    batches: &'a mut [PreparedBatch],
    base: usize,
    insts: &'a [(usize, usize)],
    out: &'a mut AnimRunOut,
}

/// Writes `ev` into the instance and records what changed into `out`.
fn apply_eval(
    batch: &mut PreparedBatch,
    (bi, ii): (usize, usize),
    ev: &InstanceAnimEval,
    params: AnimFrameParams,
    out: &mut AnimRunOut,
) {
    let is_transparent = batch.is_transparent;
    let inst = &mut batch.instances[ii];
    let old_vis = inst.visible;
    let old_bounds = (inst.aabb_min, inst.aabb_max);
    inst.prev_world = if params.snap_prev_world {
        ev.chain.world
    } else {
        inst.world
    };
    inst.world = ev.chain.world;
    inst.emissive_enabled = ev.chain.emissive;
    inst.emissive_override = ev.chain.color_override.unwrap_or([0.0; 4]);
    inst.obset_emissive_weight = ev.emissive_weight;
    inst.visible = ev.visible;
    if let Some((bmin, bmax)) = ev.bounds {
        inst.aabb_min = bmin;
        inst.aabb_max = bmax;
    }
    // Instances of a batch are adjacent in a sorted list; in an unsorted (single-run) list a
    // batch may repeat, which only refreshes its union again.
    if (ev.bounds.is_some() || params.refresh_all_bounds) && out.dirty_batches.last() != Some(&bi) {
        out.dirty_batches.push(bi);
    }
    if !ev.moved {
        return;
    }
    out.any_motion = true;
    if !is_transparent && inst.cast_dir_shadow {
        out.any_dir_shadow_motion = true;
    }
    if !is_transparent
        && inst.cast_omni_shadow
        && !inst.is_chandelier
        && (params.show_furniture || !inst.is_furniture)
    {
        out.shadow_changes.caster(
            inst.owner_furniture_id,
            old_vis.then_some(old_bounds),
            inst.visible.then_some((inst.aabb_min, inst.aabb_max)),
        );
    }
}

fn run_anim(run: &mut AnimRun<'_>, params: AnimFrameParams) {
    let out = &mut *run.out;
    out.dirty_batches.clear();
    out.any_motion = false;
    out.any_dir_shadow_motion = false;
    for &(bi, ii) in run.insts {
        let batch = &mut run.batches[bi - run.base];
        let ev = eval_instance_anim(
            &batch.instances[ii],
            batch.is_lightshaft,
            params.time_sec,
            params.eorzea_hour,
            params.weather,
        );
        apply_eval(batch, (bi, ii), &ev, params, out);
    }
    // Every other writer of instance bounds refreshes its batches' union itself, so batches
    // without a bounds change keep a current union. A run holds whole batches, so their
    // instances are final here.
    for &bi in &out.dirty_batches {
        let batch = &mut run.batches[bi - run.base];
        if let Some((bmin, bmax)) = instance_bounds_union(batch) {
            batch.batch_aabb_min = bmin;
            batch.batch_aabb_max = bmax;
        }
    }
}

/// Evaluates and applies the instances `insts` of `batches` split into `runs`, one
/// [`AnimRunOut`] per run (`outs` must hold at least `runs.len()` entries).
pub(super) fn run_anim_frame(
    batches: &mut [PreparedBatch],
    insts: &[(usize, usize)],
    runs: &[Range<usize>],
    outs: &mut [AnimRunOut],
    threads: usize,
    params: AnimFrameParams,
) {
    let mut rest = batches;
    let mut offset = 0;
    let mut parts: Vec<AnimRun<'_>> = Vec::with_capacity(runs.len());
    for (range, out) in runs.iter().zip(outs.iter_mut()) {
        let run_insts = &insts[range.clone()];
        // First and last batch of a sorted run; any order in the single run of an unsorted list.
        let lo = run_insts.iter().map(|&(bi, _)| bi).min().unwrap_or(offset);
        let hi = run_insts
            .iter()
            .map(|&(bi, _)| bi + 1)
            .max()
            .unwrap_or(offset);
        let (_, tail) = std::mem::take(&mut rest).split_at_mut(lo - offset);
        let (mid, tail) = tail.split_at_mut(hi - lo);
        rest = tail;
        offset = hi;
        parts.push(AnimRun {
            batches: mid,
            base: lo,
            insts: run_insts,
            out,
        });
    }
    par_for_each_mut(&mut parts, threads, |run| run_anim(run, params));
}

/// Union of every instance's bounds, or `None` when it is not finite.
fn instance_bounds_union(batch: &PreparedBatch) -> Option<(Vec3, Vec3)> {
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    for inst in &batch.instances {
        bmin = bmin.min(inst.aabb_min);
        bmax = bmax.max(inst.aabb_max);
    }
    (bmin.is_finite() && bmax.is_finite()).then_some((bmin, bmax))
}
