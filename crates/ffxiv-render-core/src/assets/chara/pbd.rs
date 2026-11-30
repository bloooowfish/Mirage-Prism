//! Pure parser and cross-race bone deformer math for FFXIV 7.58
//! `chara/xls/boneDeformer/human.pbd`.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec4};

use crate::assets::{read_cstr, read_f32, read_u16, read_u32};

/// SqPack path to the human PreBoneDeformer tree.
pub const HUMAN_PBD_PATH: &str = "chara/xls/boneDeformer/human.pbd";

/// Single racial node in `human.pbd`.
#[derive(Clone, Debug)]
pub struct PbdRaceEntry {
    /// Racial skeleton code (e.g. `101` for `c0101`, `1801` for `c1801`).
    pub race_code: u16,
    /// Parent racial skeleton code in the deformer tree (`None` for root `c0101`).
    pub parent_race: Option<u16>,
    /// Base racial height/scale stored in the PBD header.
    pub scale: f32,
    /// Parent-relative (`parent -> this race`) per-bone 3x4 affine deformer matrices.
    pub bones: HashMap<String, Mat4>,
}

/// Parsed `chara/xls/boneDeformer/human.pbd` racial deformer tree.
#[derive(Clone, Debug)]
pub struct HumanPbd {
    entries: HashMap<u16, PbdRaceEntry>,
}

#[derive(Clone, Copy)]
struct RawHeader {
    race_code: u16,
    tree_idx: u16,
    deform_offset: u32,
    scale: f32,
}

#[derive(Clone, Copy)]
struct RawTreeNode {
    parent_node: i16,
    header_idx: i16,
}

fn read_i16(bytes: &[u8], off: usize) -> Result<i16> {
    Ok(read_u16(bytes, off)? as i16)
}

fn parse_deformer_block(bytes: &[u8], deform_offset: usize) -> Result<HashMap<String, Mat4>> {
    if deform_offset == 0 {
        return Ok(HashMap::new());
    }
    if deform_offset + 4 > bytes.len() {
        bail!("PBD deformer block offset 0x{deform_offset:X} out of bounds");
    }
    let bone_count = usize::try_from(read_u32(bytes, deform_offset)?)?;
    let name_offs_start = deform_offset + 4;
    let name_offs_end = name_offs_start
        .checked_add(bone_count * 2)
        .context("PBD name offset table overflow")?;
    if name_offs_end > bytes.len() {
        bail!("PBD deformer block truncated in name offsets");
    }

    let mat_start = (name_offs_end + 3) & !3;
    let mat_end = mat_start
        .checked_add(bone_count * 48)
        .context("PBD matrix table overflow")?;
    if mat_end > bytes.len() {
        bail!("PBD deformer block truncated in matrix table");
    }

    let mut bones = HashMap::with_capacity(bone_count);
    for i in 0..bone_count {
        let rel_name_off = usize::from(read_u16(bytes, name_offs_start + i * 2)?);
        let abs_name_off = deform_offset
            .checked_add(rel_name_off)
            .context("PBD bone name offset overflow")?;
        let bone_name = read_cstr(bytes, abs_name_off);
        let m_off = mat_start + i * 48;
        let mut m = [0.0f32; 12];
        for (k, slot) in m.iter_mut().enumerate() {
            *slot = read_f32(bytes, m_off + k * 4)?;
        }
        // Row-major 3x4 affine matrix:
        // [ m[0] m[1] m[2] m[3]  ]
        // [ m[4] m[5] m[6] m[7]  ]
        // [ m[8] m[9] m[10] m[11]]
        // [ 0    0    0    1     ]
        let mat = Mat4::from_cols(
            Vec4::new(m[0], m[4], m[8], 0.0),
            Vec4::new(m[1], m[5], m[9], 0.0),
            Vec4::new(m[2], m[6], m[10], 0.0),
            Vec4::new(m[3], m[7], m[11], 1.0),
        );
        if !bone_name.is_empty() {
            bones.insert(bone_name, mat);
        }
    }
    Ok(bones)
}

impl HumanPbd {
    /// Parses a Global 7.58 `human.pbd` binary buffer.
    ///
    /// Layout:
    /// - `u32 count`
    /// - `count × 12B` headers `(u16 race_code, u16 tree_idx, u32 deform_offset, f32 scale)`
    /// - `count × 8B` tree nodes `(i16 parent_node, i16 first_child, i16 next_sibling, i16 header_idx)`
    /// - Variable-length per-race deformer blocks at `deform_offset`.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 4 {
            bail!("PBD file too short ({} bytes)", bytes.len());
        }
        let count = usize::try_from(read_u32(bytes, 0)?)?;
        let headers_end = 4usize
            .checked_add(count * 12)
            .context("PBD header table overflow")?;
        let tree_end = headers_end
            .checked_add(count * 8)
            .context("PBD tree table overflow")?;
        if bytes.len() < tree_end {
            bail!(
                "PBD truncated (need {tree_end}B for {count} entries, got {}B)",
                bytes.len()
            );
        }

        let mut headers = Vec::with_capacity(count);
        for i in 0..count {
            let off = 4 + i * 12;
            headers.push(RawHeader {
                race_code: read_u16(bytes, off)?,
                tree_idx: read_u16(bytes, off + 2)?,
                deform_offset: read_u32(bytes, off + 4)?,
                scale: read_f32(bytes, off + 8)?,
            });
        }

        let mut nodes = Vec::with_capacity(count);
        for i in 0..count {
            let off = headers_end + i * 8;
            nodes.push(RawTreeNode {
                parent_node: read_i16(bytes, off)?,
                header_idx: read_i16(bytes, off + 6)?,
            });
        }

        let mut entries = HashMap::with_capacity(count);
        for hdr in &headers {
            let parent_race = nodes
                .get(usize::from(hdr.tree_idx))
                .and_then(|node| usize::try_from(node.parent_node).ok())
                .and_then(|parent_node_idx| nodes.get(parent_node_idx))
                .and_then(|parent_node| usize::try_from(parent_node.header_idx).ok())
                .and_then(|parent_hdr_idx| headers.get(parent_hdr_idx))
                .map(|parent_hdr| parent_hdr.race_code);
            let bones = parse_deformer_block(bytes, usize::try_from(hdr.deform_offset)?)?;
            entries.insert(
                hdr.race_code,
                PbdRaceEntry {
                    race_code: hdr.race_code,
                    parent_race,
                    scale: hdr.scale,
                    bones,
                },
            );
        }

        Ok(Self { entries })
    }

    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn entry(&self, race_code: u16) -> Option<&PbdRaceEntry> {
        self.entries.get(&race_code)
    }

    /// Returns the immediate parent race code in the PBD tree (`None` for root `c0101` or unknown).
    #[must_use]
    pub fn parent_race(&self, race_code: u16) -> Option<u16> {
        self.entries.get(&race_code).and_then(|e| e.parent_race)
    }

    /// Returns the base racial scale factor from the PBD header.
    #[must_use]
    pub fn race_scale(&self, race_code: u16) -> Option<f32> {
        self.entries.get(&race_code).map(|e| e.scale)
    }

    /// Returns the raw parent-relative per-bone deformer map stored on `race_code`.
    #[must_use]
    pub fn bone_deformers(&self, race_code: u16) -> Option<&HashMap<String, Mat4>> {
        self.entries.get(&race_code).map(|e| &e.bones)
    }

    /// Returns the chain `[race_code, parent, ..., root]` walking up to the PBD root.
    #[must_use]
    pub fn ancestor_chain(&self, race_code: u16) -> Vec<u16> {
        let mut chain = Vec::new();
        let mut current = Some(race_code);
        while let Some(race) = current {
            if !self.entries.contains_key(&race) || chain.contains(&race) || chain.len() >= 16 {
                break;
            }
            chain.push(race);
            current = self.parent_race(race);
        }
        chain
    }

    /// Computes the composite per-bone affine deformer transforming a mesh authored for
    /// `source_race` onto `target_race`.
    ///
    /// Because each `human.pbd` node stores parent-relative (`parent -> node`) matrices:
    /// - When `source_race == target_race`, returns an empty map (identity).
    /// - When `source_race` is an ancestor of `target_race` (e.g. `c0101 -> c1801` via `c0201`),
    ///   composes `D[c1801] * D[c0201]` directly with no matrix inversion.
    /// - For cross-branch pairs (e.g. `c0201 -> c0301`), composes through their lowest common
    ///   ancestor `L`: `D(L -> target) * D(L -> source).inverse()`.
    #[must_use]
    pub fn compute_deformer(&self, target_race: u16, source_race: u16) -> HashMap<String, Mat4> {
        if target_race == source_race {
            return HashMap::new();
        }
        let target_chain = self.ancestor_chain(target_race);
        let source_chain = self.ancestor_chain(source_race);
        if target_chain.is_empty() || source_chain.is_empty() {
            return HashMap::new();
        }

        // Find lowest common ancestor (first race in target_chain also in source_chain).
        let Some((target_lca_idx, source_lca_idx)) =
            target_chain.iter().enumerate().find_map(|(ti, race)| {
                source_chain
                    .iter()
                    .position(|sr| sr == race)
                    .map(|si| (ti, si))
            })
        else {
            return HashMap::new();
        };

        // Steps from child-of-LCA down to target / source (excluding LCA itself).
        let down_steps: Vec<u16> = target_chain[..target_lca_idx]
            .iter()
            .copied()
            .rev()
            .collect();
        let up_steps: Vec<u16> = source_chain[..source_lca_idx]
            .iter()
            .copied()
            .rev()
            .collect();

        let mut bone_names: HashSet<&str> = HashSet::new();
        for race in down_steps.iter().chain(up_steps.iter()) {
            if let Some(entry) = self.entries.get(race) {
                for name in entry.bones.keys() {
                    bone_names.insert(name.as_str());
                }
            }
        }

        let mut result = HashMap::with_capacity(bone_names.len());
        for bone_name in bone_names {
            let mut m_down = Mat4::IDENTITY;
            for &race in &down_steps {
                if let Some(m) = self.entries.get(&race).and_then(|e| e.bones.get(bone_name)) {
                    m_down = *m * m_down;
                }
            }
            let mat = if up_steps.is_empty() {
                m_down
            } else {
                let mut m_up = Mat4::IDENTITY;
                for &race in &up_steps {
                    if let Some(m) = self.entries.get(&race).and_then(|e| e.bones.get(bone_name)) {
                        m_up = *m * m_up;
                    }
                }
                m_down * m_up.inverse()
            };
            result.insert(bone_name.to_string(), mat);
        }
        result
    }
}
