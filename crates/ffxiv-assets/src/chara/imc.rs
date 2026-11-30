use anyhow::{Result, bail};

use crate::assets::{read_u8, read_u16};

/// One 6-byte slot variant record inside an `.imc` (`ImageChangeData`) file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImcEntry {
    pub material_id: u8,
    pub decal_id: u8,
    pub attribute_mask: u16,
    pub sound_id: u8,
    pub vfx_id: u8,
    pub material_animation_id: u8,
}

impl ImcEntry {
    /// Material variant folder ID (`v{id:04}`), mapping `0 -> 1` per retail rules.
    #[must_use]
    pub fn effective_material_id(&self) -> u8 {
        if self.material_id == 0 {
            1
        } else {
            self.material_id
        }
    }
}

/// Parsed `.imc` (`ImageChangeData`) binary table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImcFile {
    pub variant_count: u16,
    pub part_mask: u16,
    pub parts: Vec<u8>,
    pub rows: Vec<Vec<ImcEntry>>,
}

impl ImcFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 4 {
            bail!("IMC file too small ({} bytes)", data.len());
        }
        let variant_count = read_u16(data, 0)?;
        let part_mask = read_u16(data, 2)?;
        let mut parts = Vec::new();
        for bit in 0..16u8 {
            if (part_mask & (1u16 << bit)) != 0 {
                parts.push(bit);
            }
        }
        if parts.is_empty() {
            bail!("IMC part_mask is zero");
        }
        let row_count = usize::from(variant_count) + 1;
        let stride = parts.len() * 6;
        let expected_len = 4 + row_count * stride;
        if data.len() < expected_len {
            bail!(
                "IMC truncated: {} bytes (expected at least {})",
                data.len(),
                expected_len
            );
        }
        let mut rows = Vec::with_capacity(row_count);
        for r in 0..row_count {
            let mut row = Vec::with_capacity(parts.len());
            let row_base = 4 + r * stride;
            for p in 0..parts.len() {
                let off = row_base + p * 6;
                let material_id = read_u8(data, off)?;
                let decal_id = read_u8(data, off + 1)?;
                let attr_and_sound = read_u16(data, off + 2)?;
                let vfx_id = read_u8(data, off + 4)?;
                let material_animation_id = read_u8(data, off + 5)?;
                row.push(ImcEntry {
                    material_id,
                    decal_id,
                    attribute_mask: attr_and_sound & 0x03FF,
                    sound_id: ((attr_and_sound >> 10) & 0x3F) as u8,
                    vfx_id,
                    material_animation_id,
                });
            }
            rows.push(row);
        }
        Ok(Self {
            variant_count,
            part_mask,
            parts,
            rows,
        })
    }

    /// Looks up the IMC entry for `(variant, part_slot)` with retail variant clamping.
    #[must_use]
    pub fn entry(&self, variant: u16, part_slot: u8) -> Option<&ImcEntry> {
        let part_idx = self.parts.iter().position(|&p| p == part_slot)?;
        let row_idx = usize::from(variant).min(self.rows.len().saturating_sub(1));
        self.rows.get(row_idx)?.get(part_idx)
    }
}
