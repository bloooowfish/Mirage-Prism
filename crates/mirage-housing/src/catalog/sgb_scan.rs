use std::collections::HashMap;
use std::sync::Arc;

use crate::assets::{FastSqPack, SqPackReaderPool, normalize_path, read_i32};
use crate::catalog::types::{SgbSwitchSpec, SwitchPolarity};
use crate::housing_scene::ids::ZoneScope;
use crate::scene::sgb::{
    TimelineNameKind, find_scn1_chunk, inspect_timeline_slot, sgb_has_door_controller,
};

const ASSET_TYPE_BG_PART: i32 = 1;
const ASSET_TYPE_LIGHT: i32 = 3;
const ASSET_TYPE_VFX: i32 = 4;
const ASSET_TYPE_SHARED_GROUP: i32 = 6;
const MAX_NESTED_SGB_DEPTH: u8 = 2;
const SCAN_WORKERS: usize = 4;

/// Lighting-relevant capabilities detected directly from an item's `SGB1` layout hierarchy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SgbLightFlags {
    pub has_sgb_light: bool,
    pub has_lightshaft: bool,
    pub has_vfx: bool,
    pub sgb_switch: SgbSwitchSpec,
}

impl SgbLightFlags {
    #[inline]
    pub const fn is_complete(self) -> bool {
        self.has_sgb_light && self.has_lightshaft && self.has_vfx
    }

    #[inline]
    pub const fn merge(self, other: Self) -> Self {
        Self {
            has_sgb_light: self.has_sgb_light || other.has_sgb_light,
            has_lightshaft: self.has_lightshaft || other.has_lightshaft,
            has_vfx: self.has_vfx || other.has_vfx,
            sgb_switch: self.sgb_switch,
        }
    }
}

fn count_bool_transitions(a: &HashMap<u32, bool>, b: &HashMap<u32, bool>) -> (usize, usize) {
    let mut off_to_on = 0usize;
    let mut on_to_off = 0usize;
    for (id, &va) in a {
        if let Some(&vb) = b.get(id)
            && va != vb
        {
            if vb {
                off_to_on += 1;
            } else {
                on_to_off += 1;
            }
        }
    }
    (off_to_on, on_to_off)
}

fn classify_binary_switch(
    data: &[u8],
    scn: usize,
    state_mode: i32,
    first: (u8, u8),
    second: (u8, u8),
) -> (u8, SwitchPolarity) {
    let (Some(tl0), Some(tl1)) = (
        inspect_timeline_slot(data, scn, first.1),
        inspect_timeline_slot(data, scn, second.1),
    ) else {
        return (second.0, SwitchPolarity::Toggle);
    };
    let (l_on, l_off) = count_bool_transitions(&tl0.light, &tl1.light);
    let (e_on, e_off) = count_bool_transitions(&tl0.emissive, &tl1.emissive);
    let (v_on, v_off) = count_bool_transitions(&tl0.vfx, &tl1.vfx);
    let le_on = l_on + e_on;
    let le_off = l_off + e_off;

    // `state_mode != 1` (notably `state_mode == 2` lamps/orchestrions) leave lights/emissives
    // active by default (`sgb_state == 0`), so toggling targets `slots[0]` (`off`) instead.
    if state_mode != 1
        && !tl0.auto_play
        && !tl1.auto_play
        && le_on > 0
        && le_off == 0
        && v_on == 0
        && v_off == 0
    {
        return (first.0, SwitchPolarity::OnToOff);
    }

    let alt = second.0;
    let power_on = le_on + v_on;
    let power_off = le_off + v_off;
    let polarity = if power_on > 0 && power_off == 0 {
        SwitchPolarity::OffToOn
    } else if power_off > 0 && power_on == 0 {
        SwitchPolarity::OnToOff
    } else if power_on > 0 && power_off > 0 {
        SwitchPolarity::Toggle
    } else if (tl0.name_kind, tl1.name_kind) == (TimelineNameKind::On, TimelineNameKind::Off) {
        SwitchPolarity::OnToOff
    } else {
        let (vis_on, vis_off) = count_bool_transitions(&tl0.visibility, &tl1.visibility);
        if vis_on > 0
            && vis_off == 0
            && (tl0.name_kind, tl1.name_kind) == (TimelineNameKind::Off, TimelineNameKind::On)
        {
            SwitchPolarity::OffToOn
        } else {
            SwitchPolarity::Toggle
        }
    };
    (alt, polarity)
}

/// Detects interactive timeline state slots in an SGB `SCN1` header.
///
/// - 1 non-zero slot with `autoPlay == 0`: single trigger (`0 <-> slot`).
/// - 2 distinct non-zero slots: binary switch (`0 <-> alt_slot`) with inferred polarity.
/// - 3+ distinct non-zero slots: deduplicated non-zero slot indices (`1..=16`) in slot order.
pub fn detect_sgb_switch_spec(data: &[u8]) -> SgbSwitchSpec {
    let Some(scn) = find_scn1_chunk(data) else {
        return SgbSwitchSpec::default();
    };
    let Some(scn_base) = scn.checked_add(8) else {
        return SgbSwitchSpec::default();
    };
    let Some(off_act) = scn.checked_add(0x28).and_then(|o| read_i32(data, o).ok()) else {
        return SgbSwitchSpec::default();
    };
    if off_act <= 0 {
        return SgbSwitchSpec::default();
    }
    let Some(act) = usize::try_from(off_act)
        .ok()
        .and_then(|d| scn_base.checked_add(d))
    else {
        return SgbSwitchSpec::default();
    };
    if act.saturating_add(28) > data.len() {
        return SgbSwitchSpec::default();
    }
    let state_mode = read_i32(data, act + 24).unwrap_or(0);
    let mode3_slots = [data[act + 1], data[act + 2]];
    let slots: &[u8] = if state_mode == 3 {
        &mode3_slots
    } else {
        &data[act + 5..act + 21]
    };
    let mut distinct: Vec<(u8, u8)> = Vec::with_capacity(slots.len());
    for (i, &sub_id) in slots.iter().enumerate() {
        if sub_id != 0 && !distinct.iter().any(|&(_, sid)| sid == sub_id) {
            distinct.push((u8::try_from(i + 1).unwrap_or(16), sub_id));
        }
    }
    match distinct.len() {
        0 => {
            if sgb_has_door_controller(data) {
                let mut alt_states = [0u8; 8];
                alt_states[0] = 1;
                SgbSwitchSpec {
                    alt_count: 1,
                    alt_states,
                    polarity: SwitchPolarity::ClosedToOpen,
                }
            } else {
                SgbSwitchSpec::default()
            }
        }
        1 => {
            if let Some(summary) = inspect_timeline_slot(data, scn, distinct[0].1)
                && !summary.auto_play
            {
                let mut alt_states = [0u8; 8];
                alt_states[0] = distinct[0].0;
                let has_power_on = summary.light.values().any(|&v| v)
                    || summary.emissive.values().any(|&v| v)
                    || summary.vfx.values().any(|&v| v);
                let polarity = if has_power_on {
                    SwitchPolarity::OffToOn
                } else {
                    SwitchPolarity::Toggle
                };
                SgbSwitchSpec {
                    alt_count: 1,
                    alt_states,
                    polarity,
                }
            } else {
                SgbSwitchSpec::default()
            }
        }
        2 => {
            let (alt_state, polarity) =
                classify_binary_switch(data, scn, state_mode, distinct[0], distinct[1]);
            let mut alt_states = [0u8; 8];
            alt_states[0] = alt_state;
            SgbSwitchSpec {
                alt_count: 1,
                alt_states,
                polarity,
            }
        }
        n => {
            let count = n.min(8);
            let mut alt_states = [0u8; 8];
            for (slot, &(state_idx, _)) in alt_states.iter_mut().zip(distinct.iter().take(count)) {
                *slot = state_idx;
            }
            SgbSwitchSpec {
                alt_count: count as u8,
                alt_states,
                polarity: SwitchPolarity::Toggle,
            }
        }
    }
}

/// Scans an in-memory `SGB1` buffer without heap-allocating layer trees, reporting direct
/// `Light` entries, `"lightshaft"` asset paths, and optional nested `SharedGroup` paths.
pub fn scan_sgb_bytes(data: &[u8], nested_sgbs: &mut Vec<String>) -> SgbLightFlags {
    let mut flags = SgbLightFlags {
        sgb_switch: detect_sgb_switch_spec(data),
        ..SgbLightFlags::default()
    };
    let Some(scn) = find_scn1_chunk(data) else {
        return flags;
    };
    for layer in crate::assets::sgb_directory::layer_offsets(data, scn, usize::MAX, usize::MAX) {
        scan_layer_objects(data, layer, &mut flags, nested_sgbs);
        if flags.is_complete() {
            break;
        }
    }
    flags
}

fn scan_layer_objects(
    data: &[u8],
    layer_off: usize,
    flags: &mut SgbLightFlags,
    nested_sgbs: &mut Vec<String>,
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
        let Ok(asset_type) = read_i32(data, obj) else {
            continue;
        };
        match asset_type {
            ASSET_TYPE_LIGHT => {
                flags.has_sgb_light = true;
                if flags.is_complete() {
                    return;
                }
            }
            ASSET_TYPE_VFX => {
                if let Some(path) = read_rel_cstr(data, obj, 0x30)
                    && !path.is_empty()
                {
                    flags.has_vfx = true;
                    if flags.is_complete() {
                        return;
                    }
                }
            }
            ASSET_TYPE_BG_PART => {
                if let Some(path) = read_rel_cstr(data, obj, 0x30)
                    && contains_lightshaft_ascii(path)
                {
                    flags.has_lightshaft = true;
                    if flags.is_complete() {
                        return;
                    }
                }
            }
            ASSET_TYPE_SHARED_GROUP => {
                if let Some(path) = read_rel_cstr(data, obj, 0x30) {
                    if contains_lightshaft_ascii(path) {
                        flags.has_lightshaft = true;
                        if flags.is_complete() {
                            return;
                        }
                    }
                    if !path.is_empty()
                        && let Ok(path_str) = std::str::from_utf8(path)
                    {
                        nested_sgbs.push(normalize_path(path_str));
                    }
                }
            }
            _ => {}
        }
    }
}

fn read_rel_cstr(data: &[u8], base: usize, field_off: usize) -> Option<&[u8]> {
    let rel = read_i32(data, base + field_off).ok()?;
    if rel <= 0 {
        return None;
    }
    let start = base.checked_add_signed(rel as isize)?;
    let tail = data.get(start..)?;
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    Some(&tail[..end])
}

#[inline]
fn contains_lightshaft_ascii(path: &[u8]) -> bool {
    const NEEDLE: &[u8] = b"lightshaft";
    path.windows(NEEDLE.len())
        .any(|win| win.eq_ignore_ascii_case(NEEDLE))
}

fn scan_sgb_path_recursive(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
    depth: u8,
    nested_cache: &mut HashMap<String, SgbLightFlags>,
) -> SgbLightFlags {
    if depth > 0
        && let Some(&cached) = nested_cache.get(path)
    {
        return cached;
    }
    let Ok(bytes) = fast.read_with_pool(path, pool) else {
        return SgbLightFlags::default();
    };
    let mut nested_paths = Vec::new();
    let mut flags = scan_sgb_bytes(&bytes, &mut nested_paths);

    if depth < MAX_NESTED_SGB_DEPTH && !flags.is_complete() {
        for child_path in nested_paths {
            if child_path.is_empty() || child_path == path {
                continue;
            }
            let child_flags =
                scan_sgb_path_recursive(fast, pool, &child_path, depth + 1, nested_cache);
            flags = flags.merge(child_flags);
            if flags.is_complete() {
                break;
            }
        }
    }

    if depth > 0 {
        nested_cache.insert(path.to_owned(), flags);
    }
    flags
}

fn sgb_path_for(scope: ZoneScope, model_key: u16) -> String {
    match scope {
        ZoneScope::Interior => {
            format!("bgcommon/hou/indoor/general/{model_key:04}/asset/fun_b0_m{model_key:04}.sgb")
        }
        ZoneScope::Exterior => {
            format!("bgcommon/hou/outdoor/general/{model_key:04}/asset/gar_b0_m{model_key:04}.sgb")
        }
    }
}

/// Scans unique furniture SGBs in parallel across up to 4 worker threads using per-thread
/// `SqPackReaderPool` instances and returns `(ZoneScope, model_key) -> SgbLightFlags`.
pub fn scan_furniture_sgbs_parallel(
    fast: &Arc<FastSqPack>,
    targets: &[(ZoneScope, u16)],
) -> HashMap<(ZoneScope, u16), SgbLightFlags> {
    if targets.is_empty() {
        return HashMap::new();
    }

    let mut unique: Vec<(ZoneScope, u16)> = targets.to_vec();
    unique.sort_unstable_by_key(|&(scope, model_key)| {
        (matches!(scope, ZoneScope::Exterior), model_key)
    });
    unique.dedup();

    let workers = unique.len().min(SCAN_WORKERS);
    let chunk_size = unique.len().div_ceil(workers);

    let per_worker: Vec<Vec<((ZoneScope, u16), SgbLightFlags)>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in unique.chunks(chunk_size) {
            let fast_ref = Arc::clone(fast);
            handles.push(scope.spawn(move || {
                let mut pool = fast_ref.new_reader_pool();
                let mut nested_cache: HashMap<String, SgbLightFlags> = HashMap::with_capacity(64);
                let mut out = Vec::with_capacity(chunk.len());
                for &(zone, model_key) in chunk {
                    let path = sgb_path_for(zone, model_key);
                    let flags =
                        scan_sgb_path_recursive(&fast_ref, &mut pool, &path, 0, &mut nested_cache);
                    out.push(((zone, model_key), flags));
                }
                out
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut map = HashMap::with_capacity(unique.len());
    for chunk in per_worker {
        for (key, flags) in chunk {
            map.insert(key, flags);
        }
    }
    map
}
