use anyhow::{Result, bail};

use crate::assets::chara::stm::StmFile;
use crate::assets::{read_u16, read_u32};

pub const COLORSET_ROWS: usize = 32;
pub const COLORSET_COLS: usize = 8;
pub const COLORSET_ROW_HALFS: usize = COLORSET_COLS * 4; // 32 f16s = 64 bytes
pub const COLORSET_HALF_COUNT: usize = COLORSET_ROWS * COLORSET_ROW_HALFS; // 1024 f16s = 2048 bytes

const FLAG_HAS_COLOR_TABLE: u32 = 0x0004;
const FLAG_HAS_STAIN_TABLE: u32 = 0x0008;
const LEGACY_ROWS: usize = 16;
const LEGACY_COLS: usize = 4;
const LEGACY_ROW_HALFS: usize = LEGACY_COLS * 4; // 16 f16s = 32 bytes

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSetFormat {
    Legacy16x4,
    Dawntrail32x8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StainRow {
    pub flags: u16,
    pub template_id: u16,
    /// `0` = `Stain0` (channel 0), `1` = `Stain1` (channel 1).
    pub stain_channel: u8,
}

/// Parsed `.mtrl` colorset table (always normalized to `32 × 8 RGBA16F` matching
/// `PrepareColorTable @ 0x140429c80`) plus optional per-row 2-channel `StainTable`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorSetData {
    pub format: ColorSetFormat,
    /// Always expanded to `8 × 32` `DXGI_FORMAT_R16G16B16A16_FLOAT` raw `f16` bits.
    pub base_table: [u16; COLORSET_HALF_COUNT],
    pub stain_rows: [StainRow; COLORSET_ROWS],
    pub has_stain_table: bool,
}

impl ColorSetData {
    /// Parses `.mtrl` `data_set` using `data_flags` (`*(u32*)AdditionalData`).
    /// Returns `Ok(None)` when the material has no color table (`(data_flags & 0x04) == 0`).
    pub fn parse(data_set: &[u8], data_flags: u32) -> Result<Option<Self>> {
        if (data_flags & FLAG_HAS_COLOR_TABLE) == 0 || data_set.is_empty() {
            return Ok(None);
        }
        let has_stain_flag = (data_flags & FLAG_HAS_STAIN_TABLE) != 0;
        let is_legacy = (data_flags & 0x0FF0) == 0;

        if is_legacy {
            Self::parse_legacy(data_set, has_stain_flag).map(Some)
        } else {
            Self::parse_dawntrail(data_set, data_flags, has_stain_flag).map(Some)
        }
    }

    fn parse_legacy(data_set: &[u8], has_stain_flag: bool) -> Result<Self> {
        let table_bytes = LEGACY_ROWS * LEGACY_ROW_HALFS * 2; // 512 B
        if data_set.len() < table_bytes {
            bail!(
                "Legacy colorset truncated: {} bytes (need >= {})",
                data_set.len(),
                table_bytes
            );
        }
        let mut base_table = [0u16; COLORSET_HALF_COUNT];
        // Retail PrepareColorTable auto-expands 16×4 into upper 16 rows vec[0..3] of 32×8.
        for row in 0..LEGACY_ROWS {
            let src_base = row * LEGACY_ROW_HALFS * 2;
            let dst_base = row * COLORSET_ROW_HALFS;
            for h in 0..LEGACY_ROW_HALFS {
                base_table[dst_base + h] = read_u16(data_set, src_base + h * 2)?;
            }
        }

        let mut stain_rows = [StainRow::default(); COLORSET_ROWS];
        let stain_bytes = LEGACY_ROWS * 2; // 32 B
        let has_stain_table = has_stain_flag && data_set.len() >= table_bytes + stain_bytes;
        if has_stain_table {
            for (row, dst) in stain_rows.iter_mut().take(LEGACY_ROWS).enumerate() {
                let word = read_u16(data_set, table_bytes + row * 2)?;
                *dst = StainRow {
                    flags: word & 0x001F,
                    template_id: word >> 5,
                    stain_channel: 0,
                };
            }
        }

        Ok(Self {
            format: ColorSetFormat::Legacy16x4,
            base_table,
            stain_rows,
            has_stain_table,
        })
    }

    fn parse_dawntrail(data_set: &[u8], data_flags: u32, has_stain_flag: bool) -> Result<Self> {
        let width_log = ((data_flags >> 4) & 0x0F) as usize;
        let height_log = ((data_flags >> 8) & 0x0F) as usize;
        let width = 1usize.checked_shl(width_log as u32).unwrap_or(0);
        let height = 1usize.checked_shl(height_log as u32).unwrap_or(0);
        if width == 0 || height == 0 || width > COLORSET_COLS || height > COLORSET_ROWS {
            bail!(
                "Unsupported Dawntrail colorset dimensions {width}x{height} (flags={data_flags:#x})"
            );
        }
        let row_halfs = width * 4;
        let table_bytes = height * row_halfs * 2;
        if data_set.len() < table_bytes {
            bail!(
                "Dawntrail colorset truncated: {} bytes (need >= {})",
                data_set.len(),
                table_bytes
            );
        }

        let mut base_table = [0u16; COLORSET_HALF_COUNT];
        for row in 0..height {
            let src_base = row * row_halfs * 2;
            let dst_base = row * COLORSET_ROW_HALFS;
            for h in 0..row_halfs {
                base_table[dst_base + h] = read_u16(data_set, src_base + h * 2)?;
            }
        }

        let mut stain_rows = [StainRow::default(); COLORSET_ROWS];
        let stain_bytes = height * 4;
        let has_stain_table = has_stain_flag && data_set.len() >= table_bytes + stain_bytes;
        if has_stain_table {
            for (row, dst) in stain_rows.iter_mut().take(height).enumerate() {
                let raw = read_u32(data_set, table_bytes + row * 4)?;
                let flags = (raw & 0xFFFF) as u16;
                let word1 = ((raw >> 16) & 0xFFFF) as u16;
                *dst = StainRow {
                    flags,
                    template_id: word1 & 0x07FF,
                    stain_channel: ((word1 >> 11) & 0x03) as u8,
                };
            }
        }

        Ok(Self {
            format: ColorSetFormat::Dawntrail32x8,
            base_table,
            stain_rows,
            has_stain_table,
        })
    }

    /// Applies 2-channel stains (`stain0`, `stain1`) using `stm` (`stainingtemplate_gud.stm`
    /// for Dawntrail shaders, `stainingtemplate.stm` for `characterlegacy.shpk`), returning
    /// the final `8 × 32` `RGBA16F` raw `u16` buffer ready for GPU upload.
    #[must_use]
    pub fn apply_stains(
        &self,
        stm: &StmFile,
        stain0: u8,
        stain1: u8,
    ) -> [u16; COLORSET_HALF_COUNT] {
        let mut out = self.base_table;
        if !self.has_stain_table || (stain0 == 0 && stain1 == 0) {
            return out;
        }
        let half_offsets = stm.half_offsets();
        for (row_idx, sr) in self.stain_rows.iter().enumerate() {
            let stain_id = match sr.stain_channel {
                0 => stain0,
                1 => stain1,
                _ => 0,
            };
            if stain_id == 0 || sr.flags == 0 || sr.template_id == 0 {
                continue;
            }
            let row_base = row_idx * COLORSET_ROW_HALFS;
            for (bit, &target_half) in half_offsets.iter().enumerate() {
                if (sr.flags & (1u16 << bit)) == 0 {
                    continue;
                }
                let Some(vals) = stm.sample_subarray(sr.template_id, bit, stain_id) else {
                    continue;
                };
                // Retail rule: bit 1 (Specular RGB) skips overwrite when STM returns (0, 0, 0).
                if bit == 1 && vals == [0, 0, 0] {
                    continue;
                }
                let count = if bit < 3 { 3 } else { 1 };
                for (k, &h) in vals.iter().take(count).enumerate() {
                    out[row_base + target_half + k] = h;
                }
            }
        }
        out
    }
}
