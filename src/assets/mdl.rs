use anyhow::{Context, Result, bail};
use glam::Vec3;
use half::f16;

use super::{read_cstr, read_f32, read_u8, read_u16, read_u32};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RawVertexElement {
    pub stream: u8,
    pub offset: u8,
    pub vertex_type: u8,
    pub vertex_usage: u8,
    pub usage_index: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshCategory {
    Main,
    Water,
    LightShaft,
    Glass,
    MaterialChange,
    CrestChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawSubmesh {
    pub index_offset: u32,
    pub index_count: u32,
    pub attribute_index_mask: u32,
    pub bone_start_index: u16,
    pub bone_count: u16,
}

#[derive(Clone, Debug)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Keep the complete LOD0 mesh record for asset inspection and GPU layout checks."
    )
)]
pub struct RawMesh {
    pub mesh_index: usize,
    pub category: MeshCategory,
    pub vertex_count: u16,
    pub index_count: u32,
    pub material_index: u16,
    pub submesh_index: u16,
    pub submesh_count: u16,
    pub bone_table_index: u16,
    pub start_index: u32,
    pub vertex_buffer_offsets: [u32; 3],
    pub vertex_buffer_strides: [u8; 3],
    pub vertex_stream_count: u8,
    pub elements: Vec<RawVertexElement>,
}

#[derive(Clone, Debug)]
pub struct RawMdl {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Scene metadata uses RawMdl::parse_meta_only; tests inspect full RawMdl metadata."
        )
    )]
    pub bg_change_material_index: u8,
    #[expect(
        dead_code,
        reason = "Preserve the MDL crest material slot alongside the BG material slot."
    )]
    pub bg_crest_change_material_index: u8,
    #[expect(
        dead_code,
        reason = "Scene metadata uses RawMdl::parse_meta_only while RawMdl retains full header fields."
    )]
    pub flags1: u8,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Scene metadata uses RawMdl::parse_meta_only; tests inspect full RawMdl clip distance."
        )
    )]
    pub model_clip_distance: f32,
    pub material_names: Vec<String>,
    pub bone_names: Vec<String>,
    pub bone_tables: Vec<Vec<u16>>,
    pub attributes: Vec<String>,
    pub submeshes: Vec<RawSubmesh>,
    pub meshes: Vec<RawMesh>,
    pub lod0_vb: Vec<u8>,
    pub lod0_ib: Vec<u8>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

pub struct RawMdlMeta {
    pub bg_change_material_index: u8,
    pub flags1: u8,
    pub model_clip_distance: f32,
    pub material_names: Vec<String>,
    pub mesh_material_indices: Vec<u16>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

type ExtraLodRanges = (usize, usize, usize, usize, usize, usize, usize, usize);

fn classify_lod0_mesh(
    mi: usize,
    lod0_main: (usize, usize),
    lod0_water: (usize, usize),
    extra: Option<ExtraLodRanges>,
) -> Option<MeshCategory> {
    if (lod0_main.0..lod0_main.0 + lod0_main.1).contains(&mi) {
        return Some(MeshCategory::Main);
    }
    if (lod0_water.0..lod0_water.0 + lod0_water.1).contains(&mi) {
        return Some(MeshCategory::Water);
    }
    if let Some((lsi, lsc, gi, gc, mci, mcc, cci, ccc)) = extra {
        if (lsi..lsi + lsc).contains(&mi) {
            return Some(MeshCategory::LightShaft);
        }
        if (gi..gi + gc).contains(&mi) {
            return Some(MeshCategory::Glass);
        }
        if (mci..mci + mcc).contains(&mi) {
            return Some(MeshCategory::MaterialChange);
        }
        if (cci..cci + ccc).contains(&mi) {
            return Some(MeshCategory::CrestChange);
        }
    }
    None
}

fn accumulate_mesh_bounds(
    lod0_vb: &[u8],
    pos_el: RawVertexElement,
    vertex_count: u16,
    vb_offsets: [u32; 3],
    vb_strides: [u8; 3],
    bounds_min: &mut Vec3,
    bounds_max: &mut Vec3,
) -> Result<()> {
    let st = pos_el.stream as usize;
    let base = vb_offsets[st] as usize + pos_el.offset as usize;
    let stride = vb_strides[st] as usize;
    for vi in 0..usize::from(vertex_count) {
        let voff = base + vi * stride;
        let p = match pos_el.vertex_type {
            14 => {
                // Half4
                if let Some(bytes) = lod0_vb.get(voff..voff + 6) {
                    let x = f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
                    let y = f16::from_le_bytes([bytes[2], bytes[3]]).to_f32();
                    let z = f16::from_le_bytes([bytes[4], bytes[5]]).to_f32();
                    Vec3::new(x, y, z)
                } else {
                    Vec3::ZERO
                }
            }
            2 | 3 => {
                // Single3 / Single4
                if let Some(bytes) = lod0_vb.get(voff..voff + 12) {
                    let x = f32::from_le_bytes(bytes[0..4].try_into()?);
                    let y = f32::from_le_bytes(bytes[4..8].try_into()?);
                    let z = f32::from_le_bytes(bytes[8..12].try_into()?);
                    Vec3::new(x, y, z)
                } else {
                    Vec3::ZERO
                }
            }
            _ => Vec3::ZERO,
        };
        if p.is_finite() {
            *bounds_min = bounds_min.min(p);
            *bounds_max = bounds_max.max(p);
        }
    }
    Ok(())
}

fn read_extra_lods(data: &[u8], pos: &mut usize, flags2: u8) -> Result<Option<ExtraLodRanges>> {
    if (flags2 & 0x10) == 0 {
        return Ok(None);
    }
    let ex_pos = *pos;
    *pos += 3 * 40;
    Ok(Some((
        read_u16(data, ex_pos)? as usize,
        read_u16(data, ex_pos + 2)? as usize,
        read_u16(data, ex_pos + 4)? as usize,
        read_u16(data, ex_pos + 6)? as usize,
        read_u16(data, ex_pos + 8)? as usize,
        read_u16(data, ex_pos + 10)? as usize,
        read_u16(data, ex_pos + 12)? as usize,
        read_u16(data, ex_pos + 14)? as usize,
    )))
}

fn parse_pos_decls(
    data: &[u8],
    pos: &mut usize,
    vertex_decl_count: usize,
) -> Result<Vec<Option<RawVertexElement>>> {
    let mut pos_decls = Vec::with_capacity(vertex_decl_count);
    for _ in 0..vertex_decl_count {
        let mut found = None;
        for j in 0..17 {
            let eoff = *pos + j * 8;
            let stream = read_u8(data, eoff)?;
            if stream == 0xFF {
                break;
            }
            if found.is_none() && read_u8(data, eoff + 3)? == 0 {
                found = Some(RawVertexElement {
                    stream,
                    offset: read_u8(data, eoff + 1)?,
                    vertex_type: read_u8(data, eoff + 2)?,
                    vertex_usage: 0,
                    usage_index: read_u8(data, eoff + 4)?,
                });
            }
        }
        pos_decls.push(found);
        *pos += 17 * 8;
    }
    Ok(pos_decls)
}

impl RawMdl {
    /// Lightweight zero-copy metadata + bounds parse for scene construction (avoids copying
    /// LOD0 VB/IB buffers and skips bone/submesh/full-vertex-decl allocations).
    pub fn parse_meta_only(data: &[u8]) -> Result<RawMdlMeta> {
        if data.len() < 0x44 {
            bail!("MDL file too small");
        }
        let vertex_decl_count = read_u16(data, 0x0C)? as usize;
        let lod0_vb_off = read_u32(data, 0x10)? as usize;
        let lod0_vb_size = read_u32(data, 0x28)? as usize;

        let mut pos = 0x44usize;
        let pos_decls = parse_pos_decls(data, &mut pos, vertex_decl_count)?;

        let string_size = read_u32(data, pos + 4)? as usize;
        pos += 8;
        let strings = data
            .get(pos..pos + string_size)
            .context("MDL strings out of bounds")?;
        pos += string_size;

        let hdr = pos;
        if hdr + 56 > data.len() {
            bail!("MDL ModelHeader out of bounds");
        }
        let mesh_count = read_u16(data, hdr + 4)? as usize;
        let attribute_count = read_u16(data, hdr + 6)? as usize;
        let submesh_count = read_u16(data, hdr + 8)? as usize;
        let material_count = read_u16(data, hdr + 10)? as usize;
        let element_id_count = read_u16(data, hdr + 24)? as usize;
        let terrain_shadow_mesh_count = read_u8(data, hdr + 26)? as usize;
        let flags1 = read_u8(data, hdr + 23)?;
        let flags2 = read_u8(data, hdr + 27)?;
        let raw_clip_dist_sq = read_f32(data, hdr + 28)?;
        let model_clip_distance = if raw_clip_dist_sq.is_finite() && raw_clip_dist_sq > 0.0 {
            raw_clip_dist_sq.sqrt()
        } else {
            0.0
        };
        let terrain_shadow_submesh_count = read_u16(data, hdr + 38)? as usize;
        let bg_change_material_index = read_u8(data, hdr + 41)?;
        pos += 56 + element_id_count * 32;

        if pos + 3 * 60 > data.len() {
            bail!("MDL MeshLod table out of bounds");
        }
        let lod0_main = (
            read_u16(data, pos)? as usize,
            read_u16(data, pos + 2)? as usize,
        );
        let lod0_water = (
            read_u16(data, pos + 12)? as usize,
            read_u16(data, pos + 14)? as usize,
        );
        pos += 3 * 60;
        let extra = read_extra_lods(data, &mut pos, flags2)?;

        let meshes_pos = pos;
        if meshes_pos + mesh_count * 36 > data.len() {
            bail!("MDL Meshes table out of bounds");
        }
        pos += mesh_count * 36
            + attribute_count * 4
            + terrain_shadow_mesh_count * 20
            + submesh_count * 16
            + terrain_shadow_submesh_count * 12;

        let mut material_names = Vec::with_capacity(material_count);
        for m in 0..material_count {
            let off = read_u32(data, pos + m * 4)? as usize;
            material_names.push(read_cstr(strings, off).trim().to_string());
        }

        let lod0_vb = data
            .get(lod0_vb_off..lod0_vb_off + lod0_vb_size)
            .context("MDL LOD0 VB out of bounds")?;

        let mut bounds_min = Vec3::splat(f32::INFINITY);
        let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut shaft_bounds_min = Vec3::splat(f32::INFINITY);
        let mut shaft_bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut mesh_material_indices = Vec::new();
        for mi in 0..mesh_count {
            let Some(category) = classify_lod0_mesh(mi, lod0_main, lod0_water, extra) else {
                continue;
            };
            let mpos = meshes_pos + mi * 36;
            let vertex_count = read_u16(data, mpos)?;
            let index_count = read_u32(data, mpos + 4)?;
            if index_count == 0 || vertex_count == 0 {
                continue;
            }
            mesh_material_indices.push(read_u16(data, mpos + 8)?);
            let vb_offsets = [
                read_u32(data, mpos + 20)?,
                read_u32(data, mpos + 24)?,
                read_u32(data, mpos + 28)?,
            ];
            let vb_strides = [
                read_u8(data, mpos + 32)?,
                read_u8(data, mpos + 33)?,
                read_u8(data, mpos + 34)?,
            ];
            let pos_el = *pos_decls
                .get(mi)
                .context("Missing vertex declaration for mesh")?;
            if let Some(el) = pos_el {
                let (dst_min, dst_max) = if category == MeshCategory::LightShaft {
                    (&mut shaft_bounds_min, &mut shaft_bounds_max)
                } else {
                    (&mut bounds_min, &mut bounds_max)
                };
                accumulate_mesh_bounds(
                    lod0_vb,
                    el,
                    vertex_count,
                    vb_offsets,
                    vb_strides,
                    dst_min,
                    dst_max,
                )?;
            }
        }
        if !bounds_min.is_finite() {
            if shaft_bounds_min.is_finite() && shaft_bounds_max.is_finite() {
                bounds_min = shaft_bounds_min;
                bounds_max = shaft_bounds_max;
            } else {
                bounds_min = Vec3::splat(-0.5);
                bounds_max = Vec3::splat(0.5);
            }
        }
        Ok(RawMdlMeta {
            bg_change_material_index,
            flags1,
            model_clip_distance,
            material_names,
            mesh_material_indices,
            bounds_min,
            bounds_max,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "remediation: the MDL decoder walks dependent sections in binary order"
    )]
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 0x44 {
            bail!("MDL file too small");
        }
        let file_version = read_u32(data, 0)?;
        let vertex_decl_count = read_u16(data, 0x0C)? as usize;
        let lod0_vb_off = read_u32(data, 0x10)? as usize;
        let lod0_ib_off = read_u32(data, 0x1C)? as usize;
        let lod0_vb_size = read_u32(data, 0x28)? as usize;
        let lod0_ib_size = read_u32(data, 0x34)? as usize;

        let mut pos = 0x44usize;
        let mut decls = Vec::with_capacity(vertex_decl_count);
        for _ in 0..vertex_decl_count {
            let mut elements = Vec::new();
            for j in 0..17 {
                let eoff = pos + j * 8;
                let stream = read_u8(data, eoff)?;
                if stream == 0xFF {
                    break;
                }
                elements.push(RawVertexElement {
                    stream,
                    offset: read_u8(data, eoff + 1)?,
                    vertex_type: read_u8(data, eoff + 2)?,
                    vertex_usage: read_u8(data, eoff + 3)?,
                    usage_index: read_u8(data, eoff + 4)?,
                });
            }
            decls.push(elements);
            pos += 17 * 8;
        }

        // string_count (u16) + pad (u16) + string_size (u32) + strings[string_size]
        let string_size = read_u32(data, pos + 4)? as usize;
        pos += 8;
        let strings = data
            .get(pos..pos + string_size)
            .context("MDL strings out of bounds")?;
        pos += string_size;

        // ModelHeader (56 bytes)
        let hdr = pos;
        if hdr + 56 > data.len() {
            bail!("MDL ModelHeader out of bounds");
        }
        let mesh_count = read_u16(data, hdr + 4)? as usize;
        let attribute_count = read_u16(data, hdr + 6)? as usize;
        let submesh_count = read_u16(data, hdr + 8)? as usize;
        let material_count = read_u16(data, hdr + 10)? as usize;
        let bone_count = read_u16(data, hdr + 12)? as usize;
        let bone_table_count = read_u16(data, hdr + 14)? as usize;
        let element_id_count = read_u16(data, hdr + 24)? as usize;
        let terrain_shadow_mesh_count = read_u8(data, hdr + 26)? as usize;
        let flags1 = read_u8(data, hdr + 23)?;
        let flags2 = read_u8(data, hdr + 27)?;
        let raw_clip_dist_sq = read_f32(data, hdr + 28)?;
        let model_clip_distance = if raw_clip_dist_sq.is_finite() && raw_clip_dist_sq > 0.0 {
            raw_clip_dist_sq.sqrt()
        } else {
            0.0
        };
        let terrain_shadow_submesh_count = read_u16(data, hdr + 38)? as usize;
        let bg_change_material_index = read_u8(data, hdr + 41)?;
        let bg_crest_change_material_index = read_u8(data, hdr + 42)?;
        pos += 56;

        // ElementIds (32 bytes each)
        pos += element_id_count * 32;

        // 3 Lods (60 bytes each)
        if pos + 3 * 60 > data.len() {
            bail!("MDL MeshLod table out of bounds");
        }
        let lod0_mesh_idx = read_u16(data, pos)? as usize;
        let lod0_mesh_cnt = read_u16(data, pos + 2)? as usize;
        let lod0_water_idx = read_u16(data, pos + 12)? as usize;
        let lod0_water_cnt = read_u16(data, pos + 14)? as usize;
        pos += 3 * 60;

        // Optional 3 ExtraLods (40 bytes each) when ExtraLodEnabled (0x10)
        let extra = if (flags2 & 0x10) != 0 {
            let ex_pos = pos;
            pos += 3 * 40;
            Some((
                read_u16(data, ex_pos)? as usize,      // light_shaft_mesh_index
                read_u16(data, ex_pos + 2)? as usize,  // light_shaft_mesh_count
                read_u16(data, ex_pos + 4)? as usize,  // glass_mesh_index
                read_u16(data, ex_pos + 6)? as usize,  // glass_mesh_count
                read_u16(data, ex_pos + 8)? as usize,  // material_change_mesh_index
                read_u16(data, ex_pos + 10)? as usize, // material_change_mesh_count
                read_u16(data, ex_pos + 12)? as usize, // crest_change_mesh_index
                read_u16(data, ex_pos + 14)? as usize, // crest_change_mesh_count
            ))
        } else {
            None
        };

        let meshes_pos = pos;
        if meshes_pos + mesh_count * 36 > data.len() {
            bail!("MDL Meshes table out of bounds");
        }
        pos += mesh_count * 36;

        let mut attributes = Vec::with_capacity(attribute_count);
        for a in 0..attribute_count {
            let off = read_u32(data, pos + a * 4)? as usize;
            attributes.push(read_cstr(strings, off).trim().to_string());
        }
        pos += attribute_count * 4;
        pos += terrain_shadow_mesh_count * 20;
        let mut submeshes = Vec::with_capacity(submesh_count);
        for s in 0..submesh_count {
            let soff = pos + s * 16;
            submeshes.push(RawSubmesh {
                index_offset: read_u32(data, soff)?,
                index_count: read_u32(data, soff + 4)?,
                attribute_index_mask: read_u32(data, soff + 8)?,
                bone_start_index: read_u16(data, soff + 12)?,
                bone_count: read_u16(data, soff + 14)?,
            });
        }
        pos += submesh_count * 16;
        pos += terrain_shadow_submesh_count * 12;

        let mut material_names = Vec::with_capacity(material_count);
        for m in 0..material_count {
            let off = read_u32(data, pos + m * 4)? as usize;
            material_names.push(read_cstr(strings, off).trim().to_string());
        }
        pos += material_count * 4;

        let mut bone_names = Vec::with_capacity(bone_count);
        for b in 0..bone_count {
            let off = read_u32(data, pos + b * 4)? as usize;
            bone_names.push(read_cstr(strings, off).trim().to_string());
        }
        pos += bone_count * 4;

        let mut bone_tables = Vec::with_capacity(bone_table_count);
        if bone_table_count > 0 {
            if file_version <= 0x0100_0005 {
                for _ in 0..bone_table_count {
                    if pos + 132 > data.len() {
                        break;
                    }
                    let cnt = (read_u8(data, pos + 128)? as usize).min(64);
                    let mut table = Vec::with_capacity(cnt);
                    for i in 0..cnt {
                        table.push(read_u16(data, pos + i * 2)?);
                    }
                    bone_tables.push(table);
                    pos += 132;
                }
            } else if pos + bone_table_count * 4 <= data.len() {
                let mut counts = Vec::with_capacity(bone_table_count);
                for t in 0..bone_table_count {
                    let count = read_u16(data, pos + t * 4 + 2)? as usize;
                    counts.push(count);
                }
                pos += bone_table_count * 4;
                for count in counts {
                    if pos + count * 2 > data.len() {
                        break;
                    }
                    let mut table = Vec::with_capacity(count);
                    for i in 0..count {
                        table.push(read_u16(data, pos + i * 2)?);
                    }
                    bone_tables.push(table);
                    pos += count * 2;
                    pos = (pos + 3) & !3;
                }
            }
        }

        let lod0_vb = data
            .get(lod0_vb_off..lod0_vb_off + lod0_vb_size)
            .context("MDL LOD0 VB out of bounds")?
            .to_vec();
        let lod0_ib = data
            .get(lod0_ib_off..lod0_ib_off + lod0_ib_size)
            .context("MDL LOD0 IB out of bounds")?
            .to_vec();

        let classify_mesh = |mi: usize| -> Option<MeshCategory> {
            if (lod0_mesh_idx..lod0_mesh_idx + lod0_mesh_cnt).contains(&mi) {
                return Some(MeshCategory::Main);
            }
            if (lod0_water_idx..lod0_water_idx + lod0_water_cnt).contains(&mi) {
                return Some(MeshCategory::Water);
            }
            if let Some((lsi, lsc, gi, gc, mci, mcc, cci, ccc)) = extra {
                if (lsi..lsi + lsc).contains(&mi) {
                    return Some(MeshCategory::LightShaft);
                }
                if (gi..gi + gc).contains(&mi) {
                    return Some(MeshCategory::Glass);
                }
                if (mci..mci + mcc).contains(&mi) {
                    return Some(MeshCategory::MaterialChange);
                }
                if (cci..cci + ccc).contains(&mi) {
                    return Some(MeshCategory::CrestChange);
                }
            }
            None
        };

        let mut bounds_min = Vec3::splat(f32::INFINITY);
        let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut shaft_bounds_min = Vec3::splat(f32::INFINITY);
        let mut shaft_bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut meshes = Vec::new();

        for mi in 0..mesh_count {
            let Some(category) = classify_mesh(mi) else {
                continue;
            };
            let mpos = meshes_pos + mi * 36;
            let vertex_count = read_u16(data, mpos)?;
            let index_count = read_u32(data, mpos + 4)?;
            if index_count == 0 || vertex_count == 0 {
                continue;
            }
            let material_index = read_u16(data, mpos + 8)?;
            let submesh_index = read_u16(data, mpos + 10)?;
            let submesh_count = read_u16(data, mpos + 12)?;
            let bone_table_index = read_u16(data, mpos + 14)?;
            let start_index = read_u32(data, mpos + 16)?;
            let vertex_buffer_offsets = [
                read_u32(data, mpos + 20)?,
                read_u32(data, mpos + 24)?,
                read_u32(data, mpos + 28)?,
            ];
            let vertex_buffer_strides = [
                read_u8(data, mpos + 32)?,
                read_u8(data, mpos + 33)?,
                read_u8(data, mpos + 34)?,
            ];
            let vertex_stream_count = read_u8(data, mpos + 35)?;
            let elements = decls
                .get(mi)
                .cloned()
                .context("Missing vertex declaration for mesh")?;

            // Accumulate local bounds from Position element (keeping LightShaft geometry separate
            // so imitation-window light rays do not inflate object selection bounds).
            if let Some(&pos_el) = elements.iter().find(|e| e.vertex_usage == 0) {
                let (dst_min, dst_max) = if category == MeshCategory::LightShaft {
                    (&mut shaft_bounds_min, &mut shaft_bounds_max)
                } else {
                    (&mut bounds_min, &mut bounds_max)
                };
                accumulate_mesh_bounds(
                    &lod0_vb,
                    pos_el,
                    vertex_count,
                    vertex_buffer_offsets,
                    vertex_buffer_strides,
                    dst_min,
                    dst_max,
                )?;
            }

            meshes.push(RawMesh {
                mesh_index: mi,
                category,
                vertex_count,
                index_count,
                material_index,
                submesh_index,
                submesh_count,
                bone_table_index,
                start_index,
                vertex_buffer_offsets,
                vertex_buffer_strides,
                vertex_stream_count,
                elements,
            });
        }

        if !bounds_min.is_finite() {
            if shaft_bounds_min.is_finite() && shaft_bounds_max.is_finite() {
                bounds_min = shaft_bounds_min;
                bounds_max = shaft_bounds_max;
            } else {
                bounds_min = Vec3::splat(-0.5);
                bounds_max = Vec3::splat(0.5);
            }
        }

        Ok(Self {
            bg_change_material_index,
            bg_crest_change_material_index,
            flags1,
            model_clip_distance,
            material_names,
            bone_names,
            bone_tables,
            attributes,
            submeshes,
            meshes,
            lod0_vb,
            lod0_ib,
            bounds_min,
            bounds_max,
        })
    }
}
