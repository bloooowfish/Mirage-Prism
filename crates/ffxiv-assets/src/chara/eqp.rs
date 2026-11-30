//! Pure parser and retail attribute-hiding solver for FFXIV 7.58
//! `chara/xls/equipmentparameter/equipmentparameter.eqp`.
//!
//! Binary layout and merge rules match retail `ffxiv_dx11.exe`:
//! - Sparse 64-block paged table (`0x14046c2c0`): `u64 block_mask` at offset 0 (occupying entry 0
//!   of block 0), 160 entries × 8 bytes (`1,280 B`) per populated block.
//! - Default all-visible mask (`0x1422db208`): `[0x00, 0x3F, 0x60, 0x70, 0x00, 0xE0, 0x3F, 0x00]`.
//! - 5-slot active-mask merger (`0x14042aac0..0x14042ac5c`) and per-slot attribute consumers
//!   (`0x140446b50..0x140447cb5`).

use std::collections::HashSet;

use anyhow::{Result, bail};

use crate::assets::chara::paths::EquipSlot;

/// SqPack path to the Global 7.58 equipment parameter table.
pub const EQP_PATH: &str = "chara/xls/equipmentparameter/equipmentparameter.eqp";

/// Entries per populated block in `equipmentparameter.eqp`.
pub const EQP_BLOCK_ENTRIES: usize = 160;

/// Retail default all-visible EQP mask loaded from `0x1422db208` when a slot has no gear entry.
pub const DEFAULT_EQP_MASK: [u8; 8] = [0x00, 0x3F, 0x60, 0x70, 0x00, 0xE0, 0x3F, 0x00];

/// Equipped 5-slot armor set IDs (`eXXXX`; `0` = naked/unequipped).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EqpEquippedSets {
    pub met: u16,
    pub top: u16,
    pub glv: u16,
    pub dwn: u16,
    pub sho: u16,
}

/// Retail 8-byte merged active EQP bitmask produced by `EqpFile::merge_equipped`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergedEqpFlags(pub [u8; 8]);

impl Default for MergedEqpFlags {
    fn default() -> Self {
        Self(DEFAULT_EQP_MASK)
    }
}

impl MergedEqpFlags {
    #[must_use]
    pub const fn bytes(self) -> [u8; 8] {
        self.0
    }

    /// Returns `true` when an entire armor slot is hidden by a higher-priority slot
    /// (e.g. a full-body robe hiding `glv`/`dwn`, or full-leg pants hiding `sho`).
    #[must_use]
    pub const fn is_slot_hidden(self, slot: EquipSlot) -> bool {
        let b = self.0;
        match slot {
            EquipSlot::Met => (b[0] & 0x01) != 0 && (b[1] & 0x04) == 0,
            EquipSlot::Top => false,
            EquipSlot::Glv => (b[0] & 0x01) != 0 && (b[1] & 0x02) == 0,
            EquipSlot::Dwn => (b[0] & 0x01) != 0 && (b[1] & 0x01) == 0,
            EquipSlot::Sho => (b[2] & 0x01) != 0 && (b[2] & 0x20) == 0,
        }
    }

    /// Returns `true` when the character's tail mesh (`tXXXX_til.mdl`) should be hidden.
    #[must_use]
    pub const fn is_tail_hidden(self) -> bool {
        let b = self.0;
        let top_hides = (b[0] & 0x01) != 0 && (b[1] & 0x10) == 0;
        let dwn_hides = (b[2] & 0x01) != 0 && (b[2] & 0x40) == 0;
        top_hides || dwn_hides
    }

    /// Returns `true` when the entire hair mesh (`hXXXX_hir.mdl`) should be hidden by headwear.
    ///
    /// Matches retail `0x140447a45..0x140447b35`: `hair_mode = (b[5] >> 1) & 7`, `switch (hair_mode - 1)`:
    /// - `0` / `7`: hides nothing (e.g. `e5012` spectacles, circlets)
    /// - `1` / `5`: keeps hair mesh visible, hides `atr_kam` scalp only (e.g. `e0007` hats)
    /// - `2` / `3` / `4`: hides full hair mesh (e.g. `e0003` Celata, `e0081` helm, `e0105` mask)
    /// - `6`: keeps hair mesh visible, hides `atr_kam` + `atr_bak`
    #[must_use]
    pub const fn is_hair_hidden(self) -> bool {
        let b = self.0;
        if (b[5] & 0x01) == 0 {
            return false;
        }
        let hair_mode = (b[5] >> 1) & 0x07;
        matches!(hair_mode, 2..=4)
    }

    /// Returns `true` when Miqo'te/Elezen/Lalafell ears (`atr_mim`) are hidden by headwear.
    #[must_use]
    pub const fn is_ear_hidden(self) -> bool {
        (self.0[5] & 0x01) != 0 && (self.0[6] & 0x04) == 0
    }

    /// Returns `true` when Miqo'te top ears / Viera `zear` (`atr_top`) are hidden by headwear.
    #[must_use]
    pub const fn is_zear_hidden(self) -> bool {
        (self.0[5] & 0x01) != 0 && (self.0[6] & 0x08) == 0
    }

    /// Returns `true` when Au Ra horns (`atr_hrn`) are hidden by headwear.
    #[must_use]
    pub const fn is_horn_hidden(self) -> bool {
        (self.0[5] & 0x01) != 0 && (self.0[6] & 0x10) == 0
    }

    /// Returns the set of hair/head attribute names (`atr_kam`, `atr_bak`, `atr_mim`, `atr_top`,
    /// `atr_hrn`) hidden on racial hair/face/head meshes by the active headwear flags.
    ///
    /// Matches retail `0x140447a45..0x140447cb5` (`dec eax` 1-based jump table on `(b[5] >> 1) & 7`).
    #[must_use]
    pub fn hidden_hair_attributes(self) -> HashSet<&'static str> {
        let b = self.0;
        let mut hidden = HashSet::new();
        if (b[5] & 0x01) == 0 {
            return hidden;
        }
        let hair_mode = (b[5] >> 1) & 0x07;
        match hair_mode {
            1 | 5 => {
                hidden.insert("atr_kam");
            }
            6 => {
                hidden.insert("atr_kam");
                hidden.insert("atr_bak");
            }
            _ => {}
        }
        if (b[6] & 0x04) == 0 {
            hidden.insert("atr_mim");
        }
        if (b[6] & 0x08) == 0 {
            hidden.insert("atr_top");
        }
        if (b[6] & 0x10) == 0 {
            hidden.insert("atr_hrn");
        }
        hidden
    }

    /// Returns the set of `.mdl` attribute names (`atr_*`) hidden on `slot` by this merged EQP mask.
    #[must_use]
    pub fn hidden_attributes_for_slot(self, slot: EquipSlot) -> HashSet<&'static str> {
        let mut hidden = HashSet::new();
        match slot {
            EquipSlot::Met => {}
            EquipSlot::Top => collect_top_hidden(self.0, &mut hidden),
            EquipSlot::Glv => collect_glv_hidden(self.0, &mut hidden),
            EquipSlot::Dwn => collect_dwn_hidden(self.0, &mut hidden),
            EquipSlot::Sho => collect_sho_hidden(self.0, &mut hidden),
        }
        hidden
    }

    /// Returns `true` if `attr_name` (e.g. `"atr_hiz"`, `"atr_sne"`, `"atr_ude"`) on `slot`
    /// should be hidden according to the merged EQP mask.
    #[must_use]
    pub fn is_attribute_hidden(self, slot: EquipSlot, attr_name: &str) -> bool {
        self.hidden_attributes_for_slot(slot).contains(attr_name)
    }
}

fn collect_boot_hidden_on_lower(b: [u8; 8], hidden: &mut HashSet<&'static str>) {
    if (b[4] & 0x01) == 0 {
        return;
    }
    let dwn_leg = b[2] & 0x0C;
    let sho_prio = (b[4] >> 1) & 0x04;
    if dwn_leg > sho_prio {
        return;
    }
    match (b[4] >> 1) & 0x03 {
        2 => {
            hidden.insert("atr_sne");
        }
        3 => {
            hidden.insert("atr_sne");
            hidden.insert("atr_hiz");
        }
        _ => {}
    }
}

fn collect_top_hidden(b: [u8; 8], hidden: &mut HashSet<&'static str>) {
    // Head collar/neck interaction (0x140446be3..0x140446c83)
    if (b[5] & 0x01) != 0 {
        let head_neck = b[5] & 0x10;
        let top_neck = (b[0] >> 3) & 0x10;
        if top_neck < head_neck {
            hidden.insert("atr_nek");
        }
    }

    // Glove sleeve interaction (0x140446c83..0x140446d85)
    if (b[3] & 0x01) != 0 {
        let top_sleeve = b[0] & 0x18;
        let glv_prio = b[3] & 0x08;
        if top_sleeve <= glv_prio {
            match (b[3] >> 1) & 0x03 {
                2 => {
                    hidden.insert("atr_hij");
                }
                3 => {
                    hidden.insert("atr_hij");
                    hidden.insert("atr_ude");
                }
                _ => {}
            }
        }
    }

    // Long coat / robe boot interaction (0x140446d85..0x140446e8a)
    collect_boot_hidden_on_lower(b, hidden);
}

fn collect_glv_hidden(b: [u8; 8], hidden: &mut HashSet<&'static str>) {
    // Top sleeves overriding forearm of gloves (0x140446f50..0x140446fd9)
    if (b[0] & 0x01) != 0 {
        let top_sleeve = b[0] & 0x18;
        let glv_prio = b[3] & 0x08;
        if top_sleeve > glv_prio {
            hidden.insert("atr_arm");
        }
    }
}

fn collect_dwn_hidden(b: [u8; 8], hidden: &mut HashSet<&'static str>) {
    // Waist / coat overlap (0x140447106..0x140447185)
    let mut show_lpd = true;
    if (b[0] & 0x01) != 0 && (b[0] & 0x06) != 0 {
        hidden.insert("atr_kod");
        show_lpd = (b[0] & 0x06) != 4;
    }

    // Boot height hiding dwn knee/shin flaps (0x140447185..0x14044728a)
    collect_boot_hidden_on_lower(b, hidden);

    if !show_lpd {
        hidden.insert("atr_lpd");
    }
}

fn collect_sho_hidden(b: [u8; 8], hidden: &mut HashSet<&'static str>) {
    // Top & Dwn interactions on boots (0x1404473c0..0x1404474a8)
    let mut show_lpd = true;
    if (b[0] & 0x01) != 0 {
        show_lpd = (b[0] & 0x06) != 4;
    }
    if (b[2] & 0x01) != 0 {
        if ((b[2] >> 1) & 0x01) != 0 {
            show_lpd = false;
        }
        let dwn_leg = b[2] & 0x0C;
        let sho_prio = (b[4] >> 1) & 0x04;
        if dwn_leg > sho_prio {
            hidden.insert("atr_leg");
            show_lpd = false;
        }
    }
    if !show_lpd {
        hidden.insert("atr_lpd");
    }
}

/// Parsed sparse 64-block `equipmentparameter.eqp` table.
#[derive(Clone, Debug)]
pub struct EqpFile {
    block_mask: u64,
    data: Vec<u8>,
}

impl EqpFile {
    /// Parses a Global 7.58 `equipmentparameter.eqp` buffer.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 8 {
            bail!("EQP file too short ({} bytes)", bytes.len());
        }
        let mask_bytes: [u8; 8] = bytes[0..8].try_into()?;
        let block_mask = u64::from_le_bytes(mask_bytes);
        let populated_blocks = usize::try_from(block_mask.count_ones())?;
        let required_bytes = populated_blocks * EQP_BLOCK_ENTRIES * 8;
        if bytes.len() < required_bytes {
            bail!(
                "EQP truncated: block_mask=0x{block_mask:016X} needs {required_bytes}B, got {}B",
                bytes.len()
            );
        }
        Ok(Self {
            block_mask,
            data: bytes.to_vec(),
        })
    }

    #[must_use]
    pub const fn block_mask(&self) -> u64 {
        self.block_mask
    }

    /// Looks up the raw 8-byte EQP entry for `set_id` (`None` for `set_id == 0` or unmapped block).
    ///
    /// Note: entry `0` of block `0` stores the 64-bit `block_mask` header, never gear flags.
    #[must_use]
    pub fn entry(&self, set_id: u16) -> Option<[u8; 8]> {
        if set_id == 0 {
            return None;
        }
        let idx_total = usize::from(set_id);
        let block = idx_total / EQP_BLOCK_ENTRIES;
        let idx = idx_total % EQP_BLOCK_ENTRIES;
        if block >= 64 || ((self.block_mask >> block) & 1) == 0 {
            return None;
        }
        let lower_mask = (1u64 << block) - 1;
        let populated_below = (self.block_mask & lower_mask).count_ones() as usize;
        let byte_off = (populated_below * EQP_BLOCK_ENTRIES + idx) * 8;
        let slice = self.data.get(byte_off..byte_off + 8)?;
        slice.try_into().ok()
    }

    /// Retail 5-slot active-mask merger (`0x14042aac0..0x14042ac5c`).
    ///
    /// Combines `met`, `top`, `glv`, `dwn`, `sho` entries, honoring slot-override bits
    /// (`top` overriding `met`/`glv`/`dwn`, `dwn` overriding `sho`), `hat_hidden`, and the
    /// glove-sleeve / boot-height bit-priority updates on bytes `0` and `2`.
    #[must_use]
    pub fn merge_equipped(&self, sets: EqpEquippedSets, hat_hidden: bool) -> MergedEqpFlags {
        let mut out = DEFAULT_EQP_MASK;
        let top = self.entry(sets.top);

        let met_src = match top {
            Some(t) if (t[1] & 0x04) == 0 => Some(t),
            _ if hat_hidden => None,
            _ => self.entry(sets.met),
        };
        let glv_src = match top {
            Some(t) if (t[1] & 0x02) == 0 => Some(t),
            _ => self.entry(sets.glv),
        };
        let dwn_src = match top {
            Some(t) if (t[1] & 0x01) == 0 => Some(t),
            _ => self.entry(sets.dwn),
        };
        let sho_src = match dwn_src {
            Some(d) if (d[2] & 0x20) == 0 => Some(d),
            _ => self.entry(sets.sho),
        };

        if let Some(m) = met_src {
            out[5] = m[5];
            out[6] = m[6];
            out[7] = m[7];
        }
        if let Some(t) = top {
            out[0] = t[0];
            out[1] = t[1];
        }
        if let Some(g) = glv_src {
            out[3] = g[3];
        }
        if let Some(d) = dwn_src {
            out[2] = d[2];
        }
        if let Some(s) = sho_src {
            out[4] = s[4];
        }

        // Glove sleeve priority adjustment on byte 0 (0x14042abc5..0x14042ac01)
        match (out[3] >> 1) & 0x03 {
            2 => {
                let dl = out[0];
                let al = dl >> 5;
                out[0] = ((al.wrapping_mul(0xF0) ^ dl) & 0x18) ^ dl;
            }
            3 => {
                let dl = out[0];
                let al = dl >> 6;
                out[0] = ((al.wrapping_mul(0xF0) ^ dl) & 0x18) ^ dl;
            }
            _ => {}
        }

        // Boot height priority adjustment on byte 2 (0x14042ac03..0x14042ac3b)
        match (out[4] >> 1) & 0x03 {
            2 => {
                let dl = out[2];
                let al = dl >> 4;
                out[2] = ((al.wrapping_mul(0xF8) ^ dl) & 0x0C) ^ dl;
            }
            3 => {
                out[2] &= 0xF3;
            }
            _ => {}
        }

        MergedEqpFlags(out)
    }
}

/// Convenience wrapper matching `MergedEqpFlags::hidden_attributes_for_slot`.
#[must_use]
pub fn hidden_attributes_for_slot(
    merged: MergedEqpFlags,
    slot: EquipSlot,
) -> HashSet<&'static str> {
    merged.hidden_attributes_for_slot(slot)
}

/// Convenience wrapper matching `MergedEqpFlags::is_attribute_hidden`.
#[must_use]
pub fn is_attribute_hidden(merged: MergedEqpFlags, slot: EquipSlot, attr_name: &str) -> bool {
    merged.is_attribute_hidden(slot, attr_name)
}
