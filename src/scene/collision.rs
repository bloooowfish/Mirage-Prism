use glam::{Mat4, Vec3};

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbHit, PcbMesh, PcbTriangle, raycast_triangles,
};

/// Bitmask of retail `.pcb` collision surfaces that define a room's placeable interior envelope.
pub const PCB_MAT_PLACEABLE: u64 = PCB_MAT_FLOOR | PCB_MAT_WALL | PCB_MAT_TABLETOP;

#[derive(Clone, Copy, Debug)]
struct CollisionChunk {
    aabb_min: Vec3,
    aabb_max: Vec3,
    start: usize,
    len: usize,
    material_union: u64,
}

/// World-space static collision geometry extracted from shell and fixture `.pcb` assets.
#[derive(Clone, Debug, Default)]
pub struct ShellCollisionData {
    pub triangles: Vec<PcbTriangle>,
    pub placeable_bounds_min: Vec3,
    pub placeable_bounds_max: Vec3,
    pub has_placeable_bounds: bool,
    chunks: Vec<CollisionChunk>,
}

impl ShellCollisionData {
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Appends a local-space `PcbMesh` transformed by `world` with `BgPart` material overrides.
    pub fn append_pcb(&mut self, mesh: &PcbMesh, world: Mat4, mat_id: u64, mat_mask: u64) {
        if mesh.triangles.is_empty() || !mesh.bounds_min.is_finite() || !mesh.bounds_max.is_finite()
        {
            return;
        }
        let start = self.triangles.len();
        self.triangles.reserve(mesh.triangles.len());
        let mut chunk_min = Vec3::splat(f32::INFINITY);
        let mut chunk_max = Vec3::splat(f32::NEG_INFINITY);
        let mut mat_union = 0u64;

        for tri in &mesh.triangles {
            let v0 = world.transform_point3(tri.v0);
            let v1 = world.transform_point3(tri.v1);
            let v2 = world.transform_point3(tri.v2);
            if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
                continue;
            }
            let normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
            let material = (tri.material & !mat_mask) | (mat_id & mat_mask);
            mat_union |= material;
            chunk_min = chunk_min.min(v0).min(v1).min(v2);
            chunk_max = chunk_max.max(v0).max(v1).max(v2);
            self.triangles.push(PcbTriangle {
                v0,
                v1,
                v2,
                normal,
                material,
            });
        }

        let len = self.triangles.len() - start;
        if len > 0 && chunk_min.is_finite() && chunk_max.is_finite() {
            self.chunks.push(CollisionChunk {
                aabb_min: chunk_min,
                aabb_max: chunk_max,
                start,
                len,
                material_union: mat_union,
            });
        }
    }

    /// Computes `placeable_bounds_min/max` from `PCB_MAT_PLACEABLE` triangles, falling back
    /// to `fallback_min/fallback_max` when shell triangles carry no placeable flags.
    pub fn finalize_bounds(&mut self, fallback_min: Vec3, fallback_max: Vec3) {
        let mut pmin = Vec3::splat(f32::INFINITY);
        let mut pmax = Vec3::splat(f32::NEG_INFINITY);
        let mut found_placeable = false;

        for tri in &self.triangles {
            if (tri.material & PCB_MAT_PLACEABLE) != 0 {
                pmin = pmin.min(tri.v0).min(tri.v1).min(tri.v2);
                pmax = pmax.max(tri.v0).max(tri.v1).max(tri.v2);
                found_placeable = true;
            }
        }

        if found_placeable && pmin.is_finite() && pmax.is_finite() {
            self.placeable_bounds_min = pmin;
            self.placeable_bounds_max = pmax;
            self.has_placeable_bounds = true;
        } else if !self.triangles.is_empty() && fallback_min.is_finite() && fallback_max.is_finite()
        {
            self.placeable_bounds_min = fallback_min;
            self.placeable_bounds_max = fallback_max;
            self.has_placeable_bounds = true;
        } else {
            self.placeable_bounds_min = fallback_min;
            self.placeable_bounds_max = fallback_max;
            self.has_placeable_bounds = false;
        }
    }

    /// Builds `ShellCollisionData` directly from pre-transformed world-space triangles.
    #[cfg(test)]
    pub fn from_world_triangles(
        triangles: Vec<PcbTriangle>,
        fallback_min: Vec3,
        fallback_max: Vec3,
    ) -> Self {
        let mut out = Self {
            triangles,
            placeable_bounds_min: Vec3::ZERO,
            placeable_bounds_max: Vec3::ZERO,
            has_placeable_bounds: false,
            chunks: Vec::new(),
        };
        if !out.triangles.is_empty() {
            let mut cmin = Vec3::splat(f32::INFINITY);
            let mut cmax = Vec3::splat(f32::NEG_INFINITY);
            let mut mat_union = 0u64;
            for tri in &out.triangles {
                cmin = cmin.min(tri.v0).min(tri.v1).min(tri.v2);
                cmax = cmax.max(tri.v0).max(tri.v1).max(tri.v2);
                mat_union |= tri.material;
            }
            if cmin.is_finite() && cmax.is_finite() {
                out.chunks.push(CollisionChunk {
                    aabb_min: cmin,
                    aabb_max: cmax,
                    start: 0,
                    len: out.triangles.len(),
                    material_union: mat_union,
                });
            }
        }
        out.finalize_bounds(fallback_min, fallback_max);
        out
    }

    /// Raycasts against shell collision triangles filtered by `mat_mask`.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32, mat_mask: u64) -> Option<PcbHit> {
        self.raycast_with_facing(origin, dir, max_dist, mat_mask, false)
    }

    /// Raycasts against front-facing shell collision triangles (`tri.normal.dot(dir) < 0.0`).
    pub fn raycast_front_face(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        mat_mask: u64,
    ) -> Option<PcbHit> {
        self.raycast_with_facing(origin, dir, max_dist, mat_mask, true)
    }

    fn raycast_with_facing(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        mat_mask: u64,
        front_face_only: bool,
    ) -> Option<PcbHit> {
        if self.triangles.is_empty()
            || !origin.is_finite()
            || !dir.is_finite()
            || !max_dist.is_finite()
            || max_dist <= 0.0
        {
            return None;
        }
        let dir_len_sq = dir.length_squared();
        if dir_len_sq < 1e-12 {
            return None;
        }
        let ray_dir = dir / dir_len_sq.sqrt();
        let test_slice = |slice: &[PcbTriangle], best_d: f32| {
            if front_face_only {
                crate::assets::pcb::raycast_triangles_front_face(
                    origin, ray_dir, best_d, mat_mask, slice,
                )
            } else {
                raycast_triangles(origin, ray_dir, best_d, mat_mask, slice)
            }
        };
        if self.chunks.is_empty() {
            return test_slice(&self.triangles, max_dist);
        }

        let mut best_dist = max_dist;
        let mut best: Option<PcbHit> = None;
        for chunk in &self.chunks {
            if mat_mask != 0 && (chunk.material_union & mat_mask) == 0 {
                continue;
            }
            if !ray_intersects_aabb(origin, ray_dir, best_dist, chunk.aabb_min, chunk.aabb_max) {
                continue;
            }
            let slice = &self.triangles[chunk.start..chunk.start + chunk.len];
            if let Some(hit) = test_slice(slice, best_dist) {
                best_dist = hit.distance;
                best = Some(hit);
            }
        }
        best
    }

    /// Raycasts straight down (`-Y`) from `origin` up to `max_dist` meters.
    pub fn raycast_down(&self, origin: Vec3, max_dist: f32, mat_mask: u64) -> Option<PcbHit> {
        self.raycast(origin, Vec3::NEG_Y, max_dist, mat_mask)
    }
}

fn ray_intersects_aabb(origin: Vec3, dir: Vec3, max_dist: f32, bmin: Vec3, bmax: Vec3) -> bool {
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    let orig = origin.to_array();
    let d = dir.to_array();
    let mn = bmin.to_array();
    let mx = bmax.to_array();

    for i in 0..3 {
        if d[i].abs() < 1e-8 {
            if orig[i] < mn[i] || orig[i] > mx[i] {
                return false;
            }
        } else {
            let inv = 1.0 / d[i];
            let mut t1 = (mn[i] - orig[i]) * inv;
            let mut t2 = (mx[i] - orig[i]) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return false;
            }
        }
    }
    true
}
