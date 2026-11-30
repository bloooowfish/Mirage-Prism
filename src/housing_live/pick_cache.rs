use std::collections::HashMap;

use half::f16;

use crate::assets::GameAssets;
use crate::assets::mdl::{MeshCategory, RawMdl, RawMesh, RawVertexElement};
use crate::editor::picking::PickMesh;

/// Maximum resident CPU memory budget for lazily decoded triangle picking meshes (16 MiB).
pub(crate) const PICK_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Lazily extracts compact triangle `PickMesh`es from `RawMdl` bytes on first AABB hit,
/// bounded by an LRU byte cap.
pub(crate) struct PickMeshCache {
    meshes: HashMap<u32, PickMesh>,
    mdl_to_mesh_ids: HashMap<String, Vec<Option<u32>>>,
    mdl_meta: HashMap<String, (usize, u64)>,
    placeholder_box_mesh_id: Option<u32>,
    total_bytes: usize,
    next_mesh_id: u32,
    use_gen: u64,
}

impl PickMeshCache {
    pub(crate) fn new() -> Self {
        Self {
            meshes: HashMap::new(),
            mdl_to_mesh_ids: HashMap::new(),
            mdl_meta: HashMap::new(),
            placeholder_box_mesh_id: None,
            total_bytes: 0,
            next_mesh_id: 1,
            use_gen: 0,
        }
    }

    /// Returns the resident `PickMesh` ID for the wireframe box used by missing-item placeholders.
    pub(crate) fn get_or_create_placeholder_box_mesh_id(&mut self) -> u32 {
        if let Some(id) = self.placeholder_box_mesh_id {
            return id;
        }
        let bmin = crate::housing_scene::PLACEHOLDER_LOCAL_MIN;
        let bmax = crate::housing_scene::PLACEHOLDER_LOCAL_MAX;
        let positions = vec![
            [bmin.x, bmin.y, bmin.z],
            [bmin.x, bmin.y, bmax.z],
            [bmin.x, bmax.y, bmin.z],
            [bmin.x, bmax.y, bmax.z],
            [bmax.x, bmin.y, bmin.z],
            [bmax.x, bmin.y, bmax.z],
            [bmax.x, bmax.y, bmin.z],
            [bmax.x, bmax.y, bmax.z],
        ];
        let indices: Vec<u16> = vec![
            0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5, 0, 2, 3, 0, 3,
            1, 4, 5, 7, 4, 7, 6,
        ];
        let id = self.next_mesh_id;
        self.next_mesh_id = self.next_mesh_id.wrapping_add(1).max(1);
        self.meshes.insert(id, PickMesh::new(positions, indices));
        self.placeholder_box_mesh_id = Some(id);
        id
    }

    pub(crate) fn meshes(&self) -> &HashMap<u32, PickMesh> {
        &self.meshes
    }

    #[cfg(test)]
    pub(crate) fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    fn bump_gen(&mut self) -> u64 {
        self.use_gen = self.use_gen.wrapping_add(1);
        self.use_gen
    }

    /// Returns the `PickMesh` ID for `(mdl_path, mesh_idx)`, lazily parsing `RawMdl`
    /// from `assets` on cache miss. Returns `None` for non-pickable/empty/lightshaft meshes.
    pub(crate) fn get_or_load_mesh_id(
        &mut self,
        assets: &mut GameAssets,
        mdl_path: &str,
        mesh_idx: usize,
    ) -> Option<u32> {
        let generation = self.bump_gen();
        if let Some(ids) = self.mdl_to_mesh_ids.get(mdl_path) {
            if let Some((_, last_gen)) = self.mdl_meta.get_mut(mdl_path) {
                *last_gen = generation;
            }
            return ids.get(mesh_idx).copied().flatten();
        }

        let (ids, added_bytes) = self.load_mdl_meshes(assets, mdl_path);
        let result = ids.get(mesh_idx).copied().flatten();
        self.mdl_to_mesh_ids.insert(mdl_path.to_string(), ids);
        self.mdl_meta
            .insert(mdl_path.to_string(), (added_bytes, generation));
        self.total_bytes = self.total_bytes.saturating_add(added_bytes);

        if self.total_bytes > PICK_CACHE_MAX_BYTES {
            self.evict_lru(mdl_path);
        }
        result
    }

    fn load_mdl_meshes(
        &mut self,
        assets: &mut GameAssets,
        mdl_path: &str,
    ) -> (Vec<Option<u32>>, usize) {
        let Some(bytes) = assets.try_read_uncached(mdl_path) else {
            return (Vec::new(), 0);
        };
        let Ok(raw) = RawMdl::parse(&bytes) else {
            return (Vec::new(), 0);
        };
        let mut ids = Vec::with_capacity(raw.meshes.len());
        let mut added_bytes = 0usize;
        for mesh in &raw.meshes {
            if mesh.category == MeshCategory::LightShaft {
                ids.push(None);
                continue;
            }
            let Some(pick_mesh) = extract_pick_mesh(&raw.lod0_vb, &raw.lod0_ib, mesh) else {
                ids.push(None);
                continue;
            };
            added_bytes = added_bytes.saturating_add(pick_mesh.approx_bytes());
            let id = self.next_mesh_id;
            self.next_mesh_id = self.next_mesh_id.wrapping_add(1).max(1);
            self.meshes.insert(id, pick_mesh);
            ids.push(Some(id));
        }
        (ids, added_bytes)
    }

    fn evict_lru(&mut self, keep_mdl: &str) {
        let mut candidates: Vec<(u64, String, usize)> = self
            .mdl_meta
            .iter()
            .filter(|(k, _)| k.as_str() != keep_mdl)
            .map(|(k, &(bytes, last_gen))| (last_gen, k.clone(), bytes))
            .collect();
        candidates.sort_by_key(|(last_gen, _, _)| *last_gen);

        for (_, mdl_path, bytes) in candidates {
            if self.total_bytes <= PICK_CACHE_MAX_BYTES {
                break;
            }
            if let Some(ids) = self.mdl_to_mesh_ids.remove(&mdl_path) {
                for id in ids.into_iter().flatten() {
                    self.meshes.remove(&id);
                }
            }
            self.mdl_meta.remove(&mdl_path);
            self.total_bytes = self.total_bytes.saturating_sub(bytes);
        }
    }
}

fn decode_vertex_position(vb: &[u8], voff: usize, vertex_type: u8) -> Option<[f32; 3]> {
    match vertex_type {
        14 => {
            let bytes = vb.get(voff..voff + 6)?;
            let x = f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            let y = f16::from_le_bytes([bytes[2], bytes[3]]).to_f32();
            let z = f16::from_le_bytes([bytes[4], bytes[5]]).to_f32();
            (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
        }
        2 | 3 => {
            let bytes = vb.get(voff..voff + 12)?;
            let x = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let y = f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let z = f32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
            (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
        }
        _ => None,
    }
}

fn extract_positions(lod0_vb: &[u8], mesh: &RawMesh, pos_el: RawVertexElement) -> Vec<[f32; 3]> {
    let st = pos_el.stream as usize;
    if st >= 3 {
        return Vec::new();
    }
    let base = mesh.vertex_buffer_offsets[st] as usize + pos_el.offset as usize;
    let stride = mesh.vertex_buffer_strides[st] as usize;
    let count = usize::from(mesh.vertex_count);
    let mut positions = Vec::with_capacity(count);
    for vi in 0..count {
        let voff = base + vi * stride;
        let pos = decode_vertex_position(lod0_vb, voff, pos_el.vertex_type).unwrap_or([0.0; 3]);
        positions.push(pos);
    }
    positions
}

fn extract_pick_mesh(lod0_vb: &[u8], lod0_ib: &[u8], mesh: &RawMesh) -> Option<PickMesh> {
    if mesh.vertex_count == 0 || mesh.index_count < 3 {
        return None;
    }
    let pos_el = *mesh.elements.iter().find(|e| e.vertex_usage == 0)?;
    let positions = extract_positions(lod0_vb, mesh, pos_el);
    if positions.is_empty() {
        return None;
    }

    let start_byte = (mesh.start_index as usize).checked_mul(2)?;
    let byte_len = (mesh.index_count as usize).checked_mul(2)?;
    let ib_slice = lod0_ib.get(start_byte..start_byte + byte_len)?;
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
    Some(PickMesh::new(positions, indices))
}
