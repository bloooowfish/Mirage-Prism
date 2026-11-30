use crate::assets::{read_f32, read_i32, read_u16, read_u32};
use std::collections::HashMap;

/// ScnGeneral is stored in the file's data heap after the SCN1 header.
pub fn lvb_general(bytes: &[u8]) -> Option<&[u8]> {
    let size = usize::try_from(read_i32(bytes, 4).ok()?).ok()?;
    let file = bytes.get(..size)?;
    if file.get(..4)? != b"LVB1" || read_i32(file, 8).ok()? < 1 || file.get(12..16)? != b"SCN1" {
        return None;
    }
    let header_size = usize::try_from(read_i32(file, 16).ok()?).ok()?;
    let general = 20usize.checked_add(usize::try_from(read_i32(file, 28).ok()?).ok()?)?;
    if header_size < 20 || general < 12usize.checked_add(header_size)? {
        return None;
    }
    let general = file.get(general..)?;
    general.get(..0x44)?;
    Some(general)
}

pub(crate) fn weather_ids(general: &[u8]) -> [u16; 32] {
    let Some(offset) = read_i32(general, 0x40)
        .ok()
        .and_then(|v| usize::try_from(v).ok())
    else {
        return [0; 32];
    };
    let Some(data) = offset
        .checked_add(64)
        .and_then(|end| general.get(offset..end))
    else {
        return [0; 32];
    };
    std::array::from_fn(|i| read_u16(data, i * 2).unwrap_or_default())
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn extract_lvb_weather_ids_u16(bytes: &[u8]) -> [u16; 32] {
    lvb_general(bytes).map(weather_ids).unwrap_or_default()
}

#[derive(Clone, Copy, Debug)]
pub struct SunOrbit {
    pub latitude_deg: f32,
    pub power: f32,
    pub latitude_offset_deg: f32,
}

impl Default for SunOrbit {
    fn default() -> Self {
        Self {
            latitude_deg: 35.683,
            power: 1.0,
            latitude_offset_deg: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LvbEnvironment {
    pub fixed_ambient: bool,
    pub orbit: SunOrbit,
    pub ssao_mask: f32,
}

impl LvbEnvironment {
    pub fn from_general(general: &[u8]) -> Option<Self> {
        let finite = |off| read_f32(general, off).ok().filter(|v| v.is_finite());
        Some(Self {
            fixed_ambient: *general.get(2)? != 0,
            orbit: SunOrbit {
                latitude_deg: read_i32(general, 0x10).ok()? as f32,
                power: finite(0x1c).filter(|p| *p >= 0.0).unwrap_or(1.0),
                latitude_offset_deg: finite(0x20).unwrap_or(0.0),
            },
            ssao_mask: tagged_ssao_mask(general, 0x54),
        })
    }
}

/// Both the global LVB and individual LGB EnvSpace records put 007V immediately after the mask.
pub(crate) fn tagged_ssao_mask(record: &[u8], offset: usize) -> f32 {
    if record.get(offset + 4..offset + 8) == Some(b"007V") {
        read_f32(record, offset)
            .ok()
            .filter(|mask| mask.is_finite())
            .unwrap_or(1.0)
    } else {
        1.0
    }
}

/// Layer and object offsets are relative to the offset table. Bound each entry by the next
/// physical entry so a short record cannot borrow a version marker from its sibling.
fn layout_entries(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let table = read_i32(data, 8)
        .ok()
        .and_then(|v| usize::try_from(v).ok())
        .filter(|&off| off >= 16)
        .and_then(|off| data.get(off..))
        .unwrap_or_default();
    let bytes = read_i32(data, 12)
        .ok()
        .and_then(|v| usize::try_from(v).ok())
        .and_then(|count| count.checked_mul(4))
        .and_then(|len| table.get(..len))
        .unwrap_or_default();
    let mut starts: Vec<_> = bytes
        .chunks_exact(4)
        .filter_map(|raw| {
            usize::try_from(i32::from_le_bytes(raw.try_into().ok()?))
                .ok()
                .filter(|&pos| pos >= bytes.len() && pos < table.len())
        })
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts.push(table.len());
    let mut previous = None;
    starts
        .into_iter()
        .filter_map(move |end| previous.replace(end).map(|start| &table[start..end]))
}

/// Physis exposes the LGB EnvSpace prefix, but not its 007V per-volume AO fields.
pub fn finite_ssao_masks(bytes: &[u8]) -> HashMap<(u32, u32), f32> {
    let mut masks = HashMap::new();
    let Some(file) = read_i32(bytes, 4)
        .ok()
        .and_then(|v| usize::try_from(v).ok())
        .and_then(|len| bytes.get(..len))
    else {
        return masks;
    };
    if file.get(..4) != Some(b"LGB1") || read_i32(file, 8).unwrap_or(0) < 1 {
        return masks;
    }
    let Some(chunks) = file.get(12..) else {
        return masks;
    };
    let Some(pos) = chunks.chunks_exact(4).position(|tag| tag == b"LGP1") else {
        return masks;
    };
    let header = &chunks[pos * 4..];
    let header_size = read_i32(header, 4).unwrap_or(0);
    if header_size < 24 || header_size as usize > header.len() {
        return masks;
    }
    let group = &header[8..];
    for layer in layout_entries(group) {
        let Ok(layer_id) = read_u32(layer, 0) else {
            continue;
        };
        for record in layout_entries(layer) {
            if read_u32(record, 0).ok() == Some(13)
                && let Ok(id) = read_u32(record, 4)
            {
                masks.insert((layer_id, id), tagged_ssao_mask(record, 0x70));
            }
        }
    }
    masks
}
