//! Shared raw byte walkers for `SGB1`/`SCN1` and `LGB1`/`LGP1` layout containers.

use crate::{read_i32, read_u32, sgb_directory};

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
    // Fallback for synthetic test buffers with chunk_count == 0 and SCN1 directly at offset 12.
    if sgb_bytes.get(12..16) == Some(b"SCN1") {
        return Some(12);
    }
    None
}

/// Visits the chunk-header offset of every `LGP1` chunk inside an `LGB1` buffer.
pub fn for_each_lgp1_chunk(lgb_bytes: &[u8], mut f: impl FnMut(usize)) {
    if lgb_bytes.get(0..4) != Some(b"LGB1") {
        return;
    }
    let mut pos = 12usize;
    while pos + 24 <= lgb_bytes.len() {
        if lgb_bytes.get(pos..pos + 4) == Some(b"LGP1") {
            let csz = read_i32(lgb_bytes, pos + 4).unwrap_or(0);
            f(pos);
            pos += csz.max(8) as usize;
        } else {
            pos += 1;
        }
    }
}

/// Finds the first 4-byte-aligned `LGP1` chunk offset inside an `LGB1` file slice.
pub fn find_first_lgp1_chunk(lgb_bytes: &[u8]) -> Option<usize> {
    if lgb_bytes.get(..4) != Some(b"LGB1") || read_i32(lgb_bytes, 8).unwrap_or(0) < 1 {
        return None;
    }
    let chunks = lgb_bytes.get(12..)?;
    let slot = chunks.chunks_exact(4).position(|tag| tag == b"LGP1")?;
    Some(12 + slot * 4)
}

/// Visits every layer header offset in either an `SGB1` or `LGB1` file buffer, searching `SGB1` chunks for `SCN1`.
pub fn for_each_layer_offset(file_bytes: &[u8], f: impl FnMut(usize)) {
    for_each_layer_offset_with(file_bytes, true, f);
}

/// Visits every layer header offset in either an `SGB1` or `LGB1` file buffer, optionally requiring `SCN1` at offset `12`.
pub fn for_each_layer_offset_with(file_bytes: &[u8], scan_scn1: bool, mut f: impl FnMut(usize)) {
    let Some(magic) = file_bytes.get(0..4) else {
        return;
    };
    if magic == b"SGB1" {
        let scn = if scan_scn1 {
            find_scn1_chunk(file_bytes)
        } else {
            (file_bytes.get(12..16) == Some(b"SCN1")).then_some(12)
        };
        let Some(scn) = scn else {
            return;
        };
        for layer in sgb_directory::layer_offsets(file_bytes, scn, usize::MAX, usize::MAX) {
            f(layer);
        }
    } else if magic == b"LGB1" {
        for_each_lgp1_chunk(file_bytes, |pos| {
            let arr = pos + 24;
            let cnt = read_i32(file_bytes, pos + 20).unwrap_or(0);
            for i in 0..cnt.max(0) as usize {
                if let Ok(loff) = read_i32(file_bytes, arr + i * 4)
                    && let Some(layer_off) = arr.checked_add_signed(loff as isize)
                {
                    f(layer_off);
                }
            }
        });
    }
}

/// Visits every layer-instance object offset inside a layer header at `layer_off`.
pub fn for_each_layer_object_offset(data: &[u8], layer_off: usize, mut f: impl FnMut(usize)) {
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
        if let Some(obj) = obj_base.checked_add_signed(rel as isize) {
            f(obj);
        }
    }
}
