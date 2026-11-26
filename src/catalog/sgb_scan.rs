use std::collections::HashMap;
use std::sync::Arc;

use crate::assets::{FastSqPack, SqPackReaderPool, normalize_path, read_i32};
use crate::scene::ids::ZoneScope;
use crate::scene::sgb::find_scn1_chunk;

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
        }
    }
}

/// Scans an in-memory `SGB1` buffer without heap-allocating layer trees, reporting direct
/// `Light` entries, `"lightshaft"` asset paths, and optional nested `SharedGroup` paths.
pub fn scan_sgb_bytes(data: &[u8], nested_sgbs: &mut Vec<String>) -> SgbLightFlags {
    let mut flags = SgbLightFlags::default();
    let Some(scn) = find_scn1_chunk(data) else {
        return flags;
    };
    let (Ok(off_lg), Ok(num_lg)) = (read_i32(data, scn + 8), read_i32(data, scn + 12)) else {
        return flags;
    };
    let Some(lg_arr) = (scn + 8).checked_add_signed(off_lg as isize) else {
        return flags;
    };

    for g in 0..num_lg.max(0) as usize {
        let lg = lg_arr + g * 16;
        let (Ok(loff_start), Ok(loff_cnt)) = (read_i32(data, lg + 8), read_i32(data, lg + 12))
        else {
            break;
        };
        let Some(arr) = lg.checked_add_signed(loff_start as isize) else {
            continue;
        };
        for i in 0..loff_cnt.max(0) as usize {
            let Ok(loff) = read_i32(data, arr + i * 4) else {
                break;
            };
            if let Some(layer_off) = arr.checked_add_signed(loff as isize) {
                scan_layer_objects(data, layer_off, &mut flags, nested_sgbs);
                if flags.is_complete() {
                    return flags;
                }
            }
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
