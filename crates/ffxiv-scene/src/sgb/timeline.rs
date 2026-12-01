use super::SgbTimelineData;
use super::parser::{parse_tmfc, read_u16_list};
use crate::assets::{read_i32, read_u16, read_u32};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct TmfcKeyframe {
    pub interp: u32,
    pub time_sec: f32,
    pub value: f32,
    pub in_tangent: f32,
    pub out_tangent: f32,
}

#[derive(Clone, Debug)]
pub struct TmfcTrack {
    pub start_sec: f32,
    pub duration_sec: f32,
    pub loop_anim: bool,
    pub hold_end_pose: bool,
    /// Bitmask from `C013.placement`: bit 0 = pos, bit 1 = rot, bit 2 = scale.
    pub channel_mask: u8,
    pub pos: [Vec<TmfcKeyframe>; 3],
    pub rot_deg: [Vec<TmfcKeyframe>; 3],
    pub scale: [Vec<TmfcKeyframe>; 3],
}

impl Default for TmfcTrack {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            duration_sec: 0.0,
            loop_anim: false,
            hold_end_pose: false,
            channel_mask: 0x07,
            pos: Default::default(),
            rot_deg: Default::default(),
            scale: Default::default(),
        }
    }
}

impl TmfcTrack {
    pub fn is_empty(&self) -> bool {
        self.pos.iter().all(Vec::is_empty)
            && self.rot_deg.iter().all(Vec::is_empty)
            && self.scale.iter().all(Vec::is_empty)
    }

    pub fn has_motion(&self) -> bool {
        let pos_m = (self.channel_mask & 0x01) != 0 && self.pos.iter().any(|c| c.len() > 1);
        let rot_m = (self.channel_mask & 0x02) != 0 && self.rot_deg.iter().any(|c| c.len() > 1);
        let scl_m = (self.channel_mask & 0x04) != 0 && self.scale.iter().any(|c| c.len() > 1);
        pos_m || rot_m || scl_m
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
        if !self.hold_end_pose && elapsed_sec + 1e-5 < self.start_sec {
            return (fallback_pos, fallback_rot_rad, fallback_scale);
        }
        let t = if self.hold_end_pose {
            self.duration_sec.max(self.max_time_sec())
        } else {
            let local = (elapsed_sec - self.start_sec).max(0.0);
            if self.duration_sec > 1e-4 {
                if self.loop_anim {
                    local.rem_euclid(self.duration_sec)
                } else {
                    local.min(self.duration_sec)
                }
            } else {
                local
            }
        };
        let p = if (self.channel_mask & 0x01) != 0 {
            [
                eval_curve(&self.pos[0], t, fallback_pos[0]),
                eval_curve(&self.pos[1], t, fallback_pos[1]),
                eval_curve(&self.pos[2], t, fallback_pos[2]),
            ]
        } else {
            fallback_pos
        };
        let r = if (self.channel_mask & 0x02) != 0 {
            [
                eval_curve_deg_or_rad(&self.rot_deg[0], t, fallback_rot_rad[0]),
                eval_curve_deg_or_rad(&self.rot_deg[1], t, fallback_rot_rad[1]),
                eval_curve_deg_or_rad(&self.rot_deg[2], t, fallback_rot_rad[2]),
            ]
        } else {
            fallback_rot_rad
        };
        let s = if (self.channel_mask & 0x04) != 0 {
            [
                eval_curve(&self.scale[0], t, fallback_scale[0]),
                eval_curve(&self.scale[1], t, fallback_scale[1]),
                eval_curve(&self.scale[2], t, fallback_scale[2]),
            ]
        } else {
            fallback_scale
        };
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
    if dt <= 1e-6 {
        return b.value;
    }
    let s = ((t - a.time_sec) / dt).clamp(0.0, 1.0);
    match a.interp {
        // Mode 0: Cubic Hermite F-curve with in/out tangents (value/sec).
        0 => {
            let s2 = s * s;
            let s3 = s2 * s;
            let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
            let h10 = s3 - 2.0 * s2 + s;
            let h01 = -2.0 * s3 + 3.0 * s2;
            let h11 = s3 - s2;
            h00 * a.value + h10 * (a.out_tangent * dt) + h01 * b.value + h11 * (b.in_tangent * dt)
        }
        // Mode 1: Linear interpolation.
        1 => a.value + (b.value - a.value) * s,
        // Mode 2+: Step/constant hold.
        _ => a.value,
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
        placement: i32,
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

struct TimelineNodes {
    duration_sec: f32,
    actors: HashMap<i32, Vec<u16>>,
    tracks: HashMap<u16, Vec<u16>>,
    nodes: HashMap<u16, ParsedTmbNode>,
    curves: HashMap<u16, TmfcTrack>,
}
impl TimelineNodes {
    fn decode(data: &[u8], tmb_p: usize, collect_tracks: bool) -> Option<Self> {
        if tmb_p + 12 > data.len() || data.get(tmb_p..tmb_p + 4) != Some(b"TMLB") {
            return None;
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
                    let placement = read_i32(data, p + 24).unwrap_or(7);
                    nodes.insert(
                        nid,
                        ParsedTmbNode::ModelAnim {
                            time: c_time,
                            duration,
                            tmfc_id,
                            placement,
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

        Some(Self {
            duration_sec: f32::from(timeline_dur_frames) / 30.0,
            actors: tmac_map,
            tracks: tmtr_map,
            nodes,
            curves: tmfcs,
        })
    }
    fn events(&self, tmac_time: i32) -> Vec<ParsedTmbNode> {
        let Some(tmtr_ids) = self.actors.get(&tmac_time) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for &tr_id in tmtr_ids {
            if let Some(c_ids) = self.tracks.get(&tr_id) {
                for &cid in c_ids {
                    if let Some(&cn) = self.nodes.get(&cid) {
                        events.push(cn);
                    }
                }
            }
        }
        events.sort_by_key(ParsedTmbNode::time);

        events
    }
}

#[derive(Clone, Copy)]
struct Playback {
    loop_anim: bool,
    forced_state: bool,
    collect_tracks: bool,
}

#[derive(Default)]
struct InstanceTracks {
    visibility: Vec<(f32, bool)>,
    light: Vec<(f32, bool)>,
    emissive: Vec<(f32, bool)>,
    vfx: Vec<(f32, bool)>,
    model: Vec<TmfcTrack>,
}
impl InstanceTracks {
    fn apply_event(
        &mut self,
        inst_id: u32,
        event: ParsedTmbNode,
        parsed: &TimelineNodes,
        settings: Playback,
        initial: &mut super::SgbInitialState,
    ) {
        match event {
            ParsedTmbNode::ModelAnim {
                time,
                duration,
                tmfc_id,
                placement,
            } => {
                if settings.collect_tracks
                    && let Ok(tid) = u16::try_from(tmfc_id)
                    && let Some(raw) = parsed.curves.get(&tid)
                {
                    let mut track = raw.clone();
                    track.start_sec = f32::from(time) / 30.0;
                    track.loop_anim = settings.loop_anim;
                    track.hold_end_pose = settings.forced_state && !settings.loop_anim;
                    track.channel_mask = if placement > 0 {
                        (placement as u8) & 0x07
                    } else {
                        0x07
                    };
                    // Preserve exact C013/TMDH loop duration (do NOT inflate to post-duration wraparound keys).
                    track.duration_sec = if duration > 0 {
                        duration as f32 / 30.0
                    } else if parsed.duration_sec > 0.0 {
                        parsed.duration_sec
                    } else {
                        track.max_time_sec()
                    };
                    if track.has_motion() || settings.forced_state {
                        self.model.push(track);
                    }
                }
            }
            ParsedTmbNode::Control { tag, time, arg2 } => {
                self.apply_control(inst_id, tag, time, arg2, settings, initial)
            }
        }
    }
    fn apply_control(
        &mut self,
        inst_id: u32,
        tag: [u8; 4],
        time: u16,
        arg2: u32,
        settings: Playback,
        initial: &mut super::SgbInitialState,
    ) {
        let t_sec = f32::from(time) / 30.0;
        let val = (arg2 & 0xFF) != 0;
        match &tag {
            b"C019" => {
                if time == 0 || settings.forced_state {
                    initial.visibility.insert(inst_id, val);
                }
                if settings.collect_tracks {
                    self.visibility.push((t_sec, val));
                }
            }
            b"C104" => {
                if time == 0 || (settings.forced_state && !settings.loop_anim) {
                    initial.visibility.insert(inst_id, val);
                }
                if settings.collect_tracks {
                    self.visibility.push((t_sec, val));
                }
            }
            b"C109" => {
                if time == 0 || (settings.forced_state && !settings.loop_anim) {
                    initial.light_active.insert(inst_id, val);
                }
                if settings.collect_tracks {
                    self.light.push((t_sec, val));
                }
            }
            b"C110" => {
                if time == 0 || (settings.forced_state && !settings.loop_anim) {
                    if !val {
                        initial.emissive_off.insert(inst_id);
                    } else {
                        initial.emissive_off.remove(&inst_id);
                    }
                }
                if settings.collect_tracks {
                    self.emissive.push((t_sec, val));
                }
            }
            b"C058" => {
                if time == 0 || (settings.forced_state && !settings.loop_anim) {
                    initial.vfx_active.insert(inst_id, true);
                    initial.vfx_trigger.remove(&inst_id);
                }
                if settings.collect_tracks {
                    self.vfx.push((t_sec, true));
                }
            }
            b"C059" => {
                let trigger = (arg2 & 0xFF) as u8;
                if trigger == 1 {
                    if time == 0 {
                        initial.vfx_active.insert(inst_id, false);
                        initial.vfx_trigger.remove(&inst_id);
                    }
                    if settings.collect_tracks {
                        self.vfx.push((t_sec, false));
                    }
                } else if trigger >= 2
                    && (time == 0 || (settings.forced_state && !settings.loop_anim))
                {
                    initial.vfx_trigger.insert(inst_id, trigger);
                    initial.vfx_active.insert(inst_id, true);
                }
            }
            b"C082" => {
                if time == 0 || (settings.forced_state && !settings.loop_anim) {
                    let sub_id = arg2 & 0xFF;
                    if sub_id > 0 {
                        initial.child_sub_id.insert(inst_id, sub_id);
                    }
                }
            }
            b"C140" => {
                if time == 0 {
                    initial.vfx_active.insert(inst_id, false);
                    initial.vfx_trigger.remove(&inst_id);
                }
                if settings.collect_tracks {
                    self.vfx.push((t_sec, false));
                }
            }
            _ => {}
        }
    }
    fn store(
        self,
        inst_id: u32,
        timeline_dur_sec: f32,
        settings: Playback,
        out: &mut SgbTimelineData,
    ) {
        let make_bool_track = |keys: Vec<(f32, bool)>| -> Option<BoolTrack> {
            if keys.len() > 1
                || keys
                    .first()
                    .is_some_and(|(t, _)| *t > 0.0 || settings.forced_state)
            {
                let last_t = keys.last().map(|k| k.0).unwrap_or(0.0);
                Some(BoolTrack {
                    duration_sec: timeline_dur_sec.max(last_t),
                    loop_anim: settings.loop_anim,
                    keys,
                })
            } else {
                None
            }
        };
        let vis = make_bool_track(self.visibility);
        let light = make_bool_track(self.light);
        let emissive = make_bool_track(self.emissive);
        let vfx_active = make_bool_track(self.vfx);
        if !self.model.is_empty()
            || vis.is_some()
            || light.is_some()
            || emissive.is_some()
            || vfx_active.is_some()
        {
            let entry = out.tracks.entry(inst_id).or_default();
            if !self.model.is_empty() {
                if entry.tmfc.is_none() {
                    entry.tmfc = Some(self.model[0].clone());
                }
                entry.tmfc_tracks.extend(self.model);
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
            if let Some(va) = vfx_active {
                entry.vfx_active = Some(va);
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the SGB parser supplies the instance and timeline offsets with playback flags"
)]
pub(super) fn apply_timeline(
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

    let Some(parsed) = TimelineNodes::decode(data, tmb_p, collect_tracks) else {
        return;
    };
    let settings = Playback {
        loop_anim,
        forced_state,
        collect_tracks,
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

        let mut tracks = InstanceTracks::default();
        for event in parsed.events(tmac_time) {
            tracks.apply_event(inst_id, event, &parsed, settings, &mut out.initial);
        }
        if collect_tracks {
            tracks.store(inst_id, parsed.duration_sec, settings, out);
        }
    }
}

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
