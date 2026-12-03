use std::collections::HashMap;

use super::curves::{BoolTrack, TmfcTrack};
use crate::assets::{read_i32, read_u16, read_u32};
use crate::sgb::parser::{parse_tmfc, read_u16_list};
use crate::sgb::{SgbInitialState, SgbTimelineData};

#[derive(Clone, Copy)]
pub(super) enum ParsedTmbNode {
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
            Self::Control { time, .. } | Self::ModelAnim { time, .. } => time,
        }
    }
}

pub(super) struct TimelineNodes {
    duration_sec: f32,
    actors: HashMap<i32, Vec<u16>>,
    tracks: HashMap<u16, Vec<u16>>,
    nodes: HashMap<u16, ParsedTmbNode>,
    curves: HashMap<u16, TmfcTrack>,
}

impl TimelineNodes {
    pub(super) fn decode(data: &[u8], tmb_p: usize, collect_tracks: bool) -> Option<Self> {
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

    pub(super) fn events(&self, tmac_time: i32) -> Vec<ParsedTmbNode> {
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
        initial: &mut SgbInitialState,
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
        initial: &mut SgbInitialState,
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

#[derive(Clone, Copy, Debug)]
pub(in crate::sgb) struct TimelineApplySpec {
    pub tp: usize,
    pub inst_off: i32,
    pub inst_cnt: usize,
    pub tmb_off: i32,
    pub loop_anim: bool,
    pub forced_state: bool,
    pub collect_tracks: bool,
}

pub(in crate::sgb) fn apply_timeline(
    data: &[u8],
    spec: TimelineApplySpec,
    out: &mut SgbTimelineData,
) {
    let Some(inst_base) = spec.tp.checked_add_signed(spec.inst_off as isize) else {
        return;
    };
    let Some(tmb_p) = spec.tp.checked_add_signed(spec.tmb_off as isize) else {
        return;
    };

    let Some(parsed) = TimelineNodes::decode(data, tmb_p, spec.collect_tracks) else {
        return;
    };
    let settings = Playback {
        loop_anim: spec.loop_anim,
        forced_state: spec.forced_state,
        collect_tracks: spec.collect_tracks,
    };
    for j in 0..spec.inst_cnt {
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
        if spec.collect_tracks {
            tracks.store(inst_id, parsed.duration_sec, settings, out);
        }
    }
}
