#[cfg(test)]
#[path = "../../tests/logic/decal_budget_policy.rs"]
mod tests;
use super::NativeDecalCmd;
use crate::scene::ids::SceneOwner;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

pub(crate) const HDR_DECAL_BUDGET: usize = 128;
pub(crate) const GBUFFER_DECAL_BUDGET: usize = 128;

#[derive(Clone, Copy)]
pub(super) struct DecalCandidate {
    pub(super) cmd: NativeDecalCmd,
    pub(super) distance_sq: f32,
    pub(super) persistent: bool,
    pub(super) owner: SceneOwner,
    pub(super) spawn_order: u64,
}

#[derive(Default)]
pub(super) struct DecalEvaluationStats {
    pub(super) excluded: usize,
    pub(super) invalid_transform: usize,
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct DecalPassStats {
    pub(crate) eligible: usize,
    pub(crate) excluded: usize,
    /// Subset of excluded candidates with a non-invertible world or projection matrix.
    pub(crate) invalid_transform: usize,
    pub(crate) budget_dropped: usize,
    pub(crate) submitted: usize,
    /// Successful per-command constant-buffer maps; excludes the common per-frame uploads.
    pub(crate) cb_maps: usize,
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct DecalFrameStats {
    pub(crate) hdr: DecalPassStats,
    pub(crate) gbuffer: DecalPassStats,
}

impl std::ops::AddAssign for DecalPassStats {
    fn add_assign(&mut self, rhs: Self) {
        self.eligible += rhs.eligible;
        self.excluded += rhs.excluded;
        self.invalid_transform += rhs.invalid_transform;
        self.budget_dropped += rhs.budget_dropped;
        self.submitted += rhs.submitted;
        self.cb_maps += rhs.cb_maps;
    }
}

impl super::VfxRenderer {
    pub(in crate::renderer) fn decal_stats(&self) -> DecalFrameStats {
        self.decal_frame.stats
    }
}

struct Ranked {
    candidate: DecalCandidate,
    blend_order: usize,
}
impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Ranked {}
impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        let a = &self.candidate;
        let b = &other.candidate;
        b.persistent
            .cmp(&a.persistent)
            .then_with(|| a.distance_sq.total_cmp(&b.distance_sq))
            .then_with(|| a.owner.cmp(&b.owner))
            .then_with(|| a.spawn_order.cmp(&b.spawn_order))
            .then_with(|| self.blend_order.cmp(&other.blend_order))
    }
}

#[derive(Default)]
pub(super) struct DecalSelector {
    heap: BinaryHeap<Ranked>,
    eligible: usize,
}

impl DecalSelector {
    pub(super) fn consider(&mut self, budget: usize, candidate: DecalCandidate) {
        let ranked = Ranked {
            candidate,
            blend_order: self.eligible,
        };
        self.eligible += 1;
        if self.heap.len() < budget {
            self.heap.push(ranked);
        } else if let Some(mut worst) = self.heap.peek_mut()
            && ranked < *worst
        {
            *worst = ranked;
        }
    }

    pub(super) fn finish(&mut self, out: &mut Vec<NativeDecalCmd>) -> usize {
        let mut retained = std::mem::take(&mut self.heap).into_vec();
        let dropped = std::mem::take(&mut self.eligible) - retained.len();
        retained.sort_unstable_by_key(|r| r.blend_order);
        out.clear();
        out.extend(retained.drain(..).map(|r| r.candidate.cmd));
        self.heap = BinaryHeap::from(retained);
        dropped
    }
}

#[derive(Default)]
pub(super) struct DecalFrame {
    pub(super) hdr: Vec<NativeDecalCmd>,
    pub(super) gbuffer: Vec<NativeDecalCmd>,
    pub(super) selector: DecalSelector,
    pub(super) stats: DecalFrameStats,
}
