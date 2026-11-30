//! Pure parser and fallback resolver for FFXIV 7.58 `.eqdp`
//! (`chara/xls/charadb/{equipment,accessory}deformerparameter/cXXXX.eqdp`) files.

use anyhow::{Context, Result, bail};

use crate::assets::chara::paths::{AccessorySlot, EquipSlot};
use crate::assets::read_u16;

/// Sentinel offset in an `.eqdp` block offset table indicating an empty block.
pub const EQDP_EMPTY_BLOCK: u16 = 0xFFFF;

/// Default Hyur Midlander Male fallback race code (`c0101`).
pub const EQDP_ROOT_FALLBACK_RACE: u16 = 101;

/// Per-slot availability flags extracted from a 2-bit `.eqdp` slot entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EqdpSlotFlags {
    /// Bit 0 (`0x1`): Race-specific `.mtrl` material exists for this set/slot.
    pub has_material: bool,
    /// Bit 1 (`0x2`): Race-specific `.mdl` geometry exists for this set/slot.
    pub has_model: bool,
}

impl EqdpSlotFlags {
    #[must_use]
    pub const fn from_two_bits(bits: u16) -> Self {
        Self {
            has_material: (bits & 0x1) != 0,
            has_model: (bits & 0x2) != 0,
        }
    }
}

/// Parsed `.eqdp` table for one racial skeleton (`cXXXX`).
#[derive(Clone, Debug)]
pub struct EqdpFile {
    id: u16,
    block_size: u16,
    block_count: u16,
    block_offsets: Vec<u16>,
    entries: Vec<u16>,
}

impl EqdpFile {
    /// Parses a Global 7.58 `.eqdp` binary buffer.
    ///
    /// Layout:
    /// - `u16 id`
    /// - `u16 block_size` (64 in Global 7.58; read dynamically)
    /// - `u16 block_count`
    /// - `block_count × u16 block_offsets` (`0xFFFF` = empty block)
    /// - Contiguous `u16` entry blocks addressed by `block_offsets[bi] + ei`.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 6 {
            bail!("EQDP file too short ({} bytes)", bytes.len());
        }
        let id = read_u16(bytes, 0)?;
        let block_size = read_u16(bytes, 2)?;
        let block_count = read_u16(bytes, 4)?;
        if block_size == 0 {
            bail!("EQDP block_size cannot be 0");
        }
        let offsets_bytes = usize::from(block_count) * 2;
        let data_start = 6usize
            .checked_add(offsets_bytes)
            .context("EQDP offset table overflow")?;
        if bytes.len() < data_start {
            bail!(
                "EQDP truncated in block offset table (need {data_start}B, got {}B)",
                bytes.len()
            );
        }

        let mut block_offsets = Vec::with_capacity(usize::from(block_count));
        for i in 0..usize::from(block_count) {
            block_offsets.push(read_u16(bytes, 6 + i * 2)?);
        }

        let entry_count = (bytes.len() - data_start) / 2;
        let mut entries = Vec::with_capacity(entry_count);
        for i in 0..entry_count {
            entries.push(read_u16(bytes, data_start + i * 2)?);
        }

        Ok(Self {
            id,
            block_size,
            block_count,
            block_offsets,
            entries,
        })
    }

    #[must_use]
    pub const fn id(&self) -> u16 {
        self.id
    }

    #[must_use]
    pub const fn block_size(&self) -> u16 {
        self.block_size
    }

    #[must_use]
    pub const fn block_count(&self) -> u16 {
        self.block_count
    }

    /// Looks up the raw 16-bit packed entry for `set_id` (returns `0` if empty or out of bounds).
    #[must_use]
    pub fn raw_entry(&self, set_id: u16) -> u16 {
        let block_size = usize::from(self.block_size);
        let set_idx = usize::from(set_id);
        let block_idx = set_idx / block_size;
        let entry_in_block = set_idx % block_size;
        let Some(&block_off) = self.block_offsets.get(block_idx) else {
            return 0;
        };
        if block_off == EQDP_EMPTY_BLOCK {
            return 0;
        }
        let entry_idx = usize::from(block_off).saturating_add(entry_in_block);
        self.entries.get(entry_idx).copied().unwrap_or(0)
    }

    /// Returns `(has_material, has_model)` for `set_id` and 0-based slot index `slot_idx` (`0..5`).
    #[must_use]
    pub fn slot_flags(&self, set_id: u16, slot_idx: u8) -> EqdpSlotFlags {
        if slot_idx >= 5 {
            return EqdpSlotFlags::default();
        }
        let shift = u32::from(slot_idx) * 2;
        let bits = (self.raw_entry(set_id) >> shift) & 0x3;
        EqdpSlotFlags::from_two_bits(bits)
    }

    #[must_use]
    pub fn equip_slot_flags(&self, set_id: u16, slot: EquipSlot) -> EqdpSlotFlags {
        self.slot_flags(set_id, slot.imc_part_slot())
    }

    #[must_use]
    pub fn accessory_slot_flags(&self, set_id: u16, slot: AccessorySlot) -> EqdpSlotFlags {
        self.slot_flags(set_id, slot.imc_part_slot())
    }
}

/// Returns the SqPack path for a race's equipment or accessory `.eqdp` table.
#[must_use]
pub fn eqdp_path(race_code: u16, is_accessory: bool) -> String {
    if is_accessory {
        format!("chara/xls/charadb/accessorydeformerparameter/c{race_code:04}.eqdp")
    } else {
        format!("chara/xls/charadb/equipmentdeformerparameter/c{race_code:04}.eqdp")
    }
}

/// Resolves `(model_race, mat_race)` for a character of `target_race` wearing `set_id`
/// in `slot_idx` (`0..5`), walking up the `human.pbd` parent chain via `pbd_parent_fn`.
///
/// - `eqdp_lookup(race_code, set_id, slot_idx)` returns that race's `EqdpSlotFlags` if loaded.
/// - `pbd_parent_fn(race_code)` returns the parent race code from `HumanPbd::parent_race`.
///
/// If a model race is found on a closer descendant than a material race (e.g. `c0201` has
/// `has_model=true, has_material=false` while parent `c0101` has `has_material=true`, as on
/// `e5012` spectacles), this returns `(201, 101)`. If neither is found anywhere along the
/// chain, falls back to `c0101` (`101`).
#[must_use]
pub fn resolve_slot_race(
    target_race: u16,
    slot_idx: u8,
    set_id: u16,
    mut eqdp_lookup: impl FnMut(u16, u16, u8) -> Option<EqdpSlotFlags>,
    pbd_parent_fn: impl Fn(u16) -> Option<u16>,
) -> (u16, u16) {
    let mut model_race: Option<u16> = None;
    let mut mat_race: Option<u16> = None;
    let mut visited = [0u16; 16];
    let mut visited_len = 0usize;
    let mut current = Some(target_race);

    while let Some(race) = current {
        if visited_len >= visited.len() || visited[..visited_len].contains(&race) {
            break;
        }
        visited[visited_len] = race;
        visited_len += 1;

        if let Some(flags) = eqdp_lookup(race, set_id, slot_idx) {
            if model_race.is_none() && flags.has_model {
                model_race = Some(race);
            }
            if mat_race.is_none() && flags.has_material {
                mat_race = Some(race);
            }
            if model_race.is_some() && mat_race.is_some() {
                break;
            }
        }

        let next = pbd_parent_fn(race);
        if next.is_some() {
            current = next;
        } else if race != EQDP_ROOT_FALLBACK_RACE
            && !visited[..visited_len].contains(&EQDP_ROOT_FALLBACK_RACE)
        {
            current = Some(EQDP_ROOT_FALLBACK_RACE);
        } else {
            current = None;
        }
    }

    let resolved_model = model_race.unwrap_or(EQDP_ROOT_FALLBACK_RACE);
    let resolved_mat = mat_race.unwrap_or(resolved_model);
    (resolved_model, resolved_mat)
}
