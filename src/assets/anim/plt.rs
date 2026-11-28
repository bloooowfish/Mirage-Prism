use std::collections::HashMap;

use anyhow::{Context, Result, bail};

use super::pap::PapModelType;
use crate::assets::{read_cstr, read_u16, read_u32};

/// Retail SqPack path for the resident animation redirect table.
pub const PAPLOADTABLE_PATH: &str = "chara/xls/animation/paploadtable.plt";

const PLT_HEADER_SIZE: usize = 0x10;
const PLT_ANIM_ENTRY_SIZE: usize = 12;
const PLT_MODEL_ENTRY_SIZE: usize = 0xA8;
const PLT_OVERRIDE_BIT_BYTES: usize = 160;
const PLT_REDIRECT_GROUP_BYTES: usize = 32;
const PLT_REDIRECT_ENTRY_BYTES: usize = 8;

/// `bt_common/resident/idle` (Human & Demihuman standing resident animations).
const ANIM_IDX_RESIDENT_IDLE: usize = 0;
/// `bt_common/resident/monster` (Monster standing resident animations).
const ANIM_IDX_RESIDENT_MONSTER: usize = 17;

#[derive(Clone, Debug)]
struct PltAnimEntry {
    folder: String,
    name: String,
}

#[derive(Clone, Debug)]
struct PltModelEntry {
    redir_start_groups: u16,
    override_bits: [u8; PLT_OVERRIDE_BIT_BYTES],
}

/// Result of resolving a single `paploadtable.plt` animation slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PltResolvedPath {
    pub path: String,
    pub model_type: PapModelType,
    pub model_id: u16,
    pub anim_variant: u16,
    pub redirected: bool,
}

/// Parsed `chara/xls/animation/paploadtable.plt` resident animation redirect table.
#[derive(Clone, Debug)]
pub struct PapLoadTable {
    anims: Vec<PltAnimEntry>,
    anim_lookup: HashMap<(String, String), usize>,
    models: HashMap<(u16, u16, u16), PltModelEntry>,
    redirects: Vec<u8>,
    folder_strings: Vec<u8>,
}

impl PapLoadTable {
    /// Parses `chara/xls/animation/paploadtable.plt`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < PLT_HEADER_SIZE {
            bail!("PLT file too small ({} bytes)", data.len());
        }
        let anim_cnt = usize::from(read_u16(data, 0)?);
        let model_cnt = usize::from(read_u16(data, 2)?);
        let _redir_hint = read_u32(data, 4)?;
        let folder_off = read_u32(data, 8)? as usize;
        let name_off = read_u32(data, 12)? as usize;

        let anim_bytes = anim_cnt
            .checked_mul(PLT_ANIM_ENTRY_SIZE)
            .context("PLT animation table size overflow")?;
        let anim_end = PLT_HEADER_SIZE
            .checked_add(anim_bytes)
            .context("PLT animation table end overflow")?;
        let model_bytes = model_cnt
            .checked_mul(PLT_MODEL_ENTRY_SIZE)
            .context("PLT model table size overflow")?;
        let model_end = anim_end
            .checked_add(model_bytes)
            .context("PLT model table end overflow")?;

        if model_end > folder_off || folder_off > name_off || name_off > data.len() {
            bail!(
                "PLT section offsets out of order (model_end={model_end}, folder_off={folder_off}, name_off={name_off}, len={})",
                data.len()
            );
        }

        let folder_slice = &data[folder_off..name_off];
        let name_slice = &data[name_off..];

        let mut anims = Vec::with_capacity(anim_cnt);
        let mut anim_lookup = HashMap::with_capacity(anim_cnt);
        for i in 0..anim_cnt {
            let off = PLT_HEADER_SIZE + i * PLT_ANIM_ENTRY_SIZE;
            let _flags = read_u32(data, off)?;
            let fo = read_u32(data, off + 4)? as usize;
            let no = read_u32(data, off + 8)? as usize;
            let folder = read_cstr(folder_slice, fo);
            let name = read_cstr(name_slice, no);
            anim_lookup
                .entry((folder.to_ascii_lowercase(), name.to_ascii_lowercase()))
                .or_insert(i);
            anims.push(PltAnimEntry { folder, name });
        }

        let mut models = HashMap::with_capacity(model_cnt);
        for i in 0..model_cnt {
            let off = anim_end + i * PLT_MODEL_ENTRY_SIZE;
            let model_id = read_u16(data, off)?;
            let char_type = read_u16(data, off + 2)?;
            let anim_variant = read_u16(data, off + 4)?;
            let redir_start_groups = read_u16(data, off + 6)?;
            let mut override_bits = [0u8; PLT_OVERRIDE_BIT_BYTES];
            override_bits.copy_from_slice(&data[off + 8..off + PLT_MODEL_ENTRY_SIZE]);
            models.insert(
                (char_type, model_id, anim_variant),
                PltModelEntry {
                    redir_start_groups,
                    override_bits,
                },
            );
        }

        Ok(Self {
            anims,
            anim_lookup,
            models,
            redirects: data[model_end..folder_off].to_vec(),
            folder_strings: folder_slice.to_vec(),
        })
    }

    /// Looks up the `paploadtable.plt` animation index for `(folder, name)` case-insensitively
    /// (e.g. `("bt_common", "event_base/event_base_waiter") -> Some(3215)`).
    #[must_use]
    pub fn anim_index_for(&self, folder: &str, name: &str) -> Option<usize> {
        let key = (folder.to_ascii_lowercase(), name.to_ascii_lowercase());
        self.anim_lookup.get(&key).copied()
    }

    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Consumed in M3 tests and animation diagnostics")
    )]
    pub fn anim_count(&self) -> usize {
        self.anims.len()
    }

    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Consumed in M3 tests and animation diagnostics")
    )]
    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    /// Resolves a specific animation index (`0` = Human/Demihuman idle, `17` = Monster resident)
    /// for `(char_type, model_id, anim_variant)`.
    #[must_use]
    pub fn resolve_anim(
        &self,
        char_type: PapModelType,
        model_id: u16,
        anim_variant: u16,
        anim_idx: usize,
    ) -> Option<PltResolvedPath> {
        let anim = self.anims.get(anim_idx)?;
        let mut out_type = char_type;
        let mut out_id = model_id;
        let mut out_var = anim_variant.max(1);
        let mut out_folder = anim.folder.clone();
        let mut redirected = false;

        if let Some(entry) = self.models.get(&(char_type.as_u16(), model_id, out_var)) {
            let grp = anim_idx / 4;
            let byte_idx = grp / 8;
            let bit_idx = grp % 8;
            if let Some(&mask_byte) = entry.override_bits.get(byte_idx)
                && ((mask_byte >> bit_idx) & 1) != 0
            {
                let pop = popcount_before(&entry.override_bits, byte_idx, bit_idx);
                let group_index = usize::from(entry.redir_start_groups).saturating_add(pop);
                let roff = group_index
                    .saturating_mul(PLT_REDIRECT_GROUP_BYTES)
                    .saturating_add((anim_idx % 4) * PLT_REDIRECT_ENTRY_BYTES);
                if let (Ok(rmid), Ok(rtype), Ok(rvar), Ok(rfo)) = (
                    read_u16(&self.redirects, roff),
                    read_u16(&self.redirects, roff + 2),
                    read_u16(&self.redirects, roff + 4),
                    read_u16(&self.redirects, roff + 6),
                ) && (rmid != 0 || rvar != 0)
                    && let Ok(parsed_type) = PapModelType::from_u16(rtype)
                {
                    out_type = parsed_type;
                    out_id = rmid;
                    out_var = rvar.max(1);
                    out_folder = read_cstr(&self.folder_strings, usize::from(rfo));
                    redirected = true;
                }
            }
        }

        let path = format_pap_path(out_type, out_id, out_var, &out_folder, &anim.name);
        Some(PltResolvedPath {
            path,
            model_type: out_type,
            model_id: out_id,
            anim_variant: out_var,
            redirected,
        })
    }

    /// Returns ordered, deduplicated resident idle `.pap` candidate paths for
    /// `(char_type, model_id, base_variant)`:
    /// 1. PLT redirected path for `base_variant`
    /// 2. PLT redirected path for `a0001` (if `base_variant != 1`)
    /// 3. Direct un-redirected fallback for `base_variant`
    /// 4. Direct un-redirected fallback for `a0001` (if `base_variant != 1`)
    #[must_use]
    pub fn resolve_idle_pap_paths(
        &self,
        char_type: PapModelType,
        model_id: u16,
        base_variant: u16,
    ) -> Vec<String> {
        let anim_idx = if char_type == PapModelType::Monster {
            ANIM_IDX_RESIDENT_MONSTER
        } else {
            ANIM_IDX_RESIDENT_IDLE
        };
        let default_name = if char_type == PapModelType::Monster {
            "resident/monster"
        } else {
            "resident/idle"
        };
        let primary_var = base_variant.max(1);

        let mut candidates = Vec::with_capacity(4);
        if let Some(resolved) = self.resolve_anim(char_type, model_id, primary_var, anim_idx) {
            push_unique(&mut candidates, resolved.path);
        }
        if primary_var != 1
            && let Some(resolved) = self.resolve_anim(char_type, model_id, 1, anim_idx)
        {
            push_unique(&mut candidates, resolved.path);
        }
        push_unique(
            &mut candidates,
            format_pap_path(char_type, model_id, primary_var, "bt_common", default_name),
        );
        if primary_var != 1 {
            push_unique(
                &mut candidates,
                format_pap_path(char_type, model_id, 1, "bt_common", default_name),
            );
        }
        candidates
    }

    /// Returns ordered, deduplicated `.pap` candidate paths for an arbitrary `(folder, timeline_key)`
    /// (e.g. `("bt_common", "event_base/event_base_waiter")`):
    /// 1. PLT redirected path for `base_variant` (when `(folder, timeline_key)` is indexed in PLT)
    /// 2. PLT redirected path for `a0001` (if `base_variant != 1`)
    /// 3. Direct un-redirected fallback for `base_variant`
    /// 4. Direct un-redirected fallback for `a0001` (if `base_variant != 1`)
    #[must_use]
    pub fn resolve_timeline_pap_paths(
        &self,
        char_type: PapModelType,
        model_id: u16,
        base_variant: u16,
        folder: &str,
        timeline_key: &str,
    ) -> Vec<String> {
        let folder = folder.trim();
        let key = timeline_key.trim();
        if folder.is_empty() || key.is_empty() {
            return Vec::new();
        }
        let primary_var = base_variant.max(1);
        let mut candidates = Vec::with_capacity(4);
        if let Some(anim_idx) = self.anim_index_for(folder, key) {
            if let Some(resolved) = self.resolve_anim(char_type, model_id, primary_var, anim_idx) {
                push_unique(&mut candidates, resolved.path);
            }
            if primary_var != 1
                && let Some(resolved) = self.resolve_anim(char_type, model_id, 1, anim_idx)
            {
                push_unique(&mut candidates, resolved.path);
            }
        }
        push_unique(
            &mut candidates,
            format_pap_path(char_type, model_id, primary_var, folder, key),
        );
        if primary_var != 1 {
            push_unique(
                &mut candidates,
                format_pap_path(char_type, model_id, 1, folder, key),
            );
        }
        candidates
    }
}

fn popcount_before(bits: &[u8; PLT_OVERRIDE_BIT_BYTES], byte_idx: usize, bit_idx: usize) -> usize {
    let mut pop: usize = bits[..byte_idx]
        .iter()
        .map(|b| b.count_ones() as usize)
        .sum();
    let low_mask = (1u8 << bit_idx).wrapping_sub(1);
    pop += (bits[byte_idx] & low_mask).count_ones() as usize;
    pop
}

fn format_pap_path(
    model_type: PapModelType,
    model_id: u16,
    anim_variant: u16,
    folder: &str,
    name: &str,
) -> String {
    let (dir, prefix) = model_type.dir_and_prefix();
    format!("chara/{dir}/{prefix}{model_id:04}/animation/a{anim_variant:04}/{folder}/{name}.pap")
}

fn push_unique(out: &mut Vec<String>, candidate: String) {
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}
