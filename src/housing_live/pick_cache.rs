use std::collections::HashMap;

use crate::assets::GameAssets;
use crate::assets::mdl::{MeshCategory, RawMdl};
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
            let Some(pick_mesh) = raw
                .extract_mesh_triangles(mesh)
                .map(|(positions, indices)| PickMesh::new(positions, indices))
            else {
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
