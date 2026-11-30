use anyhow::{Result, bail};
use physis::Platform;
use physis::ReadableFile;
use physis::spm::{ColumnType, ShaderParameterMap};

use super::xiv_crc;

const TABLE_LEN: usize = 32768;
const ENTRY_STRIDE: usize = 128;

pub fn build_shader_type_table(
    common_spm: &[u8],
    chara_spm: &[u8],
    bg_spm: &[u8],
) -> Result<Vec<u8>> {
    let mut table = vec![0u8; TABLE_LEN];

    let crc_common = xiv_crc("COMMON");
    let crc_chara = xiv_crc("CHARA");
    let crc_bg = xiv_crc("BG");

    let lighting_enums = [
        xiv_crc("DEFAULT"),
        xiv_crc("HAIR"),
        xiv_crc("LEGACY"),
        xiv_crc("HALF"),
    ];

    let col_names = [
        ("LightingType", 0usize),
        ("SubSurfaceProfileID", 1),
        ("SubSurfaceWidth", 2),
        ("SubSurfacePower", 3),
        ("UseSubSurfaceRate", 4),
        ("BackScatterPower", 5),
        ("SheenRate", 6),
        ("SheenTintRate", 7),
        ("SheenAperture", 8),
        ("HairScatterColorShift", 9),
        ("HairSpecularPrimaryShift", 10),
        ("HairSpecularBackScatterShift", 11),
        ("HairSpecularSecondaryShift", 12),
        ("FurLength", 13),
        ("HairBackScatterRoughnessOffsetRate", 14),
        ("HairSecondaryRoughnessOffsetRate", 15),
    ];
    let col_map: [(u32, usize); 16] = col_names.map(|(n, slot)| (xiv_crc(n), slot));
    const PI_BITS: f32 = f32::from_bits(0x4049_0FDB);

    for raw in [common_spm, chara_spm, bg_spm] {
        let spm = ShaderParameterMap::from_existing(Platform::Win32, raw)
            .map_err(|e| anyhow::anyhow!("Failed parsing SPM: {e:?}"))?;

        let slots: Vec<Option<usize>> = spm
            .column_definitions
            .iter()
            .map(|c| {
                col_map
                    .iter()
                    .find(|&&(crc, _)| crc == c.name)
                    .map(|&(_, slot)| slot)
            })
            .collect();

        for (row_idx, row_def) in spm.row_definitions.iter().enumerate() {
            let idx = (row_def.index & 0xFF) as usize;
            let entry_idx = if row_def.table == crc_common {
                if idx >= 0x20 {
                    continue;
                }
                idx
            } else if row_def.table == crc_chara {
                if idx >= 0x40 {
                    continue;
                }
                0x20 + idx
            } else if row_def.table == crc_bg {
                if idx >= 0x40 {
                    continue;
                }
                0x80 + idx
            } else {
                continue;
            };

            let base = entry_idx * ENTRY_STRIDE;
            let row = spm
                .rows
                .get(row_idx)
                .ok_or_else(|| anyhow::anyhow!("SPM row index out of range"))?;

            for (col_idx, &maybe_slot) in slots.iter().enumerate() {
                let Some(slot) = maybe_slot else { continue };
                let bytes = row.columns[col_idx];
                let col_type = &spm.column_definitions[col_idx].column_type;

                if slot >= 2 && matches!(col_type, ColumnType::Name) {
                    continue;
                }

                let as_u32 = || -> u32 {
                    match col_type {
                        ColumnType::Float => (f32::from_le_bytes(bytes) as i32) as u32,
                        ColumnType::UInt | ColumnType::Name => u32::from_le_bytes(bytes),
                    }
                };
                let as_f32 = || -> f32 {
                    match col_type {
                        ColumnType::Float => f32::from_le_bytes(bytes),
                        ColumnType::UInt => (u32::from_le_bytes(bytes) as i32) as f32,
                        ColumnType::Name => f32::from_le_bytes(bytes),
                    }
                };

                match slot {
                    0 => {
                        let raw_val = as_u32();
                        let enum_idx = if raw_val == 0 {
                            0u32
                        } else {
                            lighting_enums
                                .iter()
                                .position(|&e| e == raw_val)
                                .unwrap_or(0) as u32
                        };
                        table[base..base + 4].copy_from_slice(&enum_idx.to_le_bytes());
                    }
                    1 => {
                        let val = as_u32();
                        table[base + 4..base + 8].copy_from_slice(&val.to_le_bytes());
                    }
                    2 => table[base + 8..base + 12].copy_from_slice(&as_f32().to_le_bytes()),
                    3 => table[base + 0x3C..base + 0x40].copy_from_slice(&as_f32().to_le_bytes()),
                    4 => table[base + 0x1C..base + 0x20].copy_from_slice(&as_f32().to_le_bytes()),
                    5 => table[base + 0x0C..base + 0x10].copy_from_slice(&as_f32().to_le_bytes()),
                    6 => table[base + 0x10..base + 0x14].copy_from_slice(&as_f32().to_le_bytes()),
                    7 => table[base + 0x14..base + 0x18].copy_from_slice(&as_f32().to_le_bytes()),
                    8 => table[base + 0x18..base + 0x1C].copy_from_slice(&as_f32().to_le_bytes()),
                    9 => table[base + 0x20..base + 0x24].copy_from_slice(&as_f32().to_le_bytes()),
                    10 => {
                        let v = (as_f32() * PI_BITS) / 180.0f32;
                        table[base + 0x24..base + 0x28].copy_from_slice(&v.to_le_bytes());
                    }
                    11 => {
                        let v = (as_f32() * PI_BITS) / 180.0f32;
                        table[base + 0x28..base + 0x2C].copy_from_slice(&v.to_le_bytes());
                    }
                    12 => {
                        let v = (as_f32() * PI_BITS) / 180.0f32;
                        table[base + 0x2C..base + 0x30].copy_from_slice(&v.to_le_bytes());
                    }
                    13 => table[base + 0x30..base + 0x34].copy_from_slice(&as_f32().to_le_bytes()),
                    14 => table[base + 0x34..base + 0x38].copy_from_slice(&as_f32().to_le_bytes()),
                    15 => table[base + 0x38..base + 0x3C].copy_from_slice(&as_f32().to_le_bytes()),
                    _ => bail!("Unexpected SPM slot {slot}"),
                }
            }
        }
    }

    Ok(table)
}
