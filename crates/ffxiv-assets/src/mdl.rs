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
    pub bg_change_material_index: u8,
    pub bg_crest_change_material_index: u8,
    pub flags1: u8,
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

pub fn decode_vertex_position(vb: &[u8], voff: usize, vertex_type: u8) -> Option<[f32; 3]> {
    match vertex_type {
        14 => {
            // Half4
            let bytes = vb.get(voff..voff.checked_add(6)?)?;
            let x = f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            let y = f16::from_le_bytes([bytes[2], bytes[3]]).to_f32();
            let z = f16::from_le_bytes([bytes[4], bytes[5]]).to_f32();
            (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
        }
        2 | 3 => {
            // Single3 / Single4
            let bytes = vb.get(voff..voff.checked_add(12)?)?;
            let x = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let y = f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let z = f32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
            (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
        }
        _ => None,
    }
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
    let required_len = match pos_el.vertex_type {
        14 => Some(6usize),
        2 | 3 => Some(12usize),
        _ => None,
    };
    for vi in 0..usize::from(vertex_count) {
        let voff = base + vi * stride;
        let p = if let Some(arr) = decode_vertex_position(lod0_vb, voff, pos_el.vertex_type) {
            Vec3::from_array(arr)
        } else if required_len.is_some_and(|len| {
            voff.checked_add(len)
                .is_some_and(|end| end <= lod0_vb.len())
        }) {
            // In-bounds non-finite coordinate: skip bounds update (matches original `!p.is_finite()`).
            continue;
        } else {
            Vec3::ZERO
        };
        *bounds_min = bounds_min.min(p);
        *bounds_max = bounds_max.max(p);
    }
    Ok(())
}

struct ParsedModelHeader {
    mesh_count: usize,
    attribute_count: usize,
    submesh_count: usize,
    material_count: usize,
    bone_count: usize,
    bone_table_count: usize,
    terrain_shadow_mesh_count: usize,
    terrain_shadow_submesh_count: usize,
    flags1: u8,
    flags2: u8,
    model_clip_distance: f32,
    bg_change_material_index: u8,
    bg_crest_change_material_index: u8,
}

fn parse_string_table<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    // string_count (u16) + pad (u16) + string_size (u32) + strings[string_size]
    let string_size = read_u32(data, *pos + 4)? as usize;
    *pos += 8;
    let end = pos
        .checked_add(string_size)
        .context("MDL strings out of bounds")?;
    let strings = data.get(*pos..end).context("MDL strings out of bounds")?;
    *pos = end;
    Ok(strings)
}

fn parse_model_header(data: &[u8], pos: &mut usize) -> Result<ParsedModelHeader> {
    // ModelHeader (56 bytes) + ElementIds (32 bytes each)
    let hdr = *pos;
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
    *pos += 56 + element_id_count * 32;
    Ok(ParsedModelHeader {
        mesh_count,
        attribute_count,
        submesh_count,
        material_count,
        bone_count,
        bone_table_count,
        terrain_shadow_mesh_count,
        terrain_shadow_submesh_count,
        flags1,
        flags2,
        model_clip_distance,
        bg_change_material_index,
        bg_crest_change_material_index,
    })
}

struct Lod0Ranges {
    main: (usize, usize),
    water: (usize, usize),
    extra: Option<ExtraLodRanges>,
}

fn parse_lod0_ranges(data: &[u8], pos: &mut usize, flags2: u8) -> Result<Lod0Ranges> {
    // 3 Lods (60 bytes each)
    if *pos + 3 * 60 > data.len() {
        bail!("MDL MeshLod table out of bounds");
    }
    let main = (
        read_u16(data, *pos)? as usize,
        read_u16(data, *pos + 2)? as usize,
    );
    let water = (
        read_u16(data, *pos + 12)? as usize,
        read_u16(data, *pos + 14)? as usize,
    );
    *pos += 3 * 60;
    // Optional 3 ExtraLods (40 bytes each) when ExtraLodEnabled (0x10)
    let extra = read_extra_lods(data, pos, flags2)?;
    Ok(Lod0Ranges { main, water, extra })
}

fn finalize_bounds(
    bounds_min: Vec3,
    bounds_max: Vec3,
    shaft_min: Vec3,
    shaft_max: Vec3,
) -> (Vec3, Vec3) {
    if bounds_min.is_finite() {
        (bounds_min, bounds_max)
    } else if shaft_min.is_finite() && shaft_max.is_finite() {
        (shaft_min, shaft_max)
    } else {
        (Vec3::splat(-0.5), Vec3::splat(0.5))
    }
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

fn parse_full_vertex_decls(
    data: &[u8],
    pos: &mut usize,
    vertex_decl_count: usize,
) -> Result<Vec<Vec<RawVertexElement>>> {
    let mut decls = Vec::with_capacity(vertex_decl_count);
    for _ in 0..vertex_decl_count {
        let mut elements = Vec::new();
        for j in 0..17 {
            let eoff = *pos + j * 8;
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
        *pos += 17 * 8;
    }
    Ok(decls)
}

fn parse_string_list(
    data: &[u8],
    pos: &mut usize,
    strings: &[u8],
    count: usize,
) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = read_u32(data, *pos + i * 4)? as usize;
        out.push(read_cstr(strings, off).trim().to_string());
    }
    *pos += count * 4;
    Ok(out)
}

fn parse_submeshes(data: &[u8], pos: &mut usize, submesh_count: usize) -> Result<Vec<RawSubmesh>> {
    let mut submeshes = Vec::with_capacity(submesh_count);
    for s in 0..submesh_count {
        let soff = *pos + s * 16;
        submeshes.push(RawSubmesh {
            index_offset: read_u32(data, soff)?,
            index_count: read_u32(data, soff + 4)?,
            attribute_index_mask: read_u32(data, soff + 8)?,
            bone_start_index: read_u16(data, soff + 12)?,
            bone_count: read_u16(data, soff + 14)?,
        });
    }
    *pos += submesh_count * 16;
    Ok(submeshes)
}

fn parse_bone_tables(
    data: &[u8],
    pos: &mut usize,
    file_version: u32,
    bone_table_count: usize,
) -> Result<Vec<Vec<u16>>> {
    let mut bone_tables = Vec::with_capacity(bone_table_count);
    if bone_table_count == 0 {
        return Ok(bone_tables);
    }
    if file_version <= 0x0100_0005 {
        for _ in 0..bone_table_count {
            if *pos + 132 > data.len() {
                break;
            }
            let cnt = (read_u8(data, *pos + 128)? as usize).min(64);
            let mut table = Vec::with_capacity(cnt);
            for i in 0..cnt {
                table.push(read_u16(data, *pos + i * 2)?);
            }
            bone_tables.push(table);
            *pos += 132;
        }
    } else if *pos + bone_table_count * 4 <= data.len() {
        let mut counts = Vec::with_capacity(bone_table_count);
        for t in 0..bone_table_count {
            counts.push(read_u16(data, *pos + t * 4 + 2)? as usize);
        }
        *pos += bone_table_count * 4;
        for count in counts {
            if *pos + count * 2 > data.len() {
                break;
            }
            let mut table = Vec::with_capacity(count);
            for i in 0..count {
                table.push(read_u16(data, *pos + i * 2)?);
            }
            bone_tables.push(table);
            *pos += count * 2;
            *pos = (*pos + 3) & !3;
        }
    }
    Ok(bone_tables)
}

fn parse_lod0_meshes(
    data: &[u8],
    meshes_pos: usize,
    mesh_count: usize,
    lod_ranges: Lod0Ranges,
    decls: &[Vec<RawVertexElement>],
    lod0_vb: &[u8],
) -> Result<(Vec<RawMesh>, Vec3, Vec3)> {
    let Lod0Ranges {
        main: lod0_main,
        water: lod0_water,
        extra,
    } = lod_ranges;
    let mut bounds_min = Vec3::splat(f32::INFINITY);
    let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
    let mut shaft_bounds_min = Vec3::splat(f32::INFINITY);
    let mut shaft_bounds_max = Vec3::splat(f32::NEG_INFINITY);
    let mut meshes = Vec::new();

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
                lod0_vb,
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

    let (bounds_min, bounds_max) =
        finalize_bounds(bounds_min, bounds_max, shaft_bounds_min, shaft_bounds_max);
    Ok((meshes, bounds_min, bounds_max))
}

impl RawMdl {
    pub fn extract_mesh_triangles(&self, mesh: &RawMesh) -> Option<(Vec<[f32; 3]>, Vec<u16>)> {
        if mesh.vertex_count == 0 || mesh.index_count < 3 {
            return None;
        }
        let pos_el = *mesh.elements.iter().find(|e| e.vertex_usage == 0)?;
        let st = pos_el.stream as usize;
        if st >= 3 {
            return None;
        }
        let base = mesh.vertex_buffer_offsets[st] as usize + pos_el.offset as usize;
        let stride = mesh.vertex_buffer_strides[st] as usize;
        let count = usize::from(mesh.vertex_count);
        let mut positions = Vec::with_capacity(count);
        for vi in 0..count {
            let voff = base + vi * stride;
            let pos =
                decode_vertex_position(&self.lod0_vb, voff, pos_el.vertex_type).unwrap_or([0.0; 3]);
            positions.push(pos);
        }
        if positions.is_empty() {
            return None;
        }

        let start_byte = (mesh.start_index as usize).checked_mul(2)?;
        let byte_len = (mesh.index_count as usize).checked_mul(2)?;
        let end_byte = start_byte.checked_add(byte_len)?;
        let ib_slice = self.lod0_ib.get(start_byte..end_byte)?;
        let mut indices = Vec::with_capacity(mesh.index_count as usize);
        for pair in ib_slice.chunks_exact(2) {
            let idx = u16::from_le_bytes([pair[0], pair[1]]);
            if usize::from(idx) < positions.len() {
                indices.push(idx);
            } else {
                indices.push(0);
            }
        }
        if indices.len() < 3 {
            return None;
        }
        Some((positions, indices))
    }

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
        let strings = parse_string_table(data, &mut pos)?;
        let hdr = parse_model_header(data, &mut pos)?;
        let Lod0Ranges {
            main: lod0_main,
            water: lod0_water,
            extra,
        } = parse_lod0_ranges(data, &mut pos, hdr.flags2)?;

        let meshes_pos = pos;
        if meshes_pos + hdr.mesh_count * 36 > data.len() {
            bail!("MDL Meshes table out of bounds");
        }
        pos += hdr.mesh_count * 36
            + hdr.attribute_count * 4
            + hdr.terrain_shadow_mesh_count * 20
            + hdr.submesh_count * 16
            + hdr.terrain_shadow_submesh_count * 12;

        let material_names = parse_string_list(data, &mut pos, strings, hdr.material_count)?;

        let lod0_vb = data
            .get(lod0_vb_off..lod0_vb_off + lod0_vb_size)
            .context("MDL LOD0 VB out of bounds")?;

        let mut bounds_min = Vec3::splat(f32::INFINITY);
        let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut shaft_bounds_min = Vec3::splat(f32::INFINITY);
        let mut shaft_bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut mesh_material_indices = Vec::new();
        for mi in 0..hdr.mesh_count {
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
        let (bounds_min, bounds_max) =
            finalize_bounds(bounds_min, bounds_max, shaft_bounds_min, shaft_bounds_max);
        Ok(RawMdlMeta {
            bg_change_material_index: hdr.bg_change_material_index,
            flags1: hdr.flags1,
            model_clip_distance: hdr.model_clip_distance,
            material_names,
            mesh_material_indices,
            bounds_min,
            bounds_max,
        })
    }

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
        let decls = parse_full_vertex_decls(data, &mut pos, vertex_decl_count)?;
        let strings = parse_string_table(data, &mut pos)?;
        let hdr = parse_model_header(data, &mut pos)?;
        let lod_ranges = parse_lod0_ranges(data, &mut pos, hdr.flags2)?;

        let meshes_pos = pos;
        if meshes_pos + hdr.mesh_count * 36 > data.len() {
            bail!("MDL Meshes table out of bounds");
        }
        pos += hdr.mesh_count * 36;

        let attributes = parse_string_list(data, &mut pos, strings, hdr.attribute_count)?;
        pos += hdr.terrain_shadow_mesh_count * 20;
        let submeshes = parse_submeshes(data, &mut pos, hdr.submesh_count)?;
        pos += hdr.terrain_shadow_submesh_count * 12;

        let material_names = parse_string_list(data, &mut pos, strings, hdr.material_count)?;
        let bone_names = parse_string_list(data, &mut pos, strings, hdr.bone_count)?;
        let bone_tables = parse_bone_tables(data, &mut pos, file_version, hdr.bone_table_count)?;

        let lod0_vb = data
            .get(lod0_vb_off..lod0_vb_off + lod0_vb_size)
            .context("MDL LOD0 VB out of bounds")?
            .to_vec();
        let lod0_ib = data
            .get(lod0_ib_off..lod0_ib_off + lod0_ib_size)
            .context("MDL LOD0 IB out of bounds")?
            .to_vec();

        let (meshes, bounds_min, bounds_max) = parse_lod0_meshes(
            data,
            meshes_pos,
            hdr.mesh_count,
            lod_ranges,
            &decls,
            &lod0_vb,
        )?;

        Ok(Self {
            bg_change_material_index: hdr.bg_change_material_index,
            bg_crest_change_material_index: hdr.bg_crest_change_material_index,
            flags1: hdr.flags1,
            model_clip_distance: hdr.model_clip_distance,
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
