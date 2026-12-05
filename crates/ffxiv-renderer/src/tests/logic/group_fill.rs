use std::ops::Range;

use crate::renderer::batches::group_fill::{
    GroupMembers, build_groups, group_members, plan_group_chunks,
};

/// `(group, item)` assignments in push order with interleaved groups.
fn sample_assignments(groups: u32, items: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for item in 0..items {
        out.push(((item * 7 + 3) % groups, item));
        if item % 3 == 0 {
            out.push(((item * 5 + 1) % groups, item));
        }
    }
    out
}

fn serial_members(assignments: &[(u32, u32)], groups: usize) -> Vec<Vec<u32>> {
    let mut lists = vec![Vec::new(); groups];
    for &(g, item) in assignments {
        lists[g as usize].push(item);
    }
    lists
}

fn as_lists(members: &GroupMembers) -> Vec<Vec<u32>> {
    members
        .ranges
        .iter()
        .map(|r| members.items[r.clone()].to_vec())
        .collect()
}

#[test]
fn members_equal_serial_pushes_per_group() {
    let assignments = sample_assignments(37, 5_000);
    let members = group_members(&assignments, 37);
    assert_eq!(as_lists(&members), serial_members(&assignments, 37));
    // A group nothing was assigned to stays empty.
    let members = group_members(&[(2, 9), (0, 4), (2, 1)], 4);
    assert_eq!(as_lists(&members), [vec![4], vec![], vec![9, 1], vec![]]);
}

#[test]
fn group_chunks_are_contiguous_non_empty_and_cover_all() {
    let ranges: Vec<Range<usize>> = [5, 0, 900, 3, 3, 3, 400, 0, 0, 77]
        .iter()
        .scan(0, |at, &len| {
            let r = *at..*at + len;
            *at += len;
            Some(r)
        })
        .collect();
    for chunks in [1, 2, 4, 16, 100] {
        let plan = plan_group_chunks(&ranges, chunks);
        assert!(plan.len() <= chunks.max(1), "chunks={chunks}");
        let mut next = 0;
        for c in &plan {
            assert_eq!(c.start, next);
            assert!(c.end > c.start);
            next = c.end;
        }
        assert_eq!(next, ranges.len(), "chunks={chunks}");
    }
    assert!(plan_group_chunks(&[], 4).is_empty());
}

#[test]
fn parallel_build_returns_groups_in_order() {
    let assignments = sample_assignments(301, 40_000);
    let members = group_members(&assignments, 301);
    let built = build_groups(&members, |g| {
        members.items[members.ranges[g].clone()]
            .iter()
            .map(|&i| i * 2)
            .collect::<Vec<u32>>()
    });
    let expected: Vec<Vec<u32>> = serial_members(&assignments, 301)
        .into_iter()
        .map(|l| l.into_iter().map(|i| i * 2).collect())
        .collect();
    assert_eq!(built, expected);
}
