use std::f32::consts::TAU;

use glam::{Mat4, Vec3};

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbHit, PcbMesh, PcbTriangle,
    raycast_triangles,
};
use crate::scene::ids::SceneOwner;

/// Bitmask of retail `.pcb` collision surfaces that define a room's placeable interior envelope.
pub const PCB_MAT_PLACEABLE: u64 = PCB_MAT_FLOOR | PCB_MAT_WALL | PCB_MAT_TABLETOP;

/// Closest ray hit alongside whether the struck triangle faced the ray origin (`normal · dir < 0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignedPcbHit {
    pub hit: PcbHit,
    pub front_face: bool,
}

#[derive(Clone, Copy, Debug)]
struct CollisionChunk {
    owner: SceneOwner,
    aabb_min: Vec3,
    aabb_max: Vec3,
    start: usize,
    len: usize,
    material_union: u64,
}

/// Oriented housing plot boundary box extracted from retail `planmap.lgb` `MapRange`.
#[derive(Clone, Copy, Debug)]
pub struct PlotRangeObb {
    pub rigid: Mat4,
    pub inv_rigid: Mat4,
    pub half_extents: Vec3,
    pub local_min: Vec3,
    pub local_max: Vec3,
}

impl PlotRangeObb {
    pub fn from_rigid_and_extents(rigid: Mat4, half_extents: Vec3) -> Option<Self> {
        let ext = half_extents.abs();
        if !ext.is_finite() || ext.min_element() < 1e-4 {
            return None;
        }
        let inv_rigid = rigid.inverse();
        if !inv_rigid.is_finite() {
            return None;
        }
        let mut local_min = Vec3::splat(f32::INFINITY);
        let mut local_max = Vec3::splat(f32::NEG_INFINITY);
        for sx in [-ext.x, ext.x] {
            for sy in [-ext.y, ext.y] {
                for sz in [-ext.z, ext.z] {
                    let p = rigid.transform_point3(Vec3::new(sx, sy, sz));
                    local_min = local_min.min(p);
                    local_max = local_max.max(p);
                }
            }
        }
        (local_min.is_finite() && local_max.is_finite()).then_some(Self {
            rigid,
            inv_rigid,
            half_extents: ext,
            local_min,
            local_max,
        })
    }

    pub fn contains_point(&self, pos: Vec3) -> bool {
        let local = self.inv_rigid.transform_point3(pos);
        local.x.abs() <= self.half_extents.x + 1e-3
            && local.y.abs() <= self.half_extents.y + 1e-3
            && local.z.abs() <= self.half_extents.z + 1e-3
    }

    pub fn clamp_point(&self, pos: Vec3) -> Vec3 {
        let local = self.inv_rigid.transform_point3(pos);
        let clamped = local.clamp(-self.half_extents, self.half_extents);
        self.rigid.transform_point3(clamped)
    }
}

/// World-space static collision geometry extracted from shell and fixture `.pcb` and analytic assets.
#[derive(Clone, Debug, Default)]
pub struct ShellCollisionData {
    pub triangles: Vec<PcbTriangle>,
    pub placeable_bounds_min: Vec3,
    pub placeable_bounds_max: Vec3,
    pub has_placeable_bounds: bool,
    pub plot_ranges: Vec<PlotRangeObb>,
    chunks: Vec<CollisionChunk>,
    measured_shell_bounds: Option<(Vec3, Vec3)>,
}

/// Returns `true` when `tri` represents a vertical/steep wall or solid obstacle collider.
/// Retail `.pcb` floors carry `PCB_MAT_OBSTACLE` alongside `PCB_MAT_FLOOR`; flat walkable
/// floors and flat ceilings must not block horizontal wall-clearance checks.
pub fn is_blocking_wall_or_obstacle(tri: &PcbTriangle) -> bool {
    if (tri.material & PCB_MAT_FLOOR) != 0 && tri.normal.y > 0.707 {
        return false;
    }
    if tri.normal.y < -0.707 && (tri.material & PCB_MAT_WALL) == 0 {
        return false;
    }
    (tri.material & (PCB_MAT_WALL | PCB_MAT_OBSTACLE)) != 0 || tri.normal.y.abs() < 0.707
}

impl ShellCollisionData {
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Appends a local-space `PcbMesh` owned by `SceneOwner::Shell`.
    #[cfg(test)]
    pub fn append_pcb(&mut self, mesh: &PcbMesh, world: Mat4, mat_id: u64, mat_mask: u64) {
        self.append_pcb_owned(SceneOwner::Shell, mesh, world, mat_id, mat_mask);
    }

    /// Appends a local-space `PcbMesh` transformed by `world` with `BgPart` material overrides.
    pub fn append_pcb_owned(
        &mut self,
        owner: SceneOwner,
        mesh: &PcbMesh,
        world: Mat4,
        mat_id: u64,
        mat_mask: u64,
    ) {
        if mesh.triangles.is_empty() || !mesh.bounds_min.is_finite() || !mesh.bounds_max.is_finite()
        {
            return;
        }
        let start = self.triangles.len();
        self.triangles.reserve(mesh.triangles.len());
        for tri in &mesh.triangles {
            let v0 = world.transform_point3(tri.v0);
            let v1 = world.transform_point3(tri.v1);
            let v2 = world.transform_point3(tri.v2);
            if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
                continue;
            }
            let normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
            let material = (tri.material & !mat_mask) | (mat_id & mat_mask);
            self.triangles.push(PcbTriangle {
                v0,
                v1,
                v2,
                normal,
                material,
            });
        }
        self.record_chunk_from(owner, start);
    }

    /// Tessellates a local axis-aligned box `[local_min, local_max]` transformed by `world`.
    pub fn append_analytic_box(
        &mut self,
        owner: SceneOwner,
        world: Mat4,
        local_min: Vec3,
        local_max: Vec3,
        material: u64,
    ) {
        if !local_min.is_finite() || !local_max.is_finite() {
            return;
        }
        let mn = local_min.min(local_max);
        let mx = local_min.max(local_max);
        if (mx - mn).min_element() < 1e-4 {
            return;
        }
        let corners = [
            Vec3::new(mn.x, mn.y, mn.z), // 0: ---
            Vec3::new(mx.x, mn.y, mn.z), // 1: +--
            Vec3::new(mx.x, mx.y, mn.z), // 2: ++-
            Vec3::new(mn.x, mx.y, mn.z), // 3: -+-
            Vec3::new(mn.x, mn.y, mx.z), // 4: --+
            Vec3::new(mx.x, mn.y, mx.z), // 5: +-+
            Vec3::new(mx.x, mx.y, mx.z), // 6: +++
            Vec3::new(mn.x, mx.y, mx.z), // 7: -++
        ];
        // Outward CCW faces around the local AABB.
        let faces: [[usize; 4]; 6] = [
            [4, 5, 6, 7], // +Z
            [1, 0, 3, 2], // -Z
            [5, 1, 2, 6], // +X
            [0, 4, 7, 3], // -X
            [3, 7, 6, 2], // +Y
            [0, 1, 5, 4], // -Y
        ];
        let start = self.triangles.len();
        self.triangles.reserve(12);
        for [i0, i1, i2, i3] in faces {
            let p0 = world.transform_point3(corners[i0]);
            let p1 = world.transform_point3(corners[i1]);
            let p2 = world.transform_point3(corners[i2]);
            let p3 = world.transform_point3(corners[i3]);
            self.push_world_quad(p0, p1, p2, p3, material);
        }
        self.record_chunk_from(owner, start);
    }

    /// Tessellates a local XY plane centered at origin with `half_extents` (`[hx, hy]`).
    pub fn append_analytic_plane(
        &mut self,
        owner: SceneOwner,
        world: Mat4,
        half_extents: [f32; 2],
        material: u64,
        two_sided: bool,
    ) {
        let hx = half_extents[0].abs();
        let hy = half_extents[1].abs();
        if !hx.is_finite() || !hy.is_finite() || hx < 1e-4 || hy < 1e-4 {
            return;
        }
        let p0 = world.transform_point3(Vec3::new(-hx, -hy, 0.0));
        let p1 = world.transform_point3(Vec3::new(hx, -hy, 0.0));
        let p2 = world.transform_point3(Vec3::new(hx, hy, 0.0));
        let p3 = world.transform_point3(Vec3::new(-hx, hy, 0.0));
        let start = self.triangles.len();
        self.push_world_quad(p0, p1, p2, p3, material);
        if two_sided {
            self.push_world_quad(p0, p3, p2, p1, material);
        }
        self.record_chunk_from(owner, start);
    }

    /// Tessellates a 12-segment vertical cylinder along local Y (`[-half_height, +half_height]`).
    pub fn append_analytic_cylinder(
        &mut self,
        owner: SceneOwner,
        world: Mat4,
        radius: f32,
        half_height: f32,
        material: u64,
    ) {
        if !radius.is_finite() || !half_height.is_finite() || radius < 1e-4 || half_height < 1e-4 {
            return;
        }
        const SEGS: usize = 12;
        let top_c = world.transform_point3(Vec3::new(0.0, half_height, 0.0));
        let bot_c = world.transform_point3(Vec3::new(0.0, -half_height, 0.0));
        let start = self.triangles.len();
        self.triangles.reserve(SEGS * 4);
        for i in 0..SEGS {
            let a0 = (i as f32 / SEGS as f32) * TAU;
            let a1 = ((i + 1) as f32 / SEGS as f32) * TAU;
            let b0 = world.transform_point3(Vec3::new(
                a0.cos() * radius,
                -half_height,
                a0.sin() * radius,
            ));
            let b1 = world.transform_point3(Vec3::new(
                a1.cos() * radius,
                -half_height,
                a1.sin() * radius,
            ));
            let t0 = world.transform_point3(Vec3::new(
                a0.cos() * radius,
                half_height,
                a0.sin() * radius,
            ));
            let t1 = world.transform_point3(Vec3::new(
                a1.cos() * radius,
                half_height,
                a1.sin() * radius,
            ));
            self.push_world_quad(b1, b0, t0, t1, material);
            self.push_world_tri(top_c, t1, t0, material);
            self.push_world_tri(bot_c, b0, b1, material);
        }
        self.record_chunk_from(owner, start);
    }

    /// Tessellates an octahedron-subdivided sphere collider centered at origin.
    pub fn append_analytic_sphere(
        &mut self,
        owner: SceneOwner,
        world: Mat4,
        radius: f32,
        material: u64,
    ) {
        if !radius.is_finite() || radius < 1e-4 {
            return;
        }
        let xp = Vec3::X * radius;
        let xn = -Vec3::X * radius;
        let yp = Vec3::Y * radius;
        let yn = -Vec3::Y * radius;
        let zp = Vec3::Z * radius;
        let zn = -Vec3::Z * radius;
        let oct_faces = [
            [yp, zp, xp],
            [yp, xp, zn],
            [yp, zn, xn],
            [yp, xn, zp],
            [yn, xp, zp],
            [yn, zn, xp],
            [yn, xn, zn],
            [yn, zp, xn],
        ];
        let start = self.triangles.len();
        self.triangles.reserve(32);
        for [a, b, c] in oct_faces {
            let ab = (a + b).normalize_or_zero() * radius;
            let bc = (b + c).normalize_or_zero() * radius;
            let ca = (c + a).normalize_or_zero() * radius;
            for [p0, p1, p2] in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                self.push_world_tri(
                    world.transform_point3(p0),
                    world.transform_point3(p1),
                    world.transform_point3(p2),
                    material,
                );
            }
        }
        self.record_chunk_from(owner, start);
    }

    fn push_world_tri(&mut self, v0: Vec3, v1: Vec3, v2: Vec3, material: u64) {
        if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
            return;
        }
        let normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
        if normal.length_squared() < 1e-10 {
            return;
        }
        self.triangles.push(PcbTriangle {
            v0,
            v1,
            v2,
            normal,
            material,
        });
    }

    fn push_world_quad(&mut self, p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, material: u64) {
        self.push_world_tri(p0, p1, p2, material);
        self.push_world_tri(p0, p2, p3, material);
    }

    fn record_chunk_from(&mut self, owner: SceneOwner, start: usize) {
        let len = self.triangles.len().saturating_sub(start);
        if len == 0 {
            return;
        }
        let mut chunk_min = Vec3::splat(f32::INFINITY);
        let mut chunk_max = Vec3::splat(f32::NEG_INFINITY);
        let mut mat_union = 0u64;
        for tri in &self.triangles[start..] {
            chunk_min = chunk_min.min(tri.v0).min(tri.v1).min(tri.v2);
            chunk_max = chunk_max.max(tri.v0).max(tri.v1).max(tri.v2);
            mat_union |= tri.material;
        }
        if chunk_min.is_finite() && chunk_max.is_finite() {
            self.chunks.push(CollisionChunk {
                owner,
                aabb_min: chunk_min,
                aabb_max: chunk_max,
                start,
                len,
                material_union: mat_union,
            });
        }
    }

    /// Replaces all collision chunks owned by `owner` with `replacement` (used on live fixture swaps).
    pub fn replace_owner(&mut self, owner: SceneOwner, replacement: &ShellCollisionData) {
        let mut next_tris = Vec::with_capacity(self.triangles.len() + replacement.triangles.len());
        let mut next_chunks = Vec::with_capacity(self.chunks.len() + replacement.chunks.len());
        for chunk in &self.chunks {
            if chunk.owner == owner {
                continue;
            }
            let slice = &self.triangles[chunk.start..chunk.start + chunk.len];
            let new_start = next_tris.len();
            next_tris.extend_from_slice(slice);
            next_chunks.push(CollisionChunk {
                owner: chunk.owner,
                aabb_min: chunk.aabb_min,
                aabb_max: chunk.aabb_max,
                start: new_start,
                len: slice.len(),
                material_union: chunk.material_union,
            });
        }
        if replacement.chunks.is_empty() && !replacement.triangles.is_empty() {
            let new_start = next_tris.len();
            next_tris.extend_from_slice(&replacement.triangles);
            self.triangles = next_tris;
            self.chunks = next_chunks;
            self.record_chunk_from(owner, new_start);
        } else {
            for chunk in &replacement.chunks {
                let slice = &replacement.triangles[chunk.start..chunk.start + chunk.len];
                if slice.is_empty() {
                    continue;
                }
                let new_start = next_tris.len();
                next_tris.extend_from_slice(slice);
                next_chunks.push(CollisionChunk {
                    owner,
                    aabb_min: chunk.aabb_min,
                    aabb_max: chunk.aabb_max,
                    start: new_start,
                    len: slice.len(),
                    material_union: chunk.material_union,
                });
            }
            self.triangles = next_tris;
            self.chunks = next_chunks;
        }
        self.refresh_bounds();
    }

    /// Appends pre-transformed world-space triangles as one spatial collision chunk.
    #[cfg(test)]
    pub fn append_world_triangles(&mut self, owner: SceneOwner, tris: &[PcbTriangle]) {
        if tris.is_empty() {
            return;
        }
        let start = self.triangles.len();
        self.triangles.extend_from_slice(tris);
        self.record_chunk_from(owner, start);
    }

    /// Model bounds from the housing shell only, independent of placed items or replaceable mounts.
    pub(super) fn record_shell_corner(&mut self, corner: Vec3) {
        if corner.is_finite() {
            let (min, max) = self.measured_shell_bounds.get_or_insert((corner, corner));
            *min = min.min(corner);
            *max = max.max(corner);
        }
    }

    #[cfg(test)]
    pub fn finalize_bounds(&mut self, fallback_min: Vec3, fallback_max: Vec3) {
        self.measured_shell_bounds = (fallback_min.is_finite()
            && fallback_max.is_finite()
            && fallback_min.cmple(fallback_max).all())
        .then_some((fallback_min, fallback_max));
        self.refresh_bounds();
    }

    pub(super) fn refresh_bounds(&mut self) {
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
        } else if let Some((min, max)) = self.measured_shell_bounds {
            self.placeable_bounds_min = min;
            self.placeable_bounds_max = max;
            self.has_placeable_bounds = true;
        } else {
            self.placeable_bounds_min = Vec3::ZERO;
            self.placeable_bounds_max = Vec3::ZERO;
            self.has_placeable_bounds = false;
        }
    }

    pub fn add_plot_range(&mut self, rigid: Mat4, half_extents: Vec3) {
        if let Some(obb) = PlotRangeObb::from_rigid_and_extents(rigid, half_extents) {
            self.plot_ranges.push(obb);
        }
    }

    pub fn contains_in_plot_range(&self, pos: Vec3) -> bool {
        self.plot_ranges.iter().any(|r| r.contains_point(pos))
    }

    pub fn plot_range_bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut pmin = Vec3::splat(f32::INFINITY);
        let mut pmax = Vec3::splat(f32::NEG_INFINITY);
        for r in &self.plot_ranges {
            pmin = pmin.min(r.local_min);
            pmax = pmax.max(r.local_max);
        }
        (!self.plot_ranges.is_empty() && pmin.is_finite() && pmax.is_finite())
            .then_some((pmin, pmax))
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
            ..Self::default()
        };
        out.record_chunk_from(SceneOwner::Shell, 0);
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

    /// Raycasts blocking wall/obstacle surfaces, preserving raw outward triangle normals
    /// and reporting whether the ray entered from the front side (`front_face`).
    pub fn raycast_blocking(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<SignedPcbHit> {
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
        let mut best_dist = max_dist;
        let mut best: Option<SignedPcbHit> = None;

        if self.chunks.is_empty() {
            for tri in &self.triangles {
                if is_blocking_wall_or_obstacle(tri)
                    && let Some(hit) = raycast_single_tri_signed(origin, ray_dir, best_dist, tri)
                {
                    best_dist = hit.hit.distance;
                    best = Some(hit);
                }
            }
            return best;
        }

        for chunk in &self.chunks {
            if !ray_intersects_aabb(origin, ray_dir, best_dist, chunk.aabb_min, chunk.aabb_max) {
                continue;
            }
            for tri in &self.triangles[chunk.start..chunk.start + chunk.len] {
                if is_blocking_wall_or_obstacle(tri)
                    && let Some(hit) = raycast_single_tri_signed(origin, ray_dir, best_dist, tri)
                {
                    best_dist = hit.hit.distance;
                    best = Some(hit);
                }
            }
        }
        best
    }

    /// Raycasts straight down (`-Y`) across all collision triangles, returning the raw hit and
    /// `true` when the struck triangle faces downward (`raw_normal.y < -0.5`, i.e., a ceiling).
    pub fn raycast_any_down(&self, origin: Vec3, max_dist: f32) -> Option<(PcbHit, bool)> {
        if self.triangles.is_empty()
            || !origin.is_finite()
            || !max_dist.is_finite()
            || max_dist <= 0.0
        {
            return None;
        }
        let ray_dir = Vec3::NEG_Y;
        let mut best_dist = max_dist;
        let mut best: Option<(PcbHit, bool)> = None;

        if self.chunks.is_empty() {
            for tri in &self.triangles {
                if let Some(signed) = raycast_single_tri_signed(origin, ray_dir, best_dist, tri) {
                    best_dist = signed.hit.distance;
                    best = Some((signed.hit, tri.normal.y < -0.5));
                }
            }
            return best;
        }

        for chunk in &self.chunks {
            if !ray_intersects_aabb(origin, ray_dir, best_dist, chunk.aabb_min, chunk.aabb_max) {
                continue;
            }
            for tri in &self.triangles[chunk.start..chunk.start + chunk.len] {
                if let Some(signed) = raycast_single_tri_signed(origin, ray_dir, best_dist, tri) {
                    best_dist = signed.hit.distance;
                    best = Some((signed.hit, tri.normal.y < -0.5));
                }
            }
        }
        best
    }

    /// Raycasts straight down (`-Y`) from `origin` up to `max_dist` meters.
    pub fn raycast_down(&self, origin: Vec3, max_dist: f32, mat_mask: u64) -> Option<PcbHit> {
        self.raycast(origin, Vec3::NEG_Y, max_dist, mat_mask)
    }
}

fn raycast_single_tri_signed(
    origin: Vec3,
    ray_dir: Vec3,
    best_t: f32,
    tri: &PcbTriangle,
) -> Option<SignedPcbHit> {
    let edge1 = tri.v1 - tri.v0;
    let edge2 = tri.v2 - tri.v0;
    let h = ray_dir.cross(edge2);
    let det = edge1.dot(h);
    if det.abs() < 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let s = origin - tri.v0;
    let u = inv_det * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(edge1);
    let v = inv_det * ray_dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = inv_det * edge2.dot(q);
    if t < 0.0 || t > best_t {
        return None;
    }
    Some(SignedPcbHit {
        hit: PcbHit {
            distance: t,
            point: origin + ray_dir * t,
            normal: tri.normal,
            material: tri.material,
        },
        front_face: tri.normal.dot(ray_dir) < 0.0,
    })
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
