use super::{
    SgClockHand, SgColorController, SgColorTimer, SgDoorOpenPose, SgRotationController,
    SgTransformController, SgTransformTimer, SgbTimelineData, TmfcKeyframe, TmfcTrack,
    sg_frames_to_sec,
};
use crate::assets::{read_f32, read_i32, read_u8, read_u16, read_u32};
use std::collections::HashMap;

/// Scans an `SGB1` file for its `SCN1` chunk offset instead of assuming offset `12`.
pub fn find_scn1_chunk(sgb_bytes: &[u8]) -> Option<usize> {
    if sgb_bytes.len() < 12 || sgb_bytes.get(0..4) != Some(b"SGB1") {
        return None;
    }
    let chunk_count = read_u32(sgb_bytes, 8).ok()? as usize;
    let mut pos = 12usize;
    for _ in 0..chunk_count {
        if pos + 8 > sgb_bytes.len() {
            break;
        }
        if sgb_bytes.get(pos..pos + 4) == Some(b"SCN1") {
            return Some(pos);
        }
        let sz = read_i32(sgb_bytes, pos + 4).unwrap_or(0);
        if sz <= 0 {
            break;
        }
        pos = pos.saturating_add(sz as usize);
    }
    // Fallback for synthetic test buffers with chunk_count == 0 and SCN1 directly at offset 12
    if sgb_bytes.get(12..16) == Some(b"SCN1") {
        return Some(12);
    }
    None
}

fn action_controller_table(data: &[u8], scn: usize) -> Option<(usize, usize)> {
    let scn_base = scn.checked_add(8)?;
    let off_act = read_i32(data, scn_base + 0x20).ok()?;
    if off_act <= 0 {
        return None;
    }
    let act = scn_base.checked_add_signed(off_act as isize)?;
    if act + 0x24 > data.len() {
        return None;
    }
    let lh_off = read_i32(data, act + 0x20).ok()?;
    if lh_off <= 0 {
        return None;
    }
    let lh = act.checked_add_signed(lh_off as isize)?;
    let (Ok(arr_off), Ok(ctrl_cnt)) = (read_i32(data, lh), read_i32(data, lh + 4)) else {
        return None;
    };
    if ctrl_cnt <= 0 {
        return None;
    }
    let arr = lh.checked_add_signed(arr_off as isize)?;
    Some((arr, (ctrl_cnt as usize).min(64)))
}

fn read_door_controller_params(data: &[u8], desc: usize) -> Option<(i32, i32, f32, f32)> {
    if desc + 0x30 > data.len() {
        return None;
    }
    let door_type = read_i32(data, desc + 0x14).unwrap_or(-1);
    let max_rotation = read_f32(data, desc + 0x1C).unwrap_or(0.0);
    let max_translation = read_f32(data, desc + 0x20).unwrap_or(0.0);
    let axis = read_i32(data, desc + 0x2C).unwrap_or(1);
    Some((door_type, axis, max_rotation, max_translation))
}

fn parse_door_controller(data: &[u8], desc: usize, out: &mut SgbTimelineData) {
    let Some((door_type, axis, max_rotation, max_translation)) =
        read_door_controller_params(data, desc)
    else {
        return;
    };
    for (off, is_secondary) in [
        (0x10usize, false),
        (0x11, true),
        (0x26, false),
        (0x27, true),
    ] {
        let tid = u32::from(read_u8(data, desc + off).unwrap_or(0));
        if tid != 0
            && let Some(pose) = SgDoorOpenPose::from_descriptor(
                door_type,
                axis,
                max_rotation,
                max_translation,
                is_secondary,
            )
        {
            out.tracks.entry(tid).or_default().door_open = Some(pose);
        }
    }
}

/// Returns `true` when the `.sgb` contains an enabled Type 1 `SGDoorActionController` descriptor
/// referencing at least one non-zero `BgPart` leaf ID with a valid open-state transform.
pub fn sgb_has_door_controller(data: &[u8]) -> bool {
    let Some(scn) = find_scn1_chunk(data) else {
        return false;
    };
    let Some((arr, count)) = action_controller_table(data, scn) else {
        return false;
    };
    for ci in 0..count {
        let Ok(d_off) = read_i32(data, arr + ci * 4) else {
            break;
        };
        let Some(desc) = arr.checked_add_signed(d_off as isize) else {
            continue;
        };
        if desc + 0x30 > data.len()
            || read_i32(data, desc).ok() != Some(1)
            || read_u8(data, desc + 4).unwrap_or(0) == 0
        {
            continue;
        }
        let Some((door_type, axis, max_rotation, max_translation)) =
            read_door_controller_params(data, desc)
        else {
            continue;
        };
        let has_leaf = [0x10usize, 0x11, 0x26, 0x27]
            .into_iter()
            .any(|off| read_u8(data, desc + off).unwrap_or(0) != 0);
        if has_leaf
            && SgDoorOpenPose::from_descriptor(
                door_type,
                axis,
                max_rotation,
                max_translation,
                false,
            )
            .is_some()
        {
            return true;
        }
    }
    false
}

/// Parses retail `SGActionController` pointer table (`ffxiv_dx11.exe` `0x14070468b..0x1407046d0`):
/// `scn_base + *(i32*)(scn_base + 0x20)` -> `act + *(i32*)(act + 0x20)` -> `arr` + `cnt`.
pub(super) fn parse_action_controllers(
    data: &[u8],
    scn: usize,
    state_index: u8,
    out: &mut SgbTimelineData,
) {
    let Some((arr, count)) = action_controller_table(data, scn) else {
        return;
    };

    for ci in 0..count {
        let Ok(d_off) = read_i32(data, arr + ci * 4) else {
            break;
        };
        let Some(desc) = arr.checked_add_signed(d_off as isize) else {
            continue;
        };
        if desc + 0x18 > data.len() {
            continue;
        }
        let Ok(ctrl_type) = read_i32(data, desc) else {
            continue;
        };
        let enabled = read_u8(data, desc + 4).unwrap_or(0) != 0;
        if !enabled {
            continue;
        }
        match ctrl_type {
            // Type 1: SGDoorActionController
            1 if state_index > 0 && desc + 0x30 <= data.len() => {
                parse_door_controller(data, desc, out);
            }
            // Type 2: SGRotationActionController
            2 if desc + 0x20 <= data.len() => {
                let target_id = u32::from(read_u8(data, desc + 0x10).unwrap_or(0));
                let axis = read_i32(data, desc + 0x14).unwrap_or(1);
                let period_frames = read_f32(data, desc + 0x18).unwrap_or(0.0);
                let ramp_frames = read_f32(data, desc + 0x1C).unwrap_or(0.0);
                if target_id != 0 && period_frames.is_finite() && period_frames.abs() > 1e-4 {
                    out.tracks.entry(target_id).or_default().rotation_ctrl =
                        Some(SgRotationController {
                            axis: axis.clamp(0, 2) as u8,
                            period_frames,
                            ramp_frames: if ramp_frames.is_finite() {
                                ramp_frames.max(0.0)
                            } else {
                                0.0
                            },
                        });
                }
            }
            // Type 4: SGClockActionController
            4 if desc + 0x12 <= data.len() => {
                let hour_id = u32::from(read_u8(data, desc + 0x10).unwrap_or(0));
                let min_id = u32::from(read_u8(data, desc + 0x11).unwrap_or(0));
                if hour_id != 0 {
                    out.tracks.entry(hour_id).or_default().clock_hand = Some(SgClockHand::Hour);
                }
                if min_id != 0 {
                    out.tracks.entry(min_id).or_default().clock_hand = Some(SgClockHand::Minute);
                }
            }
            // Type 5: SGTransformActionController
            5 if desc + 0x2C <= data.len() => {
                let t_off = read_i32(data, desc + 0x10).unwrap_or(0);
                let t_cnt = read_i32(data, desc + 0x14).unwrap_or(0).clamp(0, 16) as usize;
                let loop_anim = read_u8(data, desc + 0x18).unwrap_or(0) != 0;
                let tr_off = read_i32(data, desc + 0x20).unwrap_or(0);
                let rot_off = read_i32(data, desc + 0x24).unwrap_or(0);
                let scl_off = read_i32(data, desc + 0x28).unwrap_or(0);
                let translation = parse_transform_timer(data, desc, tr_off);
                let rotation = parse_transform_timer(data, desc, rot_off);
                let scale = parse_transform_timer(data, desc, scl_off);
                if (translation.is_some() || rotation.is_some() || scale.is_some())
                    && t_cnt > 0
                    && t_off > 0
                    && let Some(t_base) = desc.checked_add_signed(t_off as isize)
                    && t_base + t_cnt <= data.len()
                {
                    let ctrl = SgTransformController {
                        loop_anim,
                        translation,
                        rotation,
                        scale,
                    };
                    for &raw_id in &data[t_base..t_base + t_cnt] {
                        let tid = u32::from(raw_id);
                        if tid != 0 {
                            out.tracks.entry(tid).or_default().transform_ctrl = Some(ctrl);
                        }
                    }
                }
            }
            // Type 6: SGColorActionController (ActionController2 — coexists with types 1..5)
            6 if desc + 0x28 <= data.len() => {
                let t_off = read_i32(data, desc + 0x10).unwrap_or(0);
                let t_cnt = read_i32(data, desc + 0x14).unwrap_or(0).clamp(0, 16) as usize;
                let t1_off = read_i32(data, desc + 0x20).unwrap_or(0);
                let t2_off = read_i32(data, desc + 0x24).unwrap_or(0);
                let timer1 = parse_color_timer(data, desc, t1_off);
                let timer2 = parse_color_timer(data, desc, t2_off);
                if (timer1.is_some() || timer2.is_some())
                    && t_cnt > 0
                    && t_off > 0
                    && let Some(t_base) = desc.checked_add_signed(t_off as isize)
                    && t_base + t_cnt <= data.len()
                {
                    let ctrl = SgColorController { timer1, timer2 };
                    for &raw_id in &data[t_base..t_base + t_cnt] {
                        let tid = u32::from(raw_id);
                        if tid != 0 {
                            out.tracks.entry(tid).or_default().color_ctrl = Some(ctrl);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_transform_timer(data: &[u8], desc: usize, rel_off: i32) -> Option<SgTransformTimer> {
    if rel_off <= 0 {
        return None;
    }
    let tm = desc.checked_add_signed(rel_off as isize)?;
    if tm + 36 > data.len() || read_u8(data, tm).ok()? == 0 {
        return None;
    }
    let tx = read_f32(data, tm + 0x04).ok()?;
    let ty = read_f32(data, tm + 0x08).ok()?;
    let tz = read_f32(data, tm + 0x0C).ok()?;
    if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() {
        return None;
    }
    let random_range = read_f32(data, tm + 0x10).unwrap_or(0.0);
    let period1_frames = read_u32(data, tm + 0x14).ok()?;
    let period2_frames = read_u32(data, tm + 0x18).unwrap_or(0);
    let curve_mode = read_u32(data, tm + 0x1C).unwrap_or(0).min(3) as u8;
    let repeat_mode = read_u32(data, tm + 0x20).unwrap_or(0).min(2) as u8;
    Some(SgTransformTimer {
        target: [tx, ty, tz],
        random_range: if random_range.is_finite() {
            random_range
        } else {
            0.0
        },
        period1_sec: sg_frames_to_sec(period1_frames),
        period2_sec: sg_frames_to_sec(period2_frames),
        curve_mode,
        repeat_mode,
    })
}

fn parse_color_timer(data: &[u8], desc: usize, rel_off: i32) -> Option<SgColorTimer> {
    if rel_off <= 0 {
        return None;
    }
    let tm = desc.checked_add_signed(rel_off as isize)?;
    if tm + 60 > data.len() || read_u8(data, tm).ok()? == 0 {
        return None;
    }
    let color_mode = read_u8(data, tm + 0x01).unwrap_or(0) != 0;
    let scalar_mode = read_u8(data, tm + 0x14).unwrap_or(0) != 0;
    if !color_mode && !scalar_mode {
        return None;
    }
    let s_int = read_f32(data, tm + 0x08).unwrap_or(1.0);
    let e_int = read_f32(data, tm + 0x10).unwrap_or(1.0);
    let s_int = if s_int.is_finite() {
        s_int.max(0.0)
    } else {
        1.0
    };
    let e_int = if e_int.is_finite() {
        e_int.max(0.0)
    } else {
        1.0
    };
    // Retail `0x14079a040`: linear HDR intensity multiplier applied to linearized sRGB byte color.
    let start_linear = [
        (f32::from(data[tm + 4]) / 255.0).powi(2) * s_int,
        (f32::from(data[tm + 5]) / 255.0).powi(2) * s_int,
        (f32::from(data[tm + 6]) / 255.0).powi(2) * s_int,
    ];
    let end_linear = [
        (f32::from(data[tm + 12]) / 255.0).powi(2) * e_int,
        (f32::from(data[tm + 13]) / 255.0).powi(2) * e_int,
        (f32::from(data[tm + 14]) / 255.0).powi(2) * e_int,
    ];
    let start_scalar = read_f32(data, tm + 0x18).unwrap_or(1.0);
    let end_scalar = read_f32(data, tm + 0x1C).unwrap_or(1.0);
    let period_frames = read_u32(data, tm + 0x20).unwrap_or(30);
    let curve_mode = read_u32(data, tm + 0x24).unwrap_or(0).min(3) as u8;
    let ping_pong = read_u8(data, tm + 0x28).unwrap_or(0) != 0;
    Some(SgColorTimer {
        color_mode,
        scalar_mode,
        start_linear,
        end_linear,
        start_scalar: if start_scalar.is_finite() {
            start_scalar
        } else {
            1.0
        },
        end_scalar: if end_scalar.is_finite() {
            end_scalar
        } else {
            1.0
        },
        period_sec: sg_frames_to_sec(period_frames),
        curve_mode,
        ping_pong,
    })
}

pub(super) fn resolve_state_sub_id(sgb_bytes: &[u8], scn: usize, state_index: u8) -> Option<u32> {
    let off_act = read_i32(sgb_bytes, scn + 0x28).ok()?;
    if off_act > 0
        && let Some(act) = (scn + 8).checked_add_signed(off_act as isize)
        && act + 28 <= sgb_bytes.len()
    {
        let state_mode = read_i32(sgb_bytes, act + 24).unwrap_or(0);
        if state_mode == 3 {
            if state_index == 1 {
                let sid = sgb_bytes[act + 1];
                if sid != 0 {
                    return Some(u32::from(sid));
                }
            } else if state_index == 2 {
                let sid = sgb_bytes[act + 2];
                if sid != 0 {
                    return Some(u32::from(sid));
                }
            }
        }
        let slot = usize::from(state_index - 1);
        if slot < 16 {
            let sid = sgb_bytes[act + 5 + slot];
            if sid != 0 {
                return Some(u32::from(sid));
            }
        }
    }
    Some(u32::from(state_index))
}

pub(super) fn parse_tmfc(data: &[u8], node_start: usize, node_end: usize) -> Option<TmfcTrack> {
    let data_off = read_i32(data, node_start + 12).ok()?;
    let fcnt = read_i32(data, node_start + 16).ok()?.max(0) as usize;
    if fcnt == 0 {
        return None;
    }
    let base_off = (node_start + 12).checked_add_signed(data_off as isize)?;
    let mut rpos = base_off.checked_add(fcnt * 16)?;
    if rpos > node_end {
        return None;
    }
    let mut track = TmfcTrack::default();
    for fi in 0..fcnt {
        let e = base_off + fi * 16;
        let attr = read_u8(data, e + 4).ok()?;
        let rcnt = read_i32(data, e + 12).ok()?.max(0) as usize;
        let next_rpos = rpos.checked_add(rcnt * 24)?;
        if next_rpos > node_end {
            return None;
        }
        let mut curve = Vec::with_capacity(rcnt);
        for ri in 0..rcnt {
            let r = rpos + ri * 24;
            let interp = read_u32(data, r).unwrap_or(0);
            let time_frames = read_f32(data, r + 4).ok()?;
            let value = read_f32(data, r + 12).ok()?;
            let raw_in_tan = read_f32(data, r + 16).unwrap_or(0.0);
            let raw_out_tan = read_f32(data, r + 20).unwrap_or(0.0);
            if time_frames.is_finite() && value.is_finite() {
                curve.push(TmfcKeyframe {
                    interp,
                    time_sec: time_frames / 30.0,
                    value,
                    in_tangent: if raw_in_tan.is_finite() {
                        raw_in_tan * 30.0
                    } else {
                        0.0
                    },
                    out_tangent: if raw_out_tan.is_finite() {
                        raw_out_tan * 30.0
                    } else {
                        0.0
                    },
                });
            }
        }
        curve.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        match attr {
            64..=66 => track.pos[(attr - 64) as usize] = curve,
            67..=69 => track.rot_deg[(attr - 67) as usize] = curve,
            71..=73 => track.scale[(attr - 71) as usize] = curve,
            _ => {}
        }
        rpos = next_rpos;
    }
    if track.is_empty() { None } else { Some(track) }
}

pub(super) fn read_u16_list(
    data: &[u8],
    struct_start: usize,
    rel_off: i32,
    count: usize,
) -> Vec<u16> {
    if count == 0 {
        return Vec::new();
    }
    let Some(base) = struct_start.checked_add_signed(rel_off as isize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = base + i * 2;
        if let Ok(v) = read_u16(data, off) {
            out.push(v);
        } else {
            break;
        }
    }
    out
}

/// Extracts compact 12-byte member visibility override records (if present) per `SharedGroup`
/// instance ID in an `.lgb` or `.sgb` buffer, skipping 48-byte `SGOverriddenLight` blocks.
pub fn extract_shared_group_overrides(file_bytes: &[u8]) -> HashMap<u32, HashMap<u32, bool>> {
    let mut out = HashMap::new();
    let Some(magic) = file_bytes.get(0..4) else {
        return out;
    };
    if magic == b"SGB1" {
        let Some(scn) = find_scn1_chunk(file_bytes) else {
            return out;
        };
        for layer in
            crate::assets::sgb_directory::layer_offsets(file_bytes, scn, usize::MAX, usize::MAX)
        {
            collect_layer_sg_overrides(file_bytes, layer, &mut out);
        }
    } else if magic == b"LGB1" {
        let mut pos = 12usize;
        while pos + 24 <= file_bytes.len() {
            if file_bytes.get(pos..pos + 4) == Some(b"LGP1") {
                let csz = read_i32(file_bytes, pos + 4).unwrap_or(0);
                let arr = pos + 24;
                let cnt = read_i32(file_bytes, pos + 20).unwrap_or(0);
                for i in 0..cnt.max(0) as usize {
                    if let Ok(loff) = read_i32(file_bytes, arr + i * 4)
                        && let Some(layer_off) = arr.checked_add_signed(loff as isize)
                    {
                        collect_layer_sg_overrides(file_bytes, layer_off, &mut out);
                    }
                }
                pos += csz.max(8) as usize;
            } else {
                pos += 1;
            }
        }
    }
    out
}

fn collect_layer_sg_overrides(
    data: &[u8],
    layer_off: usize,
    out: &mut HashMap<u32, HashMap<u32, bool>>,
) {
    let (Ok(obj_rel), Ok(obj_cnt)) = (
        read_i32(data, layer_off + 8),
        read_i32(data, layer_off + 12),
    ) else {
        return;
    };
    let Some(obj_base) = layer_off.checked_add_signed(obj_rel as isize) else {
        return;
    };
    for k in 0..obj_cnt.max(0) as usize {
        let Ok(rel) = read_i32(data, obj_base + k * 4) else {
            break;
        };
        let Some(obj) = obj_base.checked_add_signed(rel as isize) else {
            continue;
        };
        if obj + 0x54 <= data.len()
            && read_i32(data, obj).ok() == Some(6)
            && let Ok(sg_id) = read_u32(data, obj + 4)
        {
            let sg = obj + 0x30;
            let ov_off = read_i32(data, sg + 0x08).unwrap_or(0);
            let ov_cnt = read_i32(data, sg + 0x0C).unwrap_or(0);
            let mp_off = read_i32(data, sg + 0x1C).unwrap_or(0);
            if ov_cnt > 0
                && ov_off > 0
                && mp_off > ov_off
                && (mp_off - ov_off) as usize == ov_cnt as usize * 12
                && let Some(rec_base) = sg.checked_add_signed(ov_off as isize)
            {
                let mut map = HashMap::new();
                for m in 0..ov_cnt as usize {
                    let rec = rec_base + m * 12;
                    if let (Ok(member_id), Ok(flags)) =
                        (read_u32(data, rec), read_u32(data, rec + 4))
                    {
                        if (flags & 0x04) != 0 {
                            map.insert(member_id, false);
                        } else if (flags & 0x08) != 0 {
                            map.insert(member_id, true);
                        }
                    }
                }
                if !map.is_empty() {
                    out.insert(sg_id, map);
                }
            }
        }
    }
}

/// Reads retail `SharedGroupStainInfo.DefaultStainIndex` from raw `.sgb` `SCN1` housing settings
/// (`SharedGroup::LoadSgbHousingData` `0x140703fb4..0x140704145`: `*(i32*)(SCN1_payload + 0x2c)` -> `byte[0]`).
pub fn extract_sgb_default_stain(sgb_bytes: &[u8]) -> u8 {
    sgb_housing_settings(sgb_bytes)
        .and_then(|s| s.first().copied())
        .unwrap_or(0)
}

/// SharedGroup::SetupHousingSettings (7.58 0x14070405F) copies the first
/// attribute byte to bit 0 of the placed group's housing flags.
pub fn sgb_receives_room_brightness(sgb_bytes: &[u8]) -> bool {
    let Some(settings) = sgb_housing_settings(sgb_bytes) else {
        return false;
    };
    let offset = read_i32(settings, 0x30)
        .ok()
        .and_then(|v| usize::try_from(v).ok());
    offset
        .filter(|&off| off != 0)
        .and_then(|off| settings.get(off))
        .is_some_and(|&byte| byte != 0)
}

fn sgb_housing_settings(sgb_bytes: &[u8]) -> Option<&[u8]> {
    let start = find_scn1_chunk(sgb_bytes)? + 8;
    let payload = sgb_bytes.get(start..)?;
    let offset = usize::try_from(read_i32(payload, 0x2c).ok()?).ok()?;
    (offset > 0).then(|| payload.get(offset..)).flatten()
}
