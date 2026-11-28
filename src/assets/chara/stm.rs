use anyhow::{Result, bail};

use crate::assets::{read_u16, read_u32};

const STM_MAGIC: u16 = 0x534D; // b"MS" LE
const STM_VER_LEGACY: u16 = 0x0101;
const STM_VER_GUD: u16 = 0x0201;
const MAX_STAIN_INDEX: usize = 0xFE; // 254

/// Verified retail GUD (`stainingtemplate_gud.stm`, `0x1428b99e0`) target `f16` offsets
/// inside a 32-`f16` (8×RGBA16F) colorset row for `StainTable` bits `0..12`.
pub const GUD_HALF_OFFSETS: [usize; 12] = [0, 4, 8, 11, 18, 16, 12, 13, 14, 19, 27, 21];

/// Verified retail Legacy (`stainingtemplate.stm`, `0x1428b9a40`) target `f16` offsets
/// inside an expanded 32-`f16` (8×RGBA16F) colorset row for `StainTable` bits `0..5`.
pub const LEGACY_HALF_OFFSETS: [usize; 5] = [0, 4, 8, 3, 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StmKind {
    Legacy,
    Gud,
}

#[derive(Clone, Debug)]
struct StmTemplate {
    key: u16,
    end_offs: Vec<u16>,
    /// Raw `u16` / byte stream starting immediately after the `N * 2` end-offset table.
    payload: Vec<u8>,
}

/// Parsed `chara/base_material/stainingtemplate.stm` (`ver 0x0101`) or
/// `chara/base_material/stainingtemplate_gud.stm` (`ver 0x0201`).
#[derive(Clone, Debug)]
pub struct StmFile {
    kind: StmKind,
    templates: Vec<StmTemplate>,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Consumed in M1 Wave 2 / M2 2-channel dye material planning"
    )
)]
impl StmFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 8 {
            bail!("STM file too small ({} bytes)", data.len());
        }
        let magic = read_u16(data, 0)?;
        if magic != STM_MAGIC {
            bail!("Invalid STM magic: {magic:#06x}");
        }
        let version = read_u16(data, 2)?;
        let (kind, sub_count) = match version {
            STM_VER_LEGACY => (StmKind::Legacy, 5usize),
            STM_VER_GUD => (StmKind::Gud, 12usize),
            other => bail!("Unsupported STM version: {other:#06x}"),
        };
        let count = usize::from(read_u16(data, 4)?);
        let data_base = 8 + count * 8;
        if data.len() < data_base {
            bail!("STM header table truncated");
        }

        let mut keys = Vec::with_capacity(count);
        let mut offs = Vec::with_capacity(count);
        for i in 0..count {
            keys.push(read_u32(data, 8 + i * 4)? as u16);
            offs.push(read_u32(data, 8 + count * 4 + i * 4)? as usize);
        }

        let mut templates = Vec::with_capacity(count);
        for i in 0..count {
            let start = data_base + offs[i] * 2;
            let end = if i + 1 < count {
                data_base + offs[i + 1] * 2
            } else {
                data.len()
            };
            let hdr_bytes = sub_count * 2;
            if start + hdr_bytes > end || end > data.len() {
                bail!("STM template {} out of bounds", keys[i]);
            }
            let mut end_offs = Vec::with_capacity(sub_count);
            for s in 0..sub_count {
                end_offs.push(read_u16(data, start + s * 2)?);
            }
            templates.push(StmTemplate {
                key: keys[i],
                end_offs,
                payload: data[start + hdr_bytes..end].to_vec(),
            });
        }
        Ok(Self { kind, templates })
    }

    #[must_use]
    pub fn kind(&self) -> StmKind {
        self.kind
    }

    #[must_use]
    pub fn template_count(&self) -> usize {
        self.templates.len()
    }

    /// Returns the retail `f16` target offset slice for this STM kind.
    #[must_use]
    pub fn half_offsets(&self) -> &'static [usize] {
        match self.kind {
            StmKind::Legacy => &LEGACY_HALF_OFFSETS,
            StmKind::Gud => &GUD_HALF_OFFSETS,
        }
    }

    /// Decompresses sub-array `sub_idx` of `template_id` for `stain_id` (`1..=253`),
    /// matching retail `0x141887180` verbatim. Returns raw `f16` bits (`3` halfs for
    /// `sub_idx < 3`, `1` half in `[0]` for `sub_idx >= 3`).
    #[must_use]
    pub fn sample_subarray(
        &self,
        template_id: u16,
        sub_idx: usize,
        stain_id: u8,
    ) -> Option<[u16; 3]> {
        let tpl = self.templates.iter().find(|t| t.key == template_id)?;
        if sub_idx >= tpl.end_offs.len() {
            return None;
        }
        let stain = usize::from(stain_id);
        if stain == 0 || stain >= MAX_STAIN_INDEX {
            return Some([0, 0, 0]);
        }

        let elem_halfs: usize = if sub_idx < 3 { 3 } else { 1 };
        let start_u16 = if sub_idx == 0 {
            0usize
        } else {
            usize::from(tpl.end_offs[sub_idx - 1])
        };
        let end_u16 = usize::from(tpl.end_offs[sub_idx]);
        if end_u16 <= start_u16 {
            return Some([0, 0, 0]);
        }
        let entry_count = (end_u16 - start_u16) / elem_halfs;
        if entry_count == 0 {
            return Some([0, 0, 0]);
        }

        let resolved_idx = if entry_count == 1 {
            0usize
        } else if entry_count == MAX_STAIN_INDEX {
            stain - 1
        } else {
            // Indexed palette: trailing 254-byte table ends at `end_u16 * 2`.
            let end_byte = end_u16 * 2;
            if end_byte < MAX_STAIN_INDEX {
                return Some([0, 0, 0]);
            }
            let lut_byte = end_byte - MAX_STAIN_INDEX + stain;
            let raw_idx = usize::from(*tpl.payload.get(lut_byte)?);
            if raw_idx == 0 {
                return Some([0, 0, 0]);
            }
            raw_idx - 1
        };

        let elem_byte_off = (start_u16 + resolved_idx * elem_halfs) * 2;
        let mut out = [0u16; 3];
        for (k, slot) in out.iter_mut().take(elem_halfs).enumerate() {
            *slot = read_u16(&tpl.payload, elem_byte_off + k * 2).ok()?;
        }
        Some(out)
    }
}
