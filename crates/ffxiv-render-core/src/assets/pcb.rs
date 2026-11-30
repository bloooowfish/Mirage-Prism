use std::collections::HashSet;

use glam::Vec3;

/// Retail 7.58 BGCollision material bit: obstacle / blocking geometry.
#[cfg(any(test, feature = "test-hooks"))]
pub const PCB_MAT_OBSTACLE: u64 = 0x2000;
/// Retail 7.58 BGCollision material bit: placeable floor surface.
pub const PCB_MAT_FLOOR: u64 = 0x1_0000;
/// Retail 7.58 BGCollision material bit: placeable tabletop surface.
pub const PCB_MAT_TABLETOP: u64 = 0x8_0000;
/// Retail 7.58 BGCollision material bit: placeable wall surface.
pub const PCB_MAT_WALL: u64 = 0x10_0000;

const PCB_FILE_HEADER_SIZE: usize = 16;
const PCB_NODE_HEADER_SIZE: usize = 48;
const PCB_RAW_VERT_STRIDE: usize = 12;
const PCB_COMP_VERT_STRIDE: usize = 6;
const PCB_PRIM_STRIDE: usize = 12;

/// Decoded triangle from an FFXIV `Common::Component::BGCollision::MeshPCB` asset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PcbTriangle {
    pub v0: Vec3,
    pub v1: Vec3,
    pub v2: Vec3,
    pub normal: Vec3,
    pub material: u64,
}

/// Parsed collision mesh extracted from a `.pcb` file in local space.
#[derive(Clone, Debug, Default)]
pub struct PcbMesh {
    pub triangles: Vec<PcbTriangle>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

/// Closest hit returned by CPU ray-triangle intersection against PCB geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PcbHit {
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub material: u64,
}

struct NodeVertexLayout {
    raw_start: usize,
    num_verts_raw: usize,
    comp_start: usize,
    num_verts_compressed: usize,
    local_min: Vec3,
    local_max: Vec3,
}

impl PcbMesh {
    /// Parses a binary FFXIV `.pcb` (`MeshPCB`) buffer.
    /// Returns `None` if the header is truncated or uses an unsupported version (only `0`, `1`, `4`).
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < PCB_FILE_HEADER_SIZE {
            return None;
        }
        let version = read_i32_le(data, 4)?;
        if !matches!(version, 0 | 1 | 4) {
            return None;
        }
        let total_prims = read_i32_le(data, 12)?.max(0) as usize;
        let max_possible_prims = data.len() / PCB_PRIM_STRIDE;
        let mut triangles = Vec::with_capacity(total_prims.min(max_possible_prims));
        if data.len() < PCB_FILE_HEADER_SIZE + PCB_NODE_HEADER_SIZE {
            return Some(Self::default());
        }

        let mut bounds_min = Vec3::splat(f32::INFINITY);
        let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut verts_scratch = Vec::with_capacity(256);
        let mut visited = HashSet::new();
        let mut stack = vec![PCB_FILE_HEADER_SIZE];
        visited.insert(PCB_FILE_HEADER_SIZE);

        while let Some(node_off) = stack.pop() {
            let Some(children) = parse_pcb_node(
                data,
                node_off,
                &mut verts_scratch,
                &mut triangles,
                &mut bounds_min,
                &mut bounds_max,
            ) else {
                continue;
            };
            for child_rel in [children.1, children.0] {
                if child_rel <= 0 {
                    continue;
                }
                let Some(next_off) = node_off.checked_add(child_rel as usize) else {
                    continue;
                };
                if next_off
                    .checked_add(PCB_NODE_HEADER_SIZE)
                    .is_some_and(|end| end <= data.len())
                    && visited.insert(next_off)
                {
                    stack.push(next_off);
                }
            }
        }

        if !bounds_min.is_finite() || !bounds_max.is_finite() {
            bounds_min = Vec3::ZERO;
            bounds_max = Vec3::ZERO;
        }

        Some(Self {
            triangles,
            bounds_min,
            bounds_max,
        })
    }
}

fn parse_pcb_node(
    data: &[u8],
    node_off: usize,
    verts: &mut Vec<Vec3>,
    triangles: &mut Vec<PcbTriangle>,
    bounds_min: &mut Vec3,
    bounds_max: &mut Vec3,
) -> Option<(i32, i32)> {
    if node_off.checked_add(PCB_NODE_HEADER_SIZE)? > data.len() {
        return None;
    }
    let child1_off = read_i32_le(data, node_off + 8)?;
    let child2_off = read_i32_le(data, node_off + 12)?;
    let local_min = read_vec3_le(data, node_off + 16)?;
    let local_max = read_vec3_le(data, node_off + 28)?;
    let num_verts_compressed = usize::from(read_u16_le(data, node_off + 40)?);
    let num_prims = usize::from(read_u16_le(data, node_off + 42)?);
    let num_verts_raw = usize::from(read_u16_le(data, node_off + 44)?);

    let raw_start = node_off + PCB_NODE_HEADER_SIZE;
    let comp_start = raw_start.checked_add(num_verts_raw.checked_mul(PCB_RAW_VERT_STRIDE)?)?;
    let prim_start =
        comp_start.checked_add(num_verts_compressed.checked_mul(PCB_COMP_VERT_STRIDE)?)?;
    let prim_end = prim_start.checked_add(num_prims.checked_mul(PCB_PRIM_STRIDE)?)?;
    if prim_end > data.len() {
        return Some((child1_off, child2_off));
    }

    if num_prims > 0 {
        let layout = NodeVertexLayout {
            raw_start,
            num_verts_raw,
            comp_start,
            num_verts_compressed,
            local_min,
            local_max,
        };
        decode_node_vertices(data, &layout, verts);
        for i in 0..num_prims {
            let p_off = prim_start + i * PCB_PRIM_STRIDE;
            let i0 = usize::from(data[p_off]);
            let i1 = usize::from(data[p_off + 1]);
            let i2 = usize::from(data[p_off + 2]);
            let Some(&v0) = verts.get(i0) else { continue };
            let Some(&v1) = verts.get(i1) else { continue };
            let Some(&v2) = verts.get(i2) else { continue };
            if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
                continue;
            }
            let Some(material) = read_u64_le(data, p_off + 4) else {
                continue;
            };
            let normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
            *bounds_min = bounds_min.min(v0).min(v1).min(v2);
            *bounds_max = bounds_max.max(v0).max(v1).max(v2);
            triangles.push(PcbTriangle {
                v0,
                v1,
                v2,
                normal,
                material,
            });
        }
    }

    Some((child1_off, child2_off))
}

fn decode_node_vertices(data: &[u8], layout: &NodeVertexLayout, verts: &mut Vec<Vec3>) {
    verts.clear();
    verts.reserve(layout.num_verts_raw + layout.num_verts_compressed);
    for i in 0..layout.num_verts_raw {
        let off = layout.raw_start + i * PCB_RAW_VERT_STRIDE;
        if let Some(v) = read_vec3_le(data, off) {
            verts.push(v);
        }
    }
    let scale = (layout.local_max - layout.local_min) / 65535.0;
    for i in 0..layout.num_verts_compressed {
        let off = layout.comp_start + i * PCB_COMP_VERT_STRIDE;
        if let (Some(cx), Some(cy), Some(cz)) = (
            read_u16_le(data, off),
            read_u16_le(data, off + 2),
            read_u16_le(data, off + 4),
        ) {
            let v =
                layout.local_min + scale * Vec3::new(f32::from(cx), f32::from(cy), f32::from(cz));
            verts.push(v);
        }
    }
}

/// Pure-CPU Möller–Trumbore ray-triangle intersection across `triangles`.
/// If `mat_mask != 0`, only triangles where `(tri.material & mat_mask) != 0` are tested.
pub fn raycast_triangles(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    mat_mask: u64,
    triangles: &[PcbTriangle],
) -> Option<PcbHit> {
    raycast_triangles_impl(origin, dir, max_dist, mat_mask, triangles, false)
}

/// Raycasts `triangles` considering only front-facing surfaces (`tri.normal.dot(dir) < 0.0`).
pub fn raycast_triangles_front_face(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    mat_mask: u64,
    triangles: &[PcbTriangle],
) -> Option<PcbHit> {
    raycast_triangles_impl(origin, dir, max_dist, mat_mask, triangles, true)
}

fn raycast_triangles_impl(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    mat_mask: u64,
    triangles: &[PcbTriangle],
    front_face_only: bool,
) -> Option<PcbHit> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let dir_len_sq = dir.length_squared();
    if dir_len_sq < 1e-12 {
        return None;
    }
    let ray_dir = dir / dir_len_sq.sqrt();
    let mut best_t = max_dist;
    let mut best: Option<PcbHit> = None;

    for tri in triangles {
        if mat_mask != 0 && (tri.material & mat_mask) == 0 {
            continue;
        }
        if front_face_only && tri.normal.dot(ray_dir) >= 0.0 {
            continue;
        }
        let edge1 = tri.v1 - tri.v0;
        let edge2 = tri.v2 - tri.v0;
        let h = ray_dir.cross(edge2);
        let det = edge1.dot(h);
        if det.abs() < 1e-7 {
            continue;
        }
        let inv_det = 1.0 / det;
        let s = origin - tri.v0;
        let u = inv_det * s.dot(h);
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(edge1);
        let v = inv_det * ray_dir.dot(q);
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = inv_det * edge2.dot(q);
        if t >= 0.0 && t <= best_t {
            best_t = t;
            let normal = if !front_face_only && tri.normal.dot(ray_dir) > 0.0 {
                -tri.normal
            } else {
                tri.normal
            };
            best = Some(PcbHit {
                distance: t,
                point: origin + ray_dir * t,
                normal,
                material: tri.material,
            });
        }
    }

    best
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_i32_le(data: &[u8], off: usize) -> Option<i32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

fn read_u64_le(data: &[u8], off: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_f32_le(data: &[u8], off: usize) -> Option<f32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(bytes))
}

fn read_vec3_le(data: &[u8], off: usize) -> Option<Vec3> {
    Some(Vec3::new(
        read_f32_le(data, off)?,
        read_f32_le(data, off + 4)?,
        read_f32_le(data, off + 8)?,
    ))
}
