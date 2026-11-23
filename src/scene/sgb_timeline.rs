use std::collections::{HashMap, HashSet};

use crate::assets::{read_f32, read_i32, read_u8, read_u16, read_u32};

#[derive(Clone, Debug, Default)]
pub struct SgbInitialState {
    pub visibility: HashMap<u32, bool>,
    pub light_active: HashMap<u32, bool>,
    pub vfx_active: HashMap<u32, bool>,
    pub emissive_off: HashSet<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct TmfcKeyframe {
    pub time_sec: f32,
    pub value: f32,
}

#[derive(Clone, Debug, Default)]
pub struct TmfcTrack {
    pub start_sec: f32,
    pub duration_sec: f32,
    pub loop_anim: bool,
    pub pos: [Vec<TmfcKeyframe>; 3],
    pub rot_deg: [Vec<TmfcKeyframe>; 3],
    pub scale: [Vec<TmfcKeyframe>; 3],
}

impl TmfcTrack {
    pub fn is_empty(&self) -> bool {
        self.pos.iter().all(Vec::is_empty)
            && self.rot_deg.iter().all(Vec::is_empty)
            && self.scale.iter().all(Vec::is_empty)
    }

    pub fn has_motion(&self) -> bool {
        self.pos.iter().any(|c| c.len() > 1)
            || self.rot_deg.iter().any(|c| c.len() > 1)
            || self.scale.iter().any(|c| c.len() > 1)
    }

    pub fn max_time_sec(&self) -> f32 {
        let mut m = 0.0f32;
        for c in self
            .pos
            .iter()
            .chain(self.rot_deg.iter())
            .chain(self.scale.iter())
        {
            if let Some(last) = c.last() {
                m = m.max(last.time_sec);
            }
        }
        m
    }

    pub fn eval(
        &self,
        elapsed_sec: f32,
        fallback_pos: [f32; 3],
        fallback_rot_rad: [f32; 3],
        fallback_scale: [f32; 3],
    ) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let mut t = (elapsed_sec - self.start_sec).max(0.0);
        if self.duration_sec > 1e-4 {
            if self.loop_anim {
                t = t.rem_euclid(self.duration_sec);
            } else {
                t = t.min(self.duration_sec);
            }
        }
        let p = [
            eval_curve(&self.pos[0], t, fallback_pos[0]),
            eval_curve(&self.pos[1], t, fallback_pos[1]),
            eval_curve(&self.pos[2], t, fallback_pos[2]),
        ];
        let r = [
            eval_curve_deg_or_rad(&self.rot_deg[0], t, fallback_rot_rad[0]),
            eval_curve_deg_or_rad(&self.rot_deg[1], t, fallback_rot_rad[1]),
            eval_curve_deg_or_rad(&self.rot_deg[2], t, fallback_rot_rad[2]),
        ];
        let s = [
            eval_curve(&self.scale[0], t, fallback_scale[0]),
            eval_curve(&self.scale[1], t, fallback_scale[1]),
            eval_curve(&self.scale[2], t, fallback_scale[2]),
        ];
        (p, r, s)
    }
}

fn eval_curve(keys: &[TmfcKeyframe], t: f32, fallback: f32) -> f32 {
    let Some(first) = keys.first() else {
        return fallback;
    };
    if t <= first.time_sec || keys.len() == 1 {
        return first.value;
    }
    let last = keys[keys.len() - 1];
    if t >= last.time_sec {
        return last.value;
    }
    let idx = keys.partition_point(|k| k.time_sec <= t);
    let a = keys[idx.saturating_sub(1)];
    let b = keys[idx.min(keys.len() - 1)];
    let dt = b.time_sec - a.time_sec;
    if dt > 1e-6 {
        a.value + (b.value - a.value) * ((t - a.time_sec) / dt).clamp(0.0, 1.0)
    } else {
        b.value
    }
}

fn eval_curve_deg_or_rad(keys: &[TmfcKeyframe], t: f32, fallback_rad: f32) -> f32 {
    if keys.is_empty() {
        fallback_rad
    } else {
        eval_curve(keys, t, 0.0).to_radians()
    }
}

#[derive(Clone, Debug, Default)]
pub struct BoolTrack {
    pub duration_sec: f32,
    pub loop_anim: bool,
    pub keys: Vec<(f32, bool)>,
}

impl BoolTrack {
    pub fn eval(&self, elapsed_sec: f32, default_val: bool) -> bool {
        let Some(&(first_t, _)) = self.keys.first() else {
            return default_val;
        };
        let mut t = elapsed_sec.max(0.0);
        if self.duration_sec > 1e-4 {
            if self.loop_anim {
                t = t.rem_euclid(self.duration_sec);
            } else {
                t = t.min(self.duration_sec);
            }
        }
        if t + 1e-5 < first_t {
            return default_val;
        }
        let mut cur = default_val;
        for &(kt, kv) in &self.keys {
            if kt <= t + 1e-5 {
                cur = kv;
            } else {
                break;
            }
        }
        cur
    }
}

#[derive(Clone, Debug, Default)]
pub struct DynamicNodeTrack {
    pub tmfc: Option<TmfcTrack>,
    pub emissive: Option<BoolTrack>,
    pub light_active: Option<BoolTrack>,
    pub visibility: Option<BoolTrack>,
}

#[derive(Clone, Debug, Default)]
pub struct SgbTimelineData {
    pub initial: SgbInitialState,
    pub tracks: HashMap<u32, DynamicNodeTrack>,
}

/// Evaluates `SCN1` auto-play timelines in an `.sgb` buffer so hidden parts,
/// emissive parts, and VFX spawn in their authentic default client state.
pub fn evaluate_sgb_initial_state(sgb_bytes: &[u8]) -> SgbInitialState {
    evaluate_sgb_timelines_inner(sgb_bytes, 0, false).initial
}

/// Evaluates `SCN1` timelines (both initial state and dynamic looping/state tracks) in an `.sgb` buffer.
pub fn evaluate_sgb_timelines(sgb_bytes: &[u8], state_index: u8) -> SgbTimelineData {
    evaluate_sgb_timelines_inner(sgb_bytes, state_index, true)
}

fn evaluate_sgb_timelines_inner(
    sgb_bytes: &[u8],
    state_index: u8,
    collect_tracks: bool,
) -> SgbTimelineData {
    let mut out = SgbTimelineData::default();
    if sgb_bytes.len() < 0x50
        || sgb_bytes.get(0..4) != Some(b"SGB1")
        || sgb_bytes.get(12..16) != Some(b"SCN1")
    {
        return out;
    }

    let scn = 12usize;
    let Ok(off_tl) = read_i32(sgb_bytes, scn + 0x18) else {
        return out;
    };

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

    let target_sub_id = if state_index > 0 {
        resolve_state_sub_id(sgb_bytes, scn, state_index)
    } else {
        None
    };

    let mut matched_state_tl = false;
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
        if !auto_play && !state_match {
            continue;
        }
        let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
        let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
        let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
        let loop_anim = sgb_bytes[tp + 0x21] != 0;
        apply_timeline(
            sgb_bytes,
            tp,
            inst_off,
            inst_cnt,
            tmb_off,
            loop_anim,
            state_match && !auto_play,
            collect_tracks,
            &mut out,
        );
    }

    if state_index > 0 && !matched_state_tl {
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
                    tp,
                    inst_off,
                    inst_cnt,
                    tmb_off,
                    loop_anim,
                    true,
                    collect_tracks,
                    &mut out,
                );
            }
        }
    }

    out
}

fn resolve_state_sub_id(sgb_bytes: &[u8], scn: usize, state_index: u8) -> Option<u32> {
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

#[derive(Clone, Copy)]
enum ParsedTmbNode {
    Control {
        tag: [u8; 4],
        time: u16,
        arg2: u32,
    },
    ModelAnim {
        time: u16,
        duration: i32,
        tmfc_id: i32,
    },
}

impl ParsedTmbNode {
    fn time(&self) -> u16 {
        match *self {
            Self::Control { time, .. } => time,
            Self::ModelAnim { time, .. } => time,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_timeline(
    data: &[u8],
    tp: usize,
    inst_off: i32,
    inst_cnt: usize,
    tmb_off: i32,
    loop_anim: bool,
    forced_state: bool,
    collect_tracks: bool,
    out: &mut SgbTimelineData,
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
    let tmb_size = read_u32(data, tmb_p + 4).unwrap_or(0) as usize;
    let tmb_end = if tmb_size >= 12 {
        tmb_p.saturating_add(tmb_size).min(data.len())
    } else {
        data.len()
    };
    let node_count = read_u32(data, tmb_p + 8).unwrap_or(0) as usize;

    let mut timeline_dur_frames: u16 = 0;
    let mut tmac_map: HashMap<i32, Vec<u16>> = HashMap::new();
    let mut tmtr_map: HashMap<u16, Vec<u16>> = HashMap::new();
    let mut nodes: HashMap<u16, ParsedTmbNode> = HashMap::new();
    let mut tmfcs: HashMap<u16, TmfcTrack> = HashMap::new();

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
            b"TMDH" if nsz >= 16 => {
                timeline_dur_frames = read_u16(data, p + 12).unwrap_or(0);
            }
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
            b"TMFC" if collect_tracks && nsz >= 20 => {
                let id = read_u16(data, p + 8).unwrap_or(0);
                if let Some(parsed) = parse_tmfc(data, p, tmb_end) {
                    tmfcs.insert(id, parsed);
                }
            }
            b"C013" if collect_tracks && nsz >= 28 => {
                let nid = read_u16(data, p + 8).unwrap_or(0);
                let c_time = read_u16(data, p + 10).unwrap_or(0);
                let duration = read_i32(data, p + 12).unwrap_or(0);
                let tmfc_id = read_i32(data, p + 20).unwrap_or(-1);
                nodes.insert(
                    nid,
                    ParsedTmbNode::ModelAnim {
                        time: c_time,
                        duration,
                        tmfc_id,
                    },
                );
            }
            _ if tag[0] == b'C' && nsz >= 24 => {
                let nid = read_u16(data, p + 8).unwrap_or(0);
                let c_time = read_u16(data, p + 10).unwrap_or(0);
                let arg2 = read_u32(data, p + 20).unwrap_or(0);
                nodes.insert(
                    nid,
                    ParsedTmbNode::Control {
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

    let timeline_dur_sec = f32::from(timeline_dur_frames) / 30.0;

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
                    if let Some(&cn) = nodes.get(&cid) {
                        events.push(cn);
                    }
                }
            }
        }
        events.sort_by_key(ParsedTmbNode::time);

        let mut c019_keys = Vec::new();
        let mut c109_keys = Vec::new();
        let mut c110_keys = Vec::new();
        let mut tmfc_track: Option<TmfcTrack> = None;

        for ev in events {
            match ev {
                ParsedTmbNode::ModelAnim {
                    time,
                    duration,
                    tmfc_id,
                } => {
                    if collect_tracks
                        && let Ok(tid) = u16::try_from(tmfc_id)
                        && let Some(raw) = tmfcs.get(&tid)
                    {
                        let mut track = raw.clone();
                        track.start_sec = f32::from(time) / 30.0;
                        track.loop_anim = loop_anim;
                        let fallback_dur = if timeline_dur_sec > 0.0 {
                            timeline_dur_sec
                        } else {
                            track.max_time_sec()
                        };
                        track.duration_sec = if duration > 0 {
                            (duration as f32 / 30.0).max(track.max_time_sec())
                        } else {
                            fallback_dur.max(track.max_time_sec())
                        };
                        if track.has_motion() || forced_state {
                            tmfc_track = Some(track);
                        }
                    }
                }
                ParsedTmbNode::Control { tag, time, arg2 } => {
                    let t_sec = f32::from(time) / 30.0;
                    let val = (arg2 & 0xFF) != 0;
                    match &tag {
                        b"C019" => {
                            if time == 0 || forced_state {
                                out.initial.visibility.insert(inst_id, val);
                            }
                            if collect_tracks {
                                c019_keys.push((t_sec, val));
                            }
                        }
                        b"C109" => {
                            if !loop_anim || time == 0 {
                                out.initial.light_active.insert(inst_id, val);
                            }
                            if collect_tracks {
                                c109_keys.push((t_sec, val));
                            }
                        }
                        b"C110" => {
                            if !loop_anim || time == 0 {
                                if !val {
                                    out.initial.emissive_off.insert(inst_id);
                                } else {
                                    out.initial.emissive_off.remove(&inst_id);
                                }
                            }
                            if collect_tracks {
                                c110_keys.push((t_sec, val));
                            }
                        }
                        b"C058" => {
                            out.initial.vfx_active.insert(inst_id, true);
                        }
                        b"C059" => {
                            if (arg2 & 0xFF) == 1 && !loop_anim && time == 0 {
                                out.initial.vfx_active.insert(inst_id, false);
                            }
                        }
                        b"C140" => {
                            if !loop_anim && time == 0 {
                                out.initial.vfx_active.insert(inst_id, false);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        if collect_tracks {
            let make_bool_track = |keys: Vec<(f32, bool)>| -> Option<BoolTrack> {
                if keys.len() > 1 || (forced_state && !keys.is_empty()) {
                    let last_t = keys.last().map(|k| k.0).unwrap_or(0.0);
                    Some(BoolTrack {
                        duration_sec: timeline_dur_sec.max(last_t),
                        loop_anim,
                        keys,
                    })
                } else {
                    None
                }
            };
            let vis = make_bool_track(c019_keys);
            let light = make_bool_track(c109_keys);
            let emissive = make_bool_track(c110_keys);
            if tmfc_track.is_some() || vis.is_some() || light.is_some() || emissive.is_some() {
                let entry = out.tracks.entry(inst_id).or_default();
                if let Some(t) = tmfc_track {
                    entry.tmfc = Some(t);
                }
                if let Some(v) = vis {
                    entry.visibility = Some(v);
                }
                if let Some(l) = light {
                    entry.light_active = Some(l);
                }
                if let Some(e) = emissive {
                    entry.emissive = Some(e);
                }
            }
        }
    }
}

fn parse_tmfc(data: &[u8], node_start: usize, node_end: usize) -> Option<TmfcTrack> {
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
            let time_frames = read_f32(data, r + 4).ok()?;
            let value = read_f32(data, r + 12).ok()?;
            if time_frames.is_finite() && value.is_finite() {
                curve.push(TmfcKeyframe {
                    time_sec: time_frames / 30.0,
                    value,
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

/// Reads retail `SharedGroupStainInfo.DefaultStainIndex` from raw `.sgb` `SCN1` housing settings
/// (`SharedGroup::LoadSgbHousingData` `0x140703fb4..0x140704145`: `*(i32*)(SCN1_payload + 0x2c)` -> `byte[0]`).
pub fn extract_sgb_default_stain(sgb_bytes: &[u8]) -> u8 {
    if sgb_bytes.len() < 12 || &sgb_bytes[0..4] != b"SGB1" {
        return 0;
    }
    let chunk_count = read_u32(sgb_bytes, 8).unwrap_or(0) as usize;
    let mut pos = 12usize;
    for _ in 0..chunk_count {
        if pos + 8 > sgb_bytes.len() {
            break;
        }
        let magic = &sgb_bytes[pos..pos + 4];
        let sz = read_i32(sgb_bytes, pos + 4).unwrap_or(0);
        if magic == b"SCN1" {
            let scn_payload = pos + 8;
            let extra_off = read_i32(sgb_bytes, scn_payload + 0x2c).unwrap_or(0);
            if extra_off > 0 {
                return scn_payload
                    .checked_add(extra_off as usize)
                    .and_then(|o| sgb_bytes.get(o).copied())
                    .unwrap_or(0);
            }
            return 0;
        }
        if sz <= 0 {
            break;
        }
        pos = pos.saturating_add(sz as usize);
    }
    0
}
