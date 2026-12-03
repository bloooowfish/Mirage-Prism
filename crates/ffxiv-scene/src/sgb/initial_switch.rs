use crate::assets::read_i32;
use std::collections::HashMap;

use super::{SgbInitialState, SgbTimelineData, TimelineApplySpec, apply_timeline};

/// Furnishings with two indexed, non-autoplay timelines can describe a switch. Select the first
/// authored slot only for a recognizable pair; other handlers retain their own initial state.
pub(super) fn placed_switch_state(
    bytes: &[u8],
    scn: usize,
    timelines: usize,
    count: usize,
) -> Option<SgbInitialState> {
    let offset = read_i32(bytes, scn + 0x28).ok()?;
    if offset <= 0 {
        return None;
    }
    let action = (scn + 8).checked_add_signed(offset as isize)?;
    let slots = bytes.get(action + 5..action + 21)?;
    if read_i32(bytes, action + 24).ok()? != 1
        || slots[0] == 0
        || slots[1] == 0
        || slots[0] == slots[1]
        || slots[2..].iter().any(|&id| id != 0)
    {
        return None;
    }
    let table = bytes.get(timelines..timelines.checked_add(count.checked_mul(0x2c)?)?)?;
    let locate = |id: u8| {
        table
            .chunks_exact(0x2c)
            .position(|row| {
                row[0x20] == 0
                    && u32::from_le_bytes([row[0], row[1], row[2], row[3]]) == u32::from(id)
            })
            .map(|index| timelines + index * 0x2c)
    };
    let first = locate(slots[0])?;
    let second = locate(slots[1])?;
    let a = frame_zero(bytes, first)?;
    // Some authored switches have generic timeline names. Require their frame-zero controls
    // to disagree on the same member, rather than treating arbitrary indexed actions as switches.
    let named = matches!(
        (timeline_name(bytes, first), timeline_name(bytes, second)),
        (Some(b"off" | b"of"), Some(b"on")) | (Some(b"on"), Some(b"off" | b"of"))
    );
    if named {
        return Some(a);
    }
    let b = frame_zero(bytes, second)?;
    let opposite = |x: &HashMap<u32, bool>, y: &HashMap<u32, bool>| {
        x.iter()
            .any(|(id, state)| y.get(id).is_some_and(|other| other != state))
    };
    let opposite_u8 = |x: &HashMap<u32, u8>, y: &HashMap<u32, u8>| {
        x.iter()
            .any(|(id, state)| y.get(id).is_some_and(|other| other != state))
    };
    let opposite_u32 = |x: &HashMap<u32, u32>, y: &HashMap<u32, u32>| {
        x.iter()
            .any(|(id, state)| y.get(id).is_some_and(|other| other != state))
    };
    (opposite(&a.light_active, &b.light_active)
        || opposite(&a.vfx_active, &b.vfx_active)
        || opposite(&a.visibility, &b.visibility)
        || opposite_u8(&a.vfx_trigger, &b.vfx_trigger)
        || opposite_u32(&a.child_sub_id, &b.child_sub_id)
        || a.emissive_off != b.emissive_off)
        .then_some(a)
}

fn timeline_name(bytes: &[u8], tp: usize) -> Option<&[u8]> {
    let pos = tp.checked_add_signed(read_i32(bytes, tp + 4).ok()? as isize)?;
    let tail = bytes.get(pos..)?;
    tail.get(..tail.iter().position(|&c| c == 0)?)
}

fn frame_zero(bytes: &[u8], tp: usize) -> Option<SgbInitialState> {
    let mut timeline = SgbTimelineData::default();
    apply_timeline(
        bytes,
        TimelineApplySpec {
            tp,
            inst_off: read_i32(bytes, tp + 8).ok()?,
            inst_cnt: usize::try_from(read_i32(bytes, tp + 12).ok()?).ok()?,
            tmb_off: read_i32(bytes, tp + 20).ok()?,
            loop_anim: *bytes.get(tp + 0x21)? != 0,
            forced_state: false,
            collect_tracks: false,
        },
        &mut timeline,
    );
    Some(timeline.initial)
}
