//! Process-wide counters for per-pass CPU submission diagnostics.
//!
//! The pass profiler snapshots these at `begin_pass`/`end_pass`, so only deltas are reported and
//! concurrent renderers (tests) do not corrupt each other's attribution beyond their own overlap.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static DYNAMIC_UPLOADS: AtomicU64 = AtomicU64::new(0);

/// Records one CPU→GPU dynamic resource upload (`Map(WRITE_DISCARD)` or `UpdateSubresource`).
#[inline]
pub(crate) fn note_dynamic_upload() {
    DYNAMIC_UPLOADS.fetch_add(1, Ordering::Relaxed);
}

/// Monotonic upload count since process start.
#[inline]
pub(crate) fn dynamic_upload_count() -> u64 {
    DYNAMIC_UPLOADS.load(Ordering::Relaxed)
}

/// Native apricot VFX CPU sub-stages (the VFX renderer cannot reach the pass profiler directly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum VfxCpuStage {
    /// Native apricot VFX: model/quad/decal planning (CPU evaluation + culling).
    Plan = 0,
    /// Native apricot VFX: frame CB + vertex/instance uploads.
    Upload,
    /// Native apricot VFX: model/powder/shape/decal draw submission.
    Submit,
}

impl VfxCpuStage {
    pub(crate) const COUNT: usize = 3;
    pub(crate) const ALL: [Self; Self::COUNT] = [Self::Plan, Self::Upload, Self::Submit];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Upload => "upload",
            Self::Submit => "submit",
        }
    }
}

static VFX_CPU_STAGE_NS: [AtomicU64; VfxCpuStage::COUNT] =
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Adds the wall time elapsed since `started` to `stage`.
#[inline]
pub(crate) fn note_vfx_cpu_stage(stage: VfxCpuStage, started: Instant) {
    let ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    VFX_CPU_STAGE_NS[stage as usize].fetch_add(ns, Ordering::Relaxed);
}

/// Monotonic per-stage nanosecond totals since process start.
pub(crate) fn vfx_cpu_stage_snapshot() -> [u64; VfxCpuStage::COUNT] {
    std::array::from_fn(|i| VFX_CPU_STAGE_NS[i].load(Ordering::Relaxed))
}
