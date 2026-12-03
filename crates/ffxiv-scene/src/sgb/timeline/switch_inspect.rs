use std::collections::HashMap;

use super::decode::{ParsedTmbNode, TimelineNodes};
use crate::assets::{read_i32, read_u32};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineNameKind {
    Off,
    On,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct TimelineSlotSummary {
    pub auto_play: bool,
    pub name_kind: TimelineNameKind,
    pub light: HashMap<u32, bool>,
    pub emissive: HashMap<u32, bool>,
    pub vfx: HashMap<u32, bool>,
    pub visibility: HashMap<u32, bool>,
}

fn classify_timeline_name(data: &[u8], tp: usize) -> TimelineNameKind {
    let Ok(rel) = read_i32(data, tp + 4) else {
        return TimelineNameKind::Other;
    };
    let Some(pos) = tp.checked_add_signed(rel as isize) else {
        return TimelineNameKind::Other;
    };
    let Some(tail) = data.get(pos..) else {
        return TimelineNameKind::Other;
    };
    let Some(end) = tail.iter().position(|&c| c == 0) else {
        return TimelineNameKind::Other;
    };
    let name = &tail[..end];
    if name.eq_ignore_ascii_case(b"off") || name.eq_ignore_ascii_case(b"of") {
        TimelineNameKind::Off
    } else if name.eq_ignore_ascii_case(b"on") {
        TimelineNameKind::On
    } else {
        TimelineNameKind::Other
    }
}

fn record_summary_event(summary: &mut TimelineSlotSummary, inst_id: u32, event: ParsedTmbNode) {
    let ParsedTmbNode::Control { tag, time, arg2 } = event else {
        return;
    };
    let val = (arg2 & 0xFF) != 0;
    match &tag {
        b"C109" => {
            summary.light.insert(inst_id, val);
        }
        b"C110" => {
            summary.emissive.insert(inst_id, val);
        }
        b"C058" => {
            summary.vfx.insert(inst_id, true);
        }
        b"C059" if (arg2 & 0xFF) == 1 => {
            if time == 0 || !summary.vfx.get(&inst_id).copied().unwrap_or(false) {
                summary.vfx.insert(inst_id, false);
            }
        }
        b"C140" => {
            if time == 0 || !summary.vfx.get(&inst_id).copied().unwrap_or(false) {
                summary.vfx.insert(inst_id, false);
            }
        }
        b"C019" | b"C104" => {
            summary.visibility.insert(inst_id, val);
        }
        _ => {}
    }
}

/// Summarizes an indexed `SCN1` timeline slot for catalog switch-polarity classification.
pub fn inspect_timeline_slot(
    data: &[u8],
    scn: usize,
    target_sub_id: u8,
) -> Option<TimelineSlotSummary> {
    let scn_base = scn.checked_add(8)?;
    let off_tl = read_i32(data, scn.checked_add(0x18)?).ok()?;
    if off_tl <= 0 {
        return None;
    }
    let tl_sec = scn_base.checked_add(usize::try_from(off_tl).ok()?)?;
    let arr_rel = read_i32(data, tl_sec).ok()?;
    let count = usize::try_from(read_i32(data, tl_sec.checked_add(4)?).ok()?).ok()?;
    let tl_arr = tl_sec.checked_add_signed(arr_rel as isize)?;

    let mut target_tp = None;
    for i in 0..count {
        let tp = tl_arr.checked_add(i.checked_mul(0x2C)?)?;
        if tp.checked_add(0x2C)? > data.len() {
            break;
        }
        if read_u32(data, tp).ok()? == u32::from(target_sub_id) {
            target_tp = Some(tp);
            break;
        }
    }
    let tp = target_tp?;
    let mut summary = TimelineSlotSummary {
        auto_play: data[tp + 0x20] != 0,
        name_kind: classify_timeline_name(data, tp),
        ..TimelineSlotSummary::default()
    };
    let inst_off = read_i32(data, tp + 8).ok()?;
    let inst_cnt = usize::try_from(read_i32(data, tp + 12).ok()?).ok()?;
    let tmb_off = read_i32(data, tp + 20).ok()?;
    let inst_base = tp.checked_add_signed(inst_off as isize)?;
    let tmb_p = tp.checked_add_signed(tmb_off as isize)?;
    let Some(parsed) = TimelineNodes::decode(data, tmb_p, false) else {
        return Some(summary);
    };
    for j in 0..inst_cnt {
        let rec = inst_base + j * 8;
        if rec + 8 > data.len() {
            break;
        }
        let Ok(tmac_time) = read_i32(data, rec) else {
            break;
        };
        let Ok(inst_id) = read_u32(data, rec + 4) else {
            break;
        };
        for event in parsed.events(tmac_time) {
            record_summary_event(&mut summary, inst_id, event);
        }
    }
    Some(summary)
}
