use std::cell::RefCell;

use crate::assets::avfx::ApricotRenderBucket;

#[derive(Default)]
pub struct DecalTraceSnapshot {
    pub submitted: [Vec<(ApricotRenderBucket, usize)>; 2],
    pub maps: [usize; 2],
}

#[derive(Default)]
struct TraceState {
    active: bool,
    limit: usize,
    target: Option<bool>,
    snapshot: DecalTraceSnapshot,
}

thread_local! {
    static TRACE: RefCell<TraceState> = RefCell::default();
}

pub fn start(limit: usize) {
    TRACE.with_borrow_mut(|t| {
        *t = TraceState {
            active: true,
            limit,
            target: None,
            snapshot: DecalTraceSnapshot::default(),
        };
    });
}

pub fn take() -> DecalTraceSnapshot {
    TRACE.with_borrow_mut(|t| {
        let state = std::mem::take(t);
        state.snapshot
    })
}

pub(super) fn override_budget() -> Option<usize> {
    TRACE.with_borrow(|t| t.active.then_some(t.limit))
}

pub(super) struct Record;

pub(super) fn enter_command(gbuffer: bool) -> Record {
    TRACE.with_borrow_mut(|t| {
        if t.active {
            t.target = Some(gbuffer);
        }
    });
    Record
}

impl Drop for Record {
    fn drop(&mut self) {
        TRACE.with_borrow_mut(|t| t.target = None);
    }
}

pub(super) fn mapped() {
    TRACE.with_borrow_mut(|t| {
        if let Some(target) = t.target {
            t.snapshot.maps[usize::from(target)] += 1;
        }
    });
}

pub(super) fn issued(gbuffer: bool, bucket: ApricotRenderBucket, index: usize) {
    TRACE.with_borrow_mut(|t| {
        if t.active {
            t.snapshot.submitted[usize::from(gbuffer)].push((bucket, index));
        }
    });
}
