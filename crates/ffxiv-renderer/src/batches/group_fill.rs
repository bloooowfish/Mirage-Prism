//! Building the grouped [`BatchInstance`] lists in parallel.
//!
//! An outdoor scene groups ~74,000 draw items into ~120,000 instances of about 400 bytes. Pushing
//! them one by one into growing per-group vectors was most of the grouping time. The grouping
//! pass therefore only records which group each `(item, mesh)` goes to; the instances are then
//! built per group, into exactly sized vectors, on several threads. Each group lists its items
//! in draw-item order, so the result equals the serial pushes.

use std::ops::Range;
use std::panic::resume_unwind;
use std::thread;

/// Item indices of every group in draw-item order: group `g` owns
/// `items[ranges[g].clone()]`.
pub(crate) struct GroupMembers {
    pub(crate) items: Vec<u32>,
    pub(crate) ranges: Vec<Range<usize>>,
}

/// Stable counting sort of `(group, item)` assignments (in push order) into per-group item
/// lists. `groups` is the number of groups; every assignment's group is below it.
pub(crate) fn group_members(assignments: &[(u32, u32)], groups: usize) -> GroupMembers {
    let mut starts = vec![0usize; groups + 1];
    for &(g, _) in assignments {
        starts[g as usize + 1] += 1;
    }
    for g in 0..groups {
        starts[g + 1] += starts[g];
    }
    let ranges = (0..groups).map(|g| starts[g]..starts[g + 1]).collect();
    let mut next = starts;
    let mut items = vec![0u32; assignments.len()];
    for &(g, item) in assignments {
        let at = &mut next[g as usize];
        items[*at] = item;
        *at += 1;
    }
    GroupMembers { items, ranges }
}

/// Splits groups `0..ranges.len()` into at most `chunks` contiguous, non-empty runs holding
/// similar numbers of items.
pub(crate) fn plan_group_chunks(ranges: &[Range<usize>], chunks: usize) -> Vec<Range<usize>> {
    let total: usize = ranges.iter().map(ExactSizeIterator::len).sum();
    let target = total.div_ceil(chunks.max(1)).max(1);
    let mut out = Vec::new();
    let mut start = 0;
    let mut acc = 0;
    for (g, range) in ranges.iter().enumerate() {
        acc += range.len();
        if acc >= target && g + 1 < ranges.len() {
            out.push(start..g + 1);
            start = g + 1;
            acc = 0;
        }
    }
    if start < ranges.len() {
        out.push(start..ranges.len());
    }
    out
}

/// Fewer items than this are built on the calling thread.
const MIN_PARALLEL_ITEMS: usize = 8192;

/// `build(g)` for every group `g` in `0..members.ranges.len()`, in group order, on up to eight
/// threads.
pub(crate) fn build_groups<P, F>(members: &GroupMembers, build: F) -> Vec<P>
where
    P: Send,
    F: Fn(usize) -> P + Sync,
{
    let groups = members.ranges.len();
    let threads = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    if threads <= 1 || members.items.len() < MIN_PARALLEL_ITEMS {
        return (0..groups).map(build).collect();
    }
    let chunks = plan_group_chunks(&members.ranges, threads * 2);
    let build = &build;
    thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| scope.spawn(move || chunk.map(build).collect::<Vec<P>>()))
            .collect();
        let mut out = Vec::with_capacity(groups);
        for handle in handles {
            match handle.join() {
                Ok(part) => out.extend(part),
                Err(payload) => resume_unwind(payload),
            }
        }
        out
    })
}
