mod controllers;
mod initial_switch;
mod move_path;
mod parser;
mod timeline;

use crate::assets::{read_i32, read_u32};
use std::collections::{HashMap, HashSet};

pub use controllers::*;
pub use move_path::MovePathTrack;
pub use parser::{extract_sgb_default_stain, extract_shared_group_overrides};
pub use parser::{find_scn1_chunk, sgb_has_door_controller, sgb_receives_room_brightness};
use parser::{parse_action_controllers, resolve_state_sub_id};
pub use timeline::{BoolTrack, TmfcKeyframe, TmfcTrack};
use timeline::{TimelineApplySpec, apply_timeline};
pub use timeline::{TimelineNameKind, TimelineSlotSummary, inspect_timeline_slot};

#[derive(Clone, Debug, Default)]
pub struct SgbInitialState {
    pub visibility: HashMap<u32, bool>,
    pub light_active: HashMap<u32, bool>,
    pub vfx_active: HashMap<u32, bool>,
    pub vfx_trigger: HashMap<u32, u8>,
    pub child_sub_id: HashMap<u32, u32>,
    pub emissive_off: HashSet<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct DynamicNodeTrack {
    pub tmfc: Option<TmfcTrack>,
    pub tmfc_tracks: Vec<TmfcTrack>,
    pub transform_ctrl: Option<SgTransformController>,
    pub rotation_ctrl: Option<SgRotationController>,
    pub clock_hand: Option<SgClockHand>,
    pub color_ctrl: Option<SgColorController>,
    pub door_open: Option<SgDoorOpenPose>,
    pub emissive: Option<BoolTrack>,
    pub light_active: Option<BoolTrack>,
    pub visibility: Option<BoolTrack>,
    pub vfx_active: Option<BoolTrack>,
}

impl DynamicNodeTrack {
    pub fn has_any_track(&self) -> bool {
        self.tmfc.is_some()
            || !self.tmfc_tracks.is_empty()
            || self.transform_ctrl.is_some()
            || self.rotation_ctrl.is_some()
            || self.clock_hand.is_some()
            || self.color_ctrl.is_some()
            || self.door_open.is_some()
            || self.emissive.is_some()
            || self.light_active.is_some()
            || self.visibility.is_some()
            || self.vfx_active.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct SgbTimelineData {
    pub initial: SgbInitialState,
    pub tracks: HashMap<u32, DynamicNodeTrack>,
}

/// Evaluates `SCN1` auto-play timelines in an `.sgb` buffer so hidden parts,
/// emissive parts, and VFX spawn in their authentic default client state.
#[cfg(any(test, feature = "test-hooks"))]
pub fn evaluate_sgb_initial_state(sgb_bytes: &[u8]) -> SgbInitialState {
    evaluate_sgb_timelines_inner(sgb_bytes, 0, None, false, false).initial
}

/// Evaluates `SCN1` timelines AND `SGActionController` handlers in an `.sgb` buffer.
#[cfg(any(test, feature = "test-hooks"))]
pub fn evaluate_sgb_timelines(sgb_bytes: &[u8], state_index: u8) -> SgbTimelineData {
    evaluate_sgb_timelines_inner(sgb_bytes, state_index, None, true, false)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn evaluate_layout_timelines(
    sgb_bytes: &[u8],
    state_index: u8,
    placed_root: bool,
) -> SgbTimelineData {
    evaluate_sgb_timelines_inner(sgb_bytes, state_index, None, true, placed_root)
}

pub(crate) fn evaluate_layout_timelines_with_sub_id(
    sgb_bytes: &[u8],
    state_index: u8,
    forced_sub_id: Option<u32>,
    placed_root: bool,
) -> SgbTimelineData {
    evaluate_sgb_timelines_inner(sgb_bytes, state_index, forced_sub_id, true, placed_root)
}

fn evaluate_sgb_timelines_inner(
    sgb_bytes: &[u8],
    state_index: u8,
    forced_sub_id: Option<u32>,
    collect_tracks: bool,
    placed_root: bool,
) -> SgbTimelineData {
    let mut out = SgbTimelineData::default();
    let Some(scn) = find_scn1_chunk(sgb_bytes) else {
        return out;
    };
    if scn + 0x38 > sgb_bytes.len() {
        return out;
    }

    if collect_tracks {
        parse_action_controllers(sgb_bytes, scn, state_index, &mut out);
    }

    let Ok(off_tl) = read_i32(sgb_bytes, scn + 0x18) else {
        return out;
    };
    if off_tl <= 0 {
        return out;
    }

    let Some(tl_sec) = (scn + 8).checked_add_signed(off_tl as isize) else {
        return out;
    };
    let (Ok(t_off), Ok(t_cnt)) = (read_i32(sgb_bytes, tl_sec), read_i32(sgb_bytes, tl_sec + 4))
    else {
        return out;
    };
    if t_cnt <= 0 {
        return out;
    }
    let Some(tl_arr) = tl_sec.checked_add_signed(t_off as isize) else {
        return out;
    };

    if placed_root && state_index == 0 && forced_sub_id.is_none() {
        out.initial = initial_switch::placed_switch_state(sgb_bytes, scn, tl_arr, t_cnt as usize)
            .unwrap_or_default();
    }

    let target_sub_id = forced_sub_id.or_else(|| {
        (state_index > 0)
            .then(|| resolve_state_sub_id(sgb_bytes, scn, state_index))
            .flatten()
    });

    let mut matched_state_tl = false;
    for pass_state in [false, true] {
        for ti in 0..t_cnt as usize {
            let tp = tl_arr + ti * 0x2C;
            if tp + 0x2C > sgb_bytes.len() {
                break;
            }
            let sub_id = read_u32(sgb_bytes, tp).unwrap_or(0);
            let auto_play = sgb_bytes[tp + 0x20] != 0;
            let state_match = target_sub_id.is_some_and(|sid| sid == sub_id);
            if state_match {
                matched_state_tl = true;
            }
            let run_in_pass = if pass_state {
                state_match
            } else {
                auto_play && !state_match
            };
            if !run_in_pass {
                continue;
            }
            let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
            let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
            let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
            let loop_anim = sgb_bytes[tp + 0x21] != 0;
            apply_timeline(
                sgb_bytes,
                TimelineApplySpec {
                    tp,
                    inst_off,
                    inst_cnt,
                    tmb_off,
                    loop_anim,
                    forced_state: state_match && !auto_play,
                    collect_tracks,
                },
                &mut out,
            );
        }
    }

    if state_index > 0 && forced_sub_id.is_none() && !matched_state_tl {
        let fallback_idx = usize::from(state_index - 1);
        if fallback_idx < t_cnt as usize {
            let tp = tl_arr + fallback_idx * 0x2C;
            if tp + 0x2C <= sgb_bytes.len() && sgb_bytes[tp + 0x20] == 0 {
                let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
                let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
                let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
                let loop_anim = sgb_bytes[tp + 0x21] != 0;
                apply_timeline(
                    sgb_bytes,
                    TimelineApplySpec {
                        tp,
                        inst_off,
                        inst_cnt,
                        tmb_off,
                        loop_anim,
                        forced_state: true,
                        collect_tracks,
                    },
                    &mut out,
                );
            }
        }
    }

    out
}
