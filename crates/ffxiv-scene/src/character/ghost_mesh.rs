//! Pure CPU bind-pose static triangle mesh baker for character placement ghosts and
//! footprint collision bounds (zero D3D11/Win32/app dependencies).

use std::collections::HashMap;

use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use half::f16;

use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::mdl::{RawMdl, RawMesh, RawSubmesh, RawVertexElement};
use crate::scene::character::assemble::{
    AssembledPartPlan, CharaAssemblyTables, assemble_character,
};
use crate::scene::character::spec::{CharacterAppearanceSpec, CharacterBounds};

pub const HUMAN_CMP_PATH: &str = "chara/xls/charamake/human.cmp";

/// Baked static triangle mesh in actor-local meters (already scaled by `effective_scale`
/// and racial `.pbd` deformer where applicable) ready for immutable ghost VB/IB upload.
#[derive(Clone, Debug)]
pub struct BakedCharacterGhostMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub bounds: CharacterBounds,
}

/// Computes the bitmask of `.mdl` attributes hidden by either an IMC `attribute_mask`
/// (`atr_*v_a..j` variant flags) or cross-slot `.eqp` hidden attribute names (`atr_hiz`, `atr_sne`,
/// `atr_ude`, `atr_hij`, `atr_kam`, `atr_mim`, etc.).
#[must_use]
pub fn compute_hidden_attr_bits(
    attributes: &[String],
    imc_attr_mask: u16,
    eqp_hidden_attrs: &[String],
) -> u32 {
    let mut hidden = 0u32;
    for (idx, name) in attributes.iter().enumerate() {
        if idx >= 32 {
            break;
        }
        if eqp_hidden_attrs.iter().any(|h| h == name) {
            hidden |= 1u32 << idx;
            continue;
        }
        let bytes = name.as_bytes();
        if bytes.len() >= 4
            && bytes[bytes.len() - 3] == b'v'
            && bytes[bytes.len() - 2] == b'_'
            && (b'a'..=b'j').contains(&bytes[bytes.len() - 1])
        {
            let bit = u16::from(bytes[bytes.len() - 1] - b'a');
            if (imc_attr_mask & (1u16 << bit)) == 0 {
                hidden |= 1u32 << idx;
            }
        }
    }
    hidden
}

/// Returns visible `(start_index, index_count)` index-buffer spans for `mesh` after filtering
/// submeshes matching `hidden_attr_bits`.
#[must_use]
pub fn visible_mesh_index_spans(
    mesh: &RawMesh,
    submeshes: &[RawSubmesh],
    hidden_attr_bits: u32,
) -> Vec<(u32, u32)> {
    if mesh.index_count == 0 {
        return Vec::new();
    }
    let start = usize::from(mesh.submesh_index);
    let count = usize::from(mesh.submesh_count);
    if hidden_attr_bits == 0 || count == 0 || start + count > submeshes.len() {
        return vec![(mesh.start_index, mesh.index_count)];
    }
    let slice = &submeshes[start..start + count];
    if slice
        .iter()
        .all(|s| (s.attribute_index_mask & hidden_attr_bits) == 0)
    {
        return vec![(mesh.start_index, mesh.index_count)];
    }
    let mut spans = Vec::with_capacity(slice.len());
    for sub in slice {
        if sub.index_count > 0 && (sub.attribute_index_mask & hidden_attr_bits) == 0 {
            spans.push((sub.index_offset, sub.index_count));
        }
    }
    spans
}

struct GhostMeshAccum {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
    min_b: Vec3,
    max_b: Vec3,
}

impl GhostMeshAccum {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            indices: Vec::new(),
            min_b: Vec3::splat(f32::INFINITY),
            max_b: Vec3::splat(f32::NEG_INFINITY),
        }
    }
}

fn decode_vertex_position(vb: &[u8], voff: usize, vertex_type: u8) -> Option<Vec3> {
    match vertex_type {
        14 => {
            let bytes = vb.get(voff..voff + 6)?;
            let x = f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            let y = f16::from_le_bytes([bytes[2], bytes[3]]).to_f32();
            let z = f16::from_le_bytes([bytes[4], bytes[5]]).to_f32();
            let v = Vec3::new(x, y, z);
            v.is_finite().then_some(v)
        }
        2 | 3 => {
            let bytes = vb.get(voff..voff + 12)?;
            let x = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let y = f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let z = f32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
            let v = Vec3::new(x, y, z);
            v.is_finite().then_some(v)
        }
        _ => None,
    }
}

fn decode_u8x4(vb: &[u8], mesh: &RawMesh, el: RawVertexElement, vi: usize) -> Option<[u8; 4]> {
    let st = usize::from(el.stream);
    if st >= 3 {
        return None;
    }
    let off = mesh.vertex_buffer_offsets[st] as usize
        + usize::from(el.offset)
        + vi * usize::from(mesh.vertex_buffer_strides[st]);
    let bytes = vb.get(off..off + 4)?;
    Some([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn build_mesh_deform_palette(
    mdl: &RawMdl,
    mesh: &RawMesh,
    pbd_deform: &HashMap<String, Mat4>,
) -> Option<Vec<Mat4>> {
    let bone_table = mdl.bone_tables.get(usize::from(mesh.bone_table_index))?;
    if bone_table.is_empty() {
        return None;
    }
    let mut palette = Vec::with_capacity(bone_table.len());
    let mut any_non_identity = false;
    for &mdl_bone_idx in bone_table {
        let mat = mdl
            .bone_names
            .get(usize::from(mdl_bone_idx))
            .and_then(|name| pbd_deform.get(name))
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        if mat != Mat4::IDENTITY {
            any_non_identity = true;
        }
        palette.push(mat);
    }
    any_non_identity.then_some(palette)
}

fn apply_pbd_deform(
    pos: Vec3,
    lod0_vb: &[u8],
    mesh: &RawMesh,
    vi: usize,
    skin_els: (RawVertexElement, RawVertexElement),
    palette: &[Mat4],
) -> Vec3 {
    let (Some(raw_w), Some(raw_i)) = (
        decode_u8x4(lod0_vb, mesh, skin_els.0, vi),
        decode_u8x4(lod0_vb, mesh, skin_els.1, vi),
    ) else {
        return pos;
    };
    let mut acc = Vec3::ZERO;
    let mut w_sum = 0.0f32;
    for lane in 0..4 {
        let w = f32::from(raw_w[lane]) * (1.0 / 255.0);
        if w <= 0.0 {
            continue;
        }
        let mat = palette
            .get(usize::from(raw_i[lane]))
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        acc += mat.transform_point3(pos) * w;
        w_sum += w;
    }
    if w_sum > 1e-4 && acc.is_finite() {
        acc / w_sum
    } else {
        pos
    }
}

fn append_part_meshes(
    mdl: &RawMdl,
    part: &AssembledPartPlan,
    pbd_deform: Option<&HashMap<String, Mat4>>,
    effective_scale: f32,
    out: &mut GhostMeshAccum,
) {
    let hidden_bits =
        compute_hidden_attr_bits(&mdl.attributes, part.attribute_mask, &part.hidden_attrs);
    for mesh in &mdl.meshes {
        if mesh.vertex_count == 0 || mesh.index_count < 3 {
            continue;
        }
        let spans = visible_mesh_index_spans(mesh, &mdl.submeshes, hidden_bits);
        if spans.is_empty() {
            continue;
        }
        let Some(&pos_el) = mesh.elements.iter().find(|e| e.vertex_usage == 0) else {
            continue;
        };
        let pos_stream = usize::from(pos_el.stream);
        if pos_stream >= 3 {
            continue;
        }
        let skin_els = mesh
            .elements
            .iter()
            .find(|e| e.vertex_usage == 1 && e.usage_index == 0)
            .copied()
            .zip(
                mesh.elements
                    .iter()
                    .find(|e| e.vertex_usage == 2 && e.usage_index == 0)
                    .copied(),
            );
        let deform_palette = pbd_deform.and_then(|d| build_mesh_deform_palette(mdl, mesh, d));

        let Ok(base_vertex) = u32::try_from(out.positions.len()) else {
            break;
        };
        let v_count = usize::from(mesh.vertex_count);
        let pos_base = mesh.vertex_buffer_offsets[pos_stream] as usize + usize::from(pos_el.offset);
        let pos_stride = usize::from(mesh.vertex_buffer_strides[pos_stream]);

        out.positions.reserve(v_count);
        for vi in 0..v_count {
            let voff = pos_base + vi * pos_stride;
            let mut p = decode_vertex_position(&mdl.lod0_vb, voff, pos_el.vertex_type)
                .unwrap_or(Vec3::ZERO);
            if let (Some(els), Some(palette)) = (skin_els, deform_palette.as_deref()) {
                p = apply_pbd_deform(p, &mdl.lod0_vb, mesh, vi, els, palette);
            }
            p *= effective_scale;
            if p.is_finite() {
                out.min_b = out.min_b.min(p);
                out.max_b = out.max_b.max(p);
                out.positions.push(p.to_array());
            } else {
                out.positions.push([0.0; 3]);
            }
        }

        for (start_idx, idx_count) in spans {
            let tri_indices = (idx_count / 3) * 3;
            let Some(start_byte) = (start_idx as usize).checked_mul(2) else {
                continue;
            };
            let Some(byte_len) = (tri_indices as usize).checked_mul(2) else {
                continue;
            };
            let Some(ib_slice) = mdl.lod0_ib.get(start_byte..start_byte + byte_len) else {
                continue;
            };
            out.indices.reserve(tri_indices as usize);
            for pair in ib_slice.chunks_exact(2) {
                let raw = u16::from_le_bytes([pair[0], pair[1]]);
                let clamped = if usize::from(raw) < v_count {
                    u32::from(raw)
                } else {
                    0
                };
                out.indices.push(base_vertex + clamped);
            }
        }
    }
}

/// Bakes a character appearance in bind pose into a merged static triangle mesh + tight local
/// `CharacterBounds` using caller-cached assembly tables.
pub fn bake_character_ghost_mesh_with_tables(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    cmp: Option<&HumanCmp>,
    appearance: &CharacterAppearanceSpec,
) -> Result<BakedCharacterGhostMesh> {
    let plan = assemble_character(assets, tables, cmp, appearance)
        .context("Assembling character appearance for ghost mesh")?;
    let mut accum = GhostMeshAccum::new();

    for part in &plan.parts {
        let Some(bytes) = assets.try_read_uncached(&part.mdl_path) else {
            continue;
        };
        let Ok(mdl) = RawMdl::parse(&bytes) else {
            continue;
        };
        let pbd_deform = part
            .source_race_code
            .filter(|&src| plan.race_code != 0 && src != plan.race_code)
            .and_then(|src| {
                tables
                    .pbd
                    .as_ref()
                    .map(|pbd| pbd.compute_deformer(plan.race_code, src))
            })
            .filter(|m| !m.is_empty());
        append_part_meshes(
            &mdl,
            part,
            pbd_deform.as_ref(),
            plan.effective_scale,
            &mut accum,
        );
    }

    let bounds =
        if accum.min_b.is_finite() && accum.max_b.is_finite() && accum.min_b.x <= accum.max_b.x {
            CharacterBounds::from_local_aabb(accum.min_b, accum.max_b, Mat4::IDENTITY)
        } else {
            CharacterBounds::from_fallback_height(
                1.7 * plan.effective_scale,
                0.35 * plan.effective_scale,
                Mat4::IDENTITY,
            )
        };
    Ok(BakedCharacterGhostMesh {
        positions: accum.positions,
        indices: accum.indices,
        bounds,
    })
}

/// Convenience one-shot bind-pose ghost baker that loads assembly tables + `human.cmp` on demand.
pub fn bake_character_ghost_mesh(
    assets: &mut GameAssets,
    appearance: &CharacterAppearanceSpec,
) -> Result<BakedCharacterGhostMesh> {
    let mut tables = CharaAssemblyTables::load(assets);
    let cmp = assets
        .try_read_bytes(HUMAN_CMP_PATH)
        .and_then(|b| HumanCmp::parse(&b).ok());
    bake_character_ghost_mesh_with_tables(assets, &mut tables, cmp.as_ref(), appearance)
}
