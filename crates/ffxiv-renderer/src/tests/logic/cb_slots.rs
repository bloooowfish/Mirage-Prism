use std::ffi::c_void;

use crate::renderer::batches::{CbBindOp, CbSlotState, CbStageBindings, next_cb_bind_op};

fn fake_buffer(id: usize) -> *mut c_void {
    (0x1000 + id * 0x10) as *mut c_void
}

fn plan<const N: usize>(
    bindings: &CbStageBindings<N>,
    ranges_ok: bool,
    cache: &mut [CbSlotState; N],
) -> Vec<CbBindOp> {
    let mut slot = 0usize;
    let mut ops = Vec::new();
    while let Some(op) = next_cb_bind_op(bindings, ranges_ok, cache, &mut slot) {
        ops.push(op);
        assert!(ops.len() <= N, "planner did not advance");
    }
    ops
}

/// Slots 0-1 whole buffers, slot 2 a ring range, slot 3 a whole buffer.
fn mixed() -> CbStageBindings<4> {
    let mut b = CbStageBindings::<4>::EMPTY;
    for s in 0..4 {
        b.raws[s] = fake_buffer(s);
    }
    b.firsts[2] = 32;
    b.nums[2] = 16;
    b.max_slot = 4;
    b
}

#[test]
fn whole_runs_split_around_ranges() {
    let mut cache = [CbSlotState::UNKNOWN; 4];
    let ops = plan(&mixed(), true, &mut cache);
    assert_eq!(
        ops,
        [
            CbBindOp::Whole { start: 0, end: 2 },
            CbBindOp::Range(2),
            CbBindOp::Whole { start: 3, end: 4 },
        ]
    );
}

#[test]
fn unchanged_bindings_plan_nothing() {
    let b = mixed();
    let mut cache = [CbSlotState::UNKNOWN; 4];
    plan(&b, true, &mut cache);
    assert!(plan(&b, true, &mut cache).is_empty());
}

#[test]
fn moved_range_rebinds_only_that_slot() {
    let mut b = mixed();
    let mut cache = [CbSlotState::UNKNOWN; 4];
    plan(&b, true, &mut cache);
    b.firsts[2] = 48;
    assert_eq!(plan(&b, true, &mut cache), [CbBindOp::Range(2)]);
}

#[test]
fn ranges_without_context_fall_back_to_whole_buffers() {
    // Used to spin forever on slot 2: the range branch needed `ctx1`, and the legacy run
    // stopped before consuming a range slot.
    let b = mixed();
    let mut cache = [CbSlotState::UNKNOWN; 4];
    let ops = plan(&b, false, &mut cache);
    assert_eq!(ops, [CbBindOp::Whole { start: 0, end: 4 }]);
    assert!(plan(&b, false, &mut cache).is_empty());
}

#[test]
fn fallback_then_context_rebinds_the_range() {
    let b = mixed();
    let mut cache = [CbSlotState::UNKNOWN; 4];
    plan(&b, false, &mut cache);
    assert_eq!(plan(&b, true, &mut cache), [CbBindOp::Range(2)]);
}

#[test]
fn every_slot_a_range_without_context_terminates() {
    let mut b = CbStageBindings::<8>::EMPTY;
    for s in 0..8 {
        b.raws[s] = fake_buffer(s);
        b.nums[s] = 16;
        b.firsts[s] = (s as u32) * 16;
    }
    b.max_slot = 8;
    let mut cache = [CbSlotState::UNKNOWN; 8];
    assert_eq!(
        plan(&b, false, &mut cache),
        [CbBindOp::Whole { start: 0, end: 8 }]
    );
}
