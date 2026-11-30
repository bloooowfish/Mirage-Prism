use glam::{Mat4, Vec3};

pub(super) const MAX_INSTANCES_PER_DRAW: usize = 33;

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

#[cfg(test)]
#[path = "transparent_sort_tests.rs"]
mod tests;
