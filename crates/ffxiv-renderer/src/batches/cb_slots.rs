//! Device-free planning of per-stage constant-buffer bindings.
//!
//! [`next_cb_bind_op`] walks a stage's desired bindings against the cached state and yields the
//! binding calls still needed: one `*SetConstantBuffers1` per range slot, and one legacy
//! `*SetConstantBuffers` per run of whole-buffer slots. `bind_cache::apply_cb_stage_bindings`
//! issues them.

use std::ffi::c_void;
use std::ptr::null_mut;

/// Cached pointer value that matches no real binding.
pub(super) const UNKNOWN_PTR: usize = usize::MAX;

/// Last binding of one constant-buffer slot: `num == 0` means a whole-buffer legacy binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CbSlotState {
    pub(super) ptr: usize,
    pub(super) first: u32,
    pub(super) num: u32,
}

impl CbSlotState {
    pub(crate) const UNKNOWN: Self = Self {
        ptr: UNKNOWN_PTR,
        first: 0,
        num: 0,
    };
}

impl Default for CbSlotState {
    fn default() -> Self {
        Self::UNKNOWN
    }
}

/// Desired constant buffers of one shader stage: `nums[slot] > 0` binds a D3D11.1 range,
/// `0` the whole buffer (or nothing for a null pointer).
pub(crate) struct CbStageBindings<const N: usize> {
    pub(crate) raws: [*mut c_void; N],
    pub(crate) firsts: [u32; N],
    pub(crate) nums: [u32; N],
    pub(crate) max_slot: usize,
}

impl<const N: usize> CbStageBindings<N> {
    pub(crate) const EMPTY: Self = Self {
        raws: [null_mut::<c_void>(); N],
        firsts: [0u32; N],
        nums: [0u32; N],
        max_slot: 0,
    };

    /// Whether any slot asks for a range binding.
    pub(crate) fn has_ranges(&self) -> bool {
        self.nums[..self.max_slot].iter().any(|&n| n > 0)
    }

    /// The state `slot` ends up in. Without range support (`ranges_ok == false`) a range slot
    /// falls back to its whole buffer: a hang guard, not a correct substitute, because a ring
    /// window at a non-zero offset is then read from offset 0.
    fn effective(&self, slot: usize, ranges_ok: bool) -> CbSlotState {
        let ptr = self.raws[slot] as usize;
        let num = self.nums[slot];
        if num > 0 && ranges_ok {
            CbSlotState {
                ptr,
                first: self.firsts[slot],
                num,
            }
        } else {
            CbSlotState {
                ptr,
                first: 0,
                num: 0,
            }
        }
    }
}

/// One binding call planned by [`next_cb_bind_op`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CbBindOp {
    /// Bind `slot` as a range through `*SetConstantBuffers1`.
    Range(usize),
    /// Bind the whole buffers of `start..end` through one `*SetConstantBuffers` call.
    Whole { start: usize, end: usize },
}

/// Next binding call needed from `*slot` on, updating `cache_slots` as if it were issued.
/// Every returned op advances `*slot` by at least one, so the caller's loop always ends.
pub(crate) fn next_cb_bind_op<const N: usize>(
    bindings: &CbStageBindings<N>,
    ranges_ok: bool,
    cache_slots: &mut [CbSlotState; N],
    slot: &mut usize,
) -> Option<CbBindOp> {
    while *slot < bindings.max_slot {
        let start = *slot;
        let desired = bindings.effective(start, ranges_ok);
        *slot += 1;
        if cache_slots[start] == desired {
            continue;
        }
        cache_slots[start] = desired;
        if desired.num > 0 {
            return Some(CbBindOp::Range(start));
        }
        while *slot < bindings.max_slot {
            let next = bindings.effective(*slot, ranges_ok);
            if next.num > 0 || cache_slots[*slot] == next {
                break;
            }
            cache_slots[*slot] = next;
            *slot += 1;
        }
        return Some(CbBindOp::Whole { start, end: *slot });
    }
    None
}
