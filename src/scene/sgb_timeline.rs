use std::collections::{HashMap, HashSet};

use crate::assets::{read_i32, read_u16, read_u32};

#[derive(Clone, Debug, Default)]
pub struct SgbInitialState {
    pub visibility: HashMap<u32, bool>,
    pub light_active: HashMap<u32, bool>,
    pub vfx_active: HashMap<u32, bool>,
    pub emissive_off: HashSet<u32>,
}

/// Evaluates `AutoPlay` and default initial-state (`timeline_indices[0]` / `on_sub_id`)
/// timelines inside an `.sgb` buffer so mutually-exclusive ON/OFF furniture meshes, lights,
/// emissive parts, and VFX spawn in their authentic default client state.
pub fn evaluate_sgb_initial_state(sgb_bytes: &[u8]) -> SgbInitialState {
    let mut state = SgbInitialState::default();
    if sgb_bytes.len() < 0x50
        || sgb_bytes.get(0..4) != Some(b"SGB1")
        || sgb_bytes.get(12..16) != Some(b"SCN1")
    {
        return state;
    }

    let scn = 12usize;
    let Ok(off_tl) = read_i32(sgb_bytes, scn + 0x18) else {
        return state;
    };

    let Some(tl_sec) = (scn + 8).checked_add_signed(off_tl as isize) else {
        return state;
    };
    let (Ok(t_off), Ok(t_cnt)) = (read_i32(sgb_bytes, tl_sec), read_i32(sgb_bytes, tl_sec + 4))
    else {
        return state;
    };
    if t_cnt <= 0 {
        return state;
    }
    let Some(tl_arr) = tl_sec.checked_add_signed(t_off as isize) else {
        return state;
    };

    for ti in 0..t_cnt as usize {
        let tp = tl_arr + ti * 0x2C;
        if tp + 0x2C > sgb_bytes.len() {
            break;
        }
        let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
        let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
        let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
        let auto_play = sgb_bytes[tp + 0x20] != 0;
        let loop_anim = sgb_bytes[tp + 0x21] != 0;
        if auto_play {
            apply_timeline(sgb_bytes, tp, inst_off, inst_cnt, tmb_off, loop_anim, &mut state);
        }
    }

    state
}

#[derive(Clone, Copy)]
struct TmbCNode {
    tag: [u8; 4],
    time: u16,
    arg2: u32,
}

fn apply_timeline(
    data: &[u8],
    tp: usize,
    inst_off: i32,
    inst_cnt: usize,
    tmb_off: i32,
    loop_anim: bool,
    state: &mut SgbInitialState,
) {
    let Some(inst_base) = tp.checked_add_signed(inst_off as isize) else {
        return;
    };
    let Some(tmb_p) = tp.checked_add_signed(tmb_off as isize) else {
        return;
    };
    if tmb_p + 12 > data.len() || data.get(tmb_p..tmb_p + 4) != Some(b"TMLB") {
        return;
    }
    let node_count = read_u32(data, tmb_p + 8).unwrap_or(0) as usize;

    let mut tmac_map: HashMap<i32, Vec<u16>> = HashMap::new();
    let mut tmtr_map: HashMap<u16, Vec<u16>> = HashMap::new();
    let mut cnodes: HashMap<u16, TmbCNode> = HashMap::new();

    let mut p = tmb_p + 12;
    for _ in 0..node_count {
        if p + 8 > data.len() {
            break;
        }
        let tag: [u8; 4] = [data[p], data[p + 1], data[p + 2], data[p + 3]];
        let nsz = read_u32(data, p + 4).unwrap_or(0) as usize;
        if nsz < 8 || p + nsz > data.len() {
            break;
        }
        match &tag {
            b"TMAC" if nsz >= 28 => {
                let time = read_u16(data, p + 10).unwrap_or(0) as i32;
                let loff = read_i32(data, p + 20).unwrap_or(0);
                let lcnt = read_i32(data, p + 24).unwrap_or(0).max(0) as usize;
                let ids = read_u16_list(data, p + 8, loff, lcnt);
                tmac_map.entry(time).or_default().extend(ids);
            }
            b"TMTR" if nsz >= 24 => {
                let id = read_u16(data, p + 8).unwrap_or(0);
                let loff = read_i32(data, p + 12).unwrap_or(0);
                let lcnt = read_i32(data, p + 16).unwrap_or(0).max(0) as usize;
                let ids = read_u16_list(data, p + 8, loff, lcnt);
                tmtr_map.entry(id).or_default().extend(ids);
            }
            _ if tag[0] == b'C' && nsz >= 24 => {
                let nid = read_u16(data, p + 8).unwrap_or(0);
                let c_time = read_u16(data, p + 10).unwrap_or(0);
                let arg2 = read_u32(data, p + 20).unwrap_or(0);
                cnodes.insert(
                    nid,
                    TmbCNode {
                        tag,
                        time: c_time,
                        arg2,
                    },
                );
            }
            _ => {}
        }
        p += nsz;
    }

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
        let Some(tmtr_ids) = tmac_map.get(&tmac_time) else {
            continue;
        };
        let mut events = Vec::new();
        for &tr_id in tmtr_ids {
            if let Some(c_ids) = tmtr_map.get(&tr_id) {
                for &cid in c_ids {
                    if let Some(&cn) = cnodes.get(&cid) {
                        events.push(cn);
                    }
                }
            }
        }
        events.sort_by_key(|c| c.time);
        for ev in events {
            match &ev.tag {
                b"C019" => {
                    if ev.time == 0 {
                        state.visibility.insert(inst_id, (ev.arg2 & 0xFF) != 0);
                    }
                }
                b"C109" => {
                    if !loop_anim || ev.time == 0 {
                        state.light_active.insert(inst_id, (ev.arg2 & 0xFF) != 0);
                    }
                }
                b"C110" => {
                    if !loop_anim || ev.time == 0 {
                        if (ev.arg2 & 0xFF) == 0 {
                            state.emissive_off.insert(inst_id);
                        } else {
                            state.emissive_off.remove(&inst_id);
                        }
                    }
                }
                b"C058" => {
                    state.vfx_active.insert(inst_id, true);
                }
                b"C059" => {
                    if (ev.arg2 & 0xFF) == 1 && !loop_anim && ev.time == 0 {
                        state.vfx_active.insert(inst_id, false);
                    }
                }
                b"C140" => {
                    if !loop_anim && ev.time == 0 {
                        state.vfx_active.insert(inst_id, false);
                    }
                }
                _ => {}
            }
        }
    }
}

fn read_u16_list(data: &[u8], struct_start: usize, rel_off: i32, count: usize) -> Vec<u16> {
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
        let scn = 12usize;
        if file_bytes.get(scn..scn + 4) != Some(b"SCN1") {
            return out;
        }
        let (Ok(off_lg), Ok(num_lg)) = (
            read_i32(file_bytes, scn + 8),
            read_i32(file_bytes, scn + 12),
        ) else {
            return out;
        };
        let Some(lg_arr) = (scn + 8).checked_add_signed(off_lg as isize) else {
            return out;
        };
        for g in 0..num_lg.max(0) as usize {
            let lg = lg_arr + g * 16;
            let (Ok(loff_start), Ok(loff_cnt)) =
                (read_i32(file_bytes, lg + 8), read_i32(file_bytes, lg + 12))
            else {
                break;
            };
            let Some(arr) = lg.checked_add_signed(loff_start as isize) else {
                continue;
            };
            for i in 0..loff_cnt.max(0) as usize {
                let Ok(loff) = read_i32(file_bytes, arr + i * 4) else {
                    break;
                };
                if let Some(layer_off) = arr.checked_add_signed(loff as isize) {
                    collect_layer_sg_overrides(file_bytes, layer_off, &mut out);
                }
            }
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
    let (Ok(obj_rel), Ok(obj_cnt)) = (read_i32(data, layer_off + 8), read_i32(data, layer_off + 12))
    else {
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
                    if let (Ok(member_id), Ok(flags)) = (read_u32(data, rec), read_u32(data, rec + 4))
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
