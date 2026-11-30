use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::housing_scene::ids::{ObjectId, SceneOwner};

/// Triangle count strictly above which [`PickMesh`] builds a [`FlatBvh`].
pub const BVH_TRIANGLE_THRESHOLD: usize = 256;
/// Depth tolerance (meters) so furniture resting flush on a floor or wall is not occluded by it.
pub const OCCLUSION_DEPTH_EPS: f32 = 1e-3;

const BVH_LEAF_MAX_TRIS: usize = 8;
const BVH_MAX_DEPTH: u32 = 48;
const BVH_STACK_CAP: usize = 64;

/// Triangle winding cull mode matching D3D11 `FrontCounterClockwise = true`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TriangleCull {
    #[default]
    None,
    Back,
    Front,
}

/// World- or local-space ray with a unit-length direction vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickRay {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl PickRay {
    /// Unprojects a screen pixel coordinate (`px` in `[0, width] x [0, height]`, top-left origin)
    /// into a world-space ray using a Reverse-Z (`1.0` near, `0.0` far) inverse view-projection matrix.
    ///
    /// Unprojecting at `ndc_z = 1.0` (near plane) and `ndc_z = 0.01` works cleanly for both finite
    /// and infinite Reverse-Z projection matrices while avoiding precision loss near `z = 0`.
    pub fn from_screen_px(
        inv_view_proj: Mat4,
        px: [f32; 2],
        viewport_size: [f32; 2],
    ) -> Option<Self> {
        if !is_valid_viewport(viewport_size) || !is_finite_pair(px) || !inv_view_proj.is_finite() {
            return None;
        }
        let [w, h] = viewport_size;
        let ndc_x = (px[0] / w) * 2.0 - 1.0;
        let ndc_y = 1.0 - (px[1] / h) * 2.0;

        let near_h = inv_view_proj * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
        let far_h = inv_view_proj * Vec4::new(ndc_x, ndc_y, 0.01, 1.0);
        if near_h.w.abs() <= 1e-6 || far_h.w.abs() <= 1e-6 {
            return None;
        }

        let near_pos = near_h.truncate() / near_h.w;
        let far_pos = far_h.truncate() / far_h.w;
        let delta = far_pos - near_pos;
        let len_sq = delta.length_squared();
        if !len_sq.is_finite() || len_sq <= 1e-12 {
            return None;
        }
        Some(Self {
            origin: near_pos,
            dir: delta / len_sq.sqrt(),
        })
    }

    /// Evaluates the point at distance `t` along this ray.
    pub fn point_at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }
}

#[derive(Clone, Copy, Debug)]
struct FlatBvhNode {
    aabb_min: [f32; 3],
    /// Leaf (`count > 0`): start index into `tri_order`.
    /// Internal (`count == 0`): index of right child in `nodes` (left child is `node_idx + 1`).
    first: u32,
    aabb_max: [f32; 3],
    count: u32,
}

#[derive(Clone, Copy)]
struct TriBuildInfo {
    tri_idx: u32,
    aabb_min: Vec3,
    aabb_max: Vec3,
    centroid: Vec3,
}

/// Compact flat median-split BVH for meshes exceeding [`BVH_TRIANGLE_THRESHOLD`] triangles.
#[derive(Clone, Debug)]
pub struct FlatBvh {
    nodes: Vec<FlatBvhNode>,
    tri_order: Vec<u32>,
}

impl FlatBvh {
    fn build(positions: &[[f32; 3]], indices: &[u16]) -> Option<Self> {
        let tri_count = indices.len() / 3;
        let mut tris = Vec::with_capacity(tri_count);
        for ti in 0..tri_count {
            let Some((v0, v1, v2)) = fetch_triangle(positions, indices, ti) else {
                continue;
            };
            let aabb_min = v0.min(v1).min(v2);
            let aabb_max = v0.max(v1).max(v2);
            let centroid = (v0 + v1 + v2) * (1.0 / 3.0);
            tris.push(TriBuildInfo {
                tri_idx: ti as u32,
                aabb_min,
                aabb_max,
                centroid,
            });
        }
        if tris.is_empty() {
            return None;
        }

        let mut nodes = Vec::with_capacity((tris.len() / (BVH_LEAF_MAX_TRIS / 2).max(1)).max(1));
        let mut tri_order = Vec::with_capacity(tris.len());
        build_bvh_node(&mut nodes, &mut tri_order, &mut tris, 0);
        Some(Self { nodes, tri_order })
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.tri_order.len()
    }

    pub fn approx_bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<FlatBvhNode>()
            + self.tri_order.len() * std::mem::size_of::<u32>()
    }

    fn ray_intersect_culled(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        ray: &PickRay,
        cull: TriangleCull,
    ) -> Option<(f32, Vec3)> {
        if self.nodes.is_empty() {
            return None;
        }
        let root = self.nodes[0];
        ray_aabb(
            ray,
            Vec3::from_array(root.aabb_min),
            Vec3::from_array(root.aabb_max),
        )?;

        let mut stack = [0usize; BVH_STACK_CAP];
        let mut sp = 1usize;
        let mut best_t = f32::INFINITY;
        let mut best_normal = Vec3::ZERO;
        let mut found = false;

        while sp > 0 {
            sp -= 1;
            let node_idx = stack[sp];
            let node = self.nodes[node_idx];

            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &ti in &self.tri_order[start..end] {
                    if let Some((v0, v1, v2)) = fetch_triangle(positions, indices, ti as usize)
                        && let Some((t, n)) = ray_triangle_culled(ray, v0, v1, v2, cull)
                        && t < best_t
                    {
                        best_t = t;
                        best_normal = n;
                        found = true;
                    }
                }
                continue;
            }

            let left_idx = node_idx + 1;
            let right_idx = node.first as usize;
            let left_t = ray_aabb(
                ray,
                Vec3::from_array(self.nodes[left_idx].aabb_min),
                Vec3::from_array(self.nodes[left_idx].aabb_max),
            )
            .filter(|&t| t < best_t);
            let right_t = ray_aabb(
                ray,
                Vec3::from_array(self.nodes[right_idx].aabb_min),
                Vec3::from_array(self.nodes[right_idx].aabb_max),
            )
            .filter(|&t| t < best_t);

            push_children(&mut stack, &mut sp, left_idx, left_t, right_idx, right_t);
        }

        found.then_some((best_t, best_normal))
    }
}

fn push_children(
    stack: &mut [usize; BVH_STACK_CAP],
    sp: &mut usize,
    left_idx: usize,
    left_t: Option<f32>,
    right_idx: usize,
    right_t: Option<f32>,
) {
    match (left_t, right_t) {
        (Some(lt), Some(rt)) => {
            // Push farther child first so nearer child is popped first for tighter pruning.
            let (far_idx, near_idx) = if lt <= rt {
                (right_idx, left_idx)
            } else {
                (left_idx, right_idx)
            };
            if *sp < stack.len() {
                stack[*sp] = far_idx;
                *sp += 1;
            }
            if *sp < stack.len() {
                stack[*sp] = near_idx;
                *sp += 1;
            }
        }
        (Some(_), None) => {
            if *sp < stack.len() {
                stack[*sp] = left_idx;
                *sp += 1;
            }
        }
        (None, Some(_)) => {
            if *sp < stack.len() {
                stack[*sp] = right_idx;
                *sp += 1;
            }
        }
        (None, None) => {}
    }
}

fn build_bvh_node(
    nodes: &mut Vec<FlatBvhNode>,
    tri_order: &mut Vec<u32>,
    tris: &mut [TriBuildInfo],
    depth: u32,
) {
    let mut aabb_min = Vec3::splat(f32::INFINITY);
    let mut aabb_max = Vec3::splat(f32::NEG_INFINITY);
    let mut cmin = Vec3::splat(f32::INFINITY);
    let mut cmax = Vec3::splat(f32::NEG_INFINITY);

    for t in tris.iter() {
        aabb_min = aabb_min.min(t.aabb_min);
        aabb_max = aabb_max.max(t.aabb_max);
        cmin = cmin.min(t.centroid);
        cmax = cmax.max(t.centroid);
    }

    let node_idx = nodes.len();
    nodes.push(FlatBvhNode {
        aabb_min: aabb_min.to_array(),
        first: 0,
        aabb_max: aabb_max.to_array(),
        count: 0,
    });

    let extent = cmax - cmin;
    let axis = if extent.y > extent.x && extent.y >= extent.z {
        1
    } else if extent.z > extent.x && extent.z > extent.y {
        2
    } else {
        0
    };

    if tris.len() <= BVH_LEAF_MAX_TRIS || depth >= BVH_MAX_DEPTH || extent[axis] <= 1e-7 {
        let first = tri_order.len() as u32;
        for t in tris.iter() {
            tri_order.push(t.tri_idx);
        }
        nodes[node_idx].first = first;
        nodes[node_idx].count = tris.len() as u32;
        return;
    }

    let mid = tris.len() / 2;
    tris.select_nth_unstable_by(mid, |a, b| a.centroid[axis].total_cmp(&b.centroid[axis]));
    let (left, right) = tris.split_at_mut(mid);

    build_bvh_node(nodes, tri_order, left, depth + 1);
    let right_idx = nodes.len() as u32;
    build_bvh_node(nodes, tri_order, right, depth + 1);

    nodes[node_idx].first = right_idx;
    nodes[node_idx].count = 0;
}

/// Compact CPU triangle mesh used for narrowphase raycast picking.
#[derive(Clone, Debug)]
pub struct PickMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u16>,
    pub local_aabb: (Vec3, Vec3),
    pub bvh: Option<FlatBvh>,
}

impl PickMesh {
    pub fn new(positions: Vec<[f32; 3]>, indices: Vec<u16>) -> Self {
        let tri_count = indices.len() / 3;
        let local_aabb = compute_local_aabb(&positions, &indices);
        let bvh = if tri_count > BVH_TRIANGLE_THRESHOLD {
            FlatBvh::build(&positions, &indices)
        } else {
            None
        };
        Self {
            positions,
            indices,
            local_aabb,
            bvh,
        }
    }

    /// Returns `(t, local_normal)` for the closest triangle intersection along `local_ray`.
    pub fn ray_intersect(&self, local_ray: &PickRay) -> Option<(f32, Vec3)> {
        self.ray_intersect_culled(local_ray, TriangleCull::None)
    }

    /// Returns `(t, local_normal)` for the closest triangle matching `cull` along `local_ray`.
    pub fn ray_intersect_culled(
        &self,
        local_ray: &PickRay,
        cull: TriangleCull,
    ) -> Option<(f32, Vec3)> {
        let tri_count = self.indices.len() / 3;
        if tri_count == 0 {
            return None;
        }
        ray_aabb(local_ray, self.local_aabb.0, self.local_aabb.1)?;

        if let Some(bvh) = &self.bvh {
            return bvh.ray_intersect_culled(&self.positions, &self.indices, local_ray, cull);
        }

        let mut best_t = f32::INFINITY;
        let mut best_normal = Vec3::ZERO;
        let mut found = false;
        for ti in 0..tri_count {
            if let Some((v0, v1, v2)) = fetch_triangle(&self.positions, &self.indices, ti)
                && let Some((t, n)) = ray_triangle_culled(local_ray, v0, v1, v2, cull)
                && t < best_t
            {
                best_t = t;
                best_normal = n;
                found = true;
            }
        }
        found.then_some((best_t, best_normal))
    }

    /// Approximate heap footprint in bytes for LRU cache budgeting.
    pub fn approx_bytes(&self) -> usize {
        self.positions.len() * std::mem::size_of::<[f32; 3]>()
            + self.indices.len() * std::mem::size_of::<u16>()
            + self.bvh.as_ref().map_or(0, FlatBvh::approx_bytes)
    }
}

/// World-space pickable mesh instance referencing a [`PickMesh`] by `mesh_id`.
#[derive(Clone, Copy, Debug)]
pub struct PickInstance {
    pub owner: SceneOwner,
    pub world: Mat4,
    pub inv_world: Mat4,
    pub world_aabb: (Vec3, Vec3),
    pub mesh_id: u32,
    pub pickable: bool,
    pub two_sided: bool,
    pub occludes_placed: bool,
}

/// World-space raycast hit result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickHit {
    pub owner: SceneOwner,
    pub t: f32,
    pub world_pos: Vec3,
    pub world_normal: Vec3,
}

/// Viewport raycast result with occluded placed furniture filtered behind opaque architecture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewportPickResult {
    pub placed_hits: Vec<PickHit>,
    pub first_shell_hit: Option<PickHit>,
}

/// Slab ray-AABB intersection. Returns entry `t >= 0.0` (or `0.0` if origin is inside the box).
pub fn ray_aabb(ray: &PickRay, min: Vec3, max: Vec3) -> Option<f32> {
    if !ray.origin.is_finite()
        || !ray.dir.is_finite()
        || !min.is_finite()
        || !max.is_finite()
        || min.x > max.x
        || min.y > max.y
        || min.z > max.z
    {
        return None;
    }
    let mut tmin = f32::NEG_INFINITY;
    let mut tmax = f32::INFINITY;

    for axis in 0..3 {
        let o = ray.origin[axis];
        let d = ray.dir[axis];
        let bmin = min[axis];
        let bmax = max[axis];
        if d.abs() < 1e-8 {
            if !(bmin..=bmax).contains(&o) {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / d;
        let mut t0 = (bmin - o) * inv_d;
        let mut t1 = (bmax - o) * inv_d;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        tmin = tmin.max(t0);
        tmax = tmax.min(t1);
        if tmax < tmin {
            return None;
        }
    }

    if tmax < 0.0 || !tmin.is_finite() {
        return None;
    }
    Some(tmin.max(0.0))
}

/// Two-sided Möller–Trumbore ray-triangle intersection.
///
/// Hits both front and back faces (reliable for glass and thin sheets) and returns `(t, normal)`
/// with a unit `normal` oriented toward the ray origin (`normal.dot(ray.dir) <= 0.0`).
pub fn ray_triangle(ray: &PickRay, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<(f32, Vec3)> {
    ray_triangle_culled(ray, v0, v1, v2, TriangleCull::None)
}

/// Möller–Trumbore ray-triangle intersection honoring `cull` (CCW front-face convention).
pub fn ray_triangle_culled(
    ray: &PickRay,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
    cull: TriangleCull,
) -> Option<(f32, Vec3)> {
    const EPS: f32 = 1e-8;
    const BARY_EPS: f32 = 1e-6;

    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = ray.dir.cross(e2);
    let det = e1.dot(h);
    if !det.is_finite() {
        return None;
    }
    let valid_det = match cull {
        TriangleCull::None => det.abs() >= EPS,
        TriangleCull::Back => det >= EPS,
        TriangleCull::Front => det <= -EPS,
    };
    if !valid_det {
        return None;
    }

    let inv_det = 1.0 / det;
    let s = ray.origin - v0;
    let u = inv_det * s.dot(h);
    if !(-BARY_EPS..=1.0 + BARY_EPS).contains(&u) {
        return None;
    }

    let q = s.cross(e1);
    let v = inv_det * ray.dir.dot(q);
    if v < -BARY_EPS || u + v > 1.0 + BARY_EPS {
        return None;
    }

    let t = inv_det * e2.dot(q);
    if t < 0.0 || !t.is_finite() {
        return None;
    }

    let raw_n = e1.cross(e2);
    let len_sq = raw_n.length_squared();
    if len_sq < 1e-16 || !len_sq.is_finite() {
        return None;
    }
    let mut normal = raw_n / len_sq.sqrt();
    if normal.dot(ray.dir) > 0.0 {
        normal = -normal;
    }
    Some((t, normal))
}

/// Viewport CPU raycast returning unoccluded `Placed` hits (closest-first) and the closest
/// `Shell`/`Fixture` hit, dropping placed items strictly behind opaque occluding surfaces.
pub fn pick_viewport_sorted(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
) -> ViewportPickResult {
    let mut per_placed: BTreeMap<ObjectId, PickHit> = BTreeMap::new();
    let mut first_shell_hit: Option<PickHit> = None;
    let mut nearest_occluder_t = f32::INFINITY;

    for inst in instances {
        if !inst.pickable || ray_aabb(ray, inst.world_aabb.0, inst.world_aabb.1).is_none() {
            continue;
        }
        let Some(mesh) = meshes.get(&inst.mesh_id) else {
            continue;
        };
        let Some(hit) = intersect_instance(ray, inst, mesh) else {
            continue;
        };
        if inst.occludes_placed && hit.t < nearest_occluder_t {
            nearest_occluder_t = hit.t;
        }
        match inst.owner {
            SceneOwner::Placed(id) => {
                per_placed
                    .entry(id)
                    .and_modify(|prev| {
                        if hit.t < prev.t {
                            *prev = hit;
                        }
                    })
                    .or_insert(hit);
            }
            SceneOwner::Shell | SceneOwner::Fixture(_) => {
                if first_shell_hit.is_none_or(|prev| hit.t < prev.t) {
                    first_shell_hit = Some(hit);
                }
            }
        }
    }

    let max_t = nearest_occluder_t + OCCLUSION_DEPTH_EPS;
    let mut placed_hits: Vec<PickHit> = per_placed.into_values().filter(|h| h.t <= max_t).collect();
    // A stable distance sort preserves ObjectId order for coplanar hits across repeated clicks.
    placed_hits.sort_by(|a, b| a.t.total_cmp(&b.t));
    ViewportPickResult {
        placed_hits,
        first_shell_hit,
    }
}

/// Two-phase CPU raycast returning all intersected pickable owners sorted ascending by `t`.
///
/// Multiple submeshes belonging to the same [`SceneOwner`] are deduplicated to their closest hit,
/// while distinct overlapping/occluded/transparent owners are preserved for click-cycling.
#[cfg(any(test, feature = "test-hooks"))]
pub fn pick_sorted(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
) -> Vec<PickHit> {
    let mut per_owner: HashMap<SceneOwner, PickHit> = HashMap::new();

    for inst in instances {
        if !inst.pickable {
            continue;
        }
        let Some(aabb_t) = ray_aabb(ray, inst.world_aabb.0, inst.world_aabb.1) else {
            continue;
        };
        if let Some(existing) = per_owner.get(&inst.owner)
            && aabb_t >= existing.t
        {
            continue;
        }
        let Some(mesh) = meshes.get(&inst.mesh_id) else {
            continue;
        };
        let Some(hit) = intersect_instance(ray, inst, mesh) else {
            continue;
        };
        per_owner
            .entry(inst.owner)
            .and_modify(|prev| {
                if hit.t < prev.t {
                    *prev = hit;
                }
            })
            .or_insert(hit);
    }

    let mut hits: Vec<PickHit> = per_owner.into_values().collect();
    hits.sort_by(|a, b| a.t.total_cmp(&b.t));
    hits
}

/// Closest surface intersection + unit world normal (for placement ghost surface snapping),
/// skipping any instances whose `owner` appears in `exclude_owners`.
pub fn surface_raycast(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
    exclude_owners: &[SceneOwner],
) -> Option<PickHit> {
    surface_raycast_impl(ray, instances, meshes, exclude_owners, false)
}

/// Front-face-only surface intersection (never hits or flips back faces), used for wall-mount
/// probes so rays inside/behind a wall never snap onto its far face.
pub fn surface_raycast_front_face(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
    exclude_owners: &[SceneOwner],
) -> Option<PickHit> {
    surface_raycast_impl(ray, instances, meshes, exclude_owners, true)
}

fn surface_raycast_impl(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
    exclude_owners: &[SceneOwner],
    front_face_only: bool,
) -> Option<PickHit> {
    let mut candidates: Vec<(f32, &PickInstance)> = Vec::new();
    for inst in instances {
        if !inst.pickable || exclude_owners.contains(&inst.owner) {
            continue;
        }
        if let Some(aabb_t) = ray_aabb(ray, inst.world_aabb.0, inst.world_aabb.1) {
            candidates.push((aabb_t, inst));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut best: Option<PickHit> = None;
    for (aabb_t, inst) in candidates {
        if best.is_some_and(|b| aabb_t >= b.t) {
            break;
        }
        let Some(mesh) = meshes.get(&inst.mesh_id) else {
            continue;
        };
        let Some(hit) = intersect_instance_impl(ray, inst, mesh, front_face_only) else {
            continue;
        };
        if best.is_none_or(|b| hit.t < b.t) {
            best = Some(hit);
        }
    }
    best
}

/// Selects all pickable `SceneOwner::Placed(id)` objects whose world AABB intersects the
/// screen-space marquee rectangle (in front of the camera, including occluded objects).
pub fn marquee_select(
    view_proj: Mat4,
    rect_min_px: [f32; 2],
    rect_max_px: [f32; 2],
    viewport_size: [f32; 2],
    instances: &[PickInstance],
) -> Vec<ObjectId> {
    if !is_valid_viewport(viewport_size)
        || !view_proj.is_finite()
        || !is_finite_pair(rect_min_px)
        || !is_finite_pair(rect_max_px)
    {
        return Vec::new();
    }
    let [w, h] = viewport_size;

    let min_x = rect_min_px[0].min(rect_max_px[0]);
    let max_x = rect_min_px[0].max(rect_max_px[0]);
    let min_y = rect_min_px[1].min(rect_max_px[1]);
    let max_y = rect_min_px[1].max(rect_max_px[1]);

    let ndc_min = Vec2::new((min_x / w) * 2.0 - 1.0, 1.0 - (max_y / h) * 2.0);
    let ndc_max = Vec2::new((max_x / w) * 2.0 - 1.0, 1.0 - (min_y / h) * 2.0);
    let planes = marquee_frustum_planes(view_proj, ndc_min, ndc_max);

    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    for inst in instances {
        if !inst.pickable {
            continue;
        }
        let SceneOwner::Placed(id) = inst.owner else {
            continue;
        };
        if seen.contains(&id) {
            continue;
        }
        let (bmin, bmax) = inst.world_aabb;
        if !bmin.is_finite()
            || !bmax.is_finite()
            || bmin.x > bmax.x
            || bmin.y > bmax.y
            || bmin.z > bmax.z
        {
            continue;
        }
        if aabb_in_marquee(view_proj, &planes, ndc_min, ndc_max, bmin, bmax) {
            seen.insert(id);
            selected.push(id);
        }
    }
    selected
}

fn fetch_triangle(
    positions: &[[f32; 3]],
    indices: &[u16],
    tri_idx: usize,
) -> Option<(Vec3, Vec3, Vec3)> {
    let base = tri_idx * 3;
    let i0 = *indices.get(base)? as usize;
    let i1 = *indices.get(base + 1)? as usize;
    let i2 = *indices.get(base + 2)? as usize;
    let v0 = Vec3::from_array(*positions.get(i0)?);
    let v1 = Vec3::from_array(*positions.get(i1)?);
    let v2 = Vec3::from_array(*positions.get(i2)?);
    if v0.is_finite() && v1.is_finite() && v2.is_finite() {
        Some((v0, v1, v2))
    } else {
        None
    }
}

fn compute_local_aabb(positions: &[[f32; 3]], indices: &[u16]) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;

    for ti in 0..(indices.len() / 3) {
        if let Some((v0, v1, v2)) = fetch_triangle(positions, indices, ti) {
            min = min.min(v0).min(v1).min(v2);
            max = max.max(v0).max(v1).max(v2);
            any = true;
        }
    }
    if !any {
        for &p in positions {
            let v = Vec3::from_array(p);
            if v.is_finite() {
                min = min.min(v);
                max = max.max(v);
                any = true;
            }
        }
    }
    if any {
        (min, max)
    } else {
        (Vec3::ZERO, Vec3::ZERO)
    }
}

fn intersect_instance(ray: &PickRay, inst: &PickInstance, mesh: &PickMesh) -> Option<PickHit> {
    intersect_instance_impl(ray, inst, mesh, false)
}

fn intersect_instance_impl(
    ray: &PickRay,
    inst: &PickInstance,
    mesh: &PickMesh,
    front_face_only: bool,
) -> Option<PickHit> {
    let local_origin = inst.inv_world.transform_point3(ray.origin);
    let local_dir_raw = inst.inv_world.transform_vector3(ray.dir);
    let dir_scale = local_dir_raw.length();
    if !dir_scale.is_finite() || dir_scale <= 1e-7 {
        return None;
    }

    let local_ray = PickRay {
        origin: local_origin,
        dir: local_dir_raw / dir_scale,
    };
    let cull = if !front_face_only && inst.two_sided {
        TriangleCull::None
    } else if inst.world.determinant() < 0.0 {
        TriangleCull::Front
    } else {
        TriangleCull::Back
    };
    let (t_local, local_normal) = mesh.ray_intersect_culled(&local_ray, cull)?;
    let t_world = t_local / dir_scale;
    if !t_world.is_finite() || t_world < 0.0 {
        return None;
    }

    // Normal matrix = inverse-transpose of the upper-left 3x3 of `world`.
    let raw_world_normal = inst.inv_world.transpose().transform_vector3(local_normal);
    let mut world_normal = raw_world_normal.normalize_or_zero();
    if world_normal.length_squared() < 1e-12 {
        if front_face_only {
            return None;
        }
        world_normal = -ray.dir;
    } else if world_normal.dot(ray.dir) > 0.0 {
        if front_face_only {
            return None;
        }
        world_normal = -world_normal;
    }

    let local_hit = local_ray.point_at(t_local);
    let world_pos = inst.world.transform_point3(local_hit);

    Some(PickHit {
        owner: inst.owner,
        t: t_world,
        world_pos,
        world_normal,
    })
}

fn marquee_frustum_planes(view_proj: Mat4, ndc_min: Vec2, ndc_max: Vec2) -> [Vec4; 7] {
    let r0 = view_proj.row(0);
    let r1 = view_proj.row(1);
    let r2 = view_proj.row(2);
    let r3 = view_proj.row(3);
    [
        r0 - r3 * ndc_min.x, // Left:   x_c >= ndc_min.x * w_c
        r3 * ndc_max.x - r0, // Right:  x_c <= ndc_max.x * w_c
        r1 - r3 * ndc_min.y, // Bottom: y_c >= ndc_min.y * w_c
        r3 * ndc_max.y - r1, // Top:    y_c <= ndc_max.y * w_c
        r3 - r2,             // Near (Reverse-Z): z_c <= w_c
        r2,                  // Far  (Reverse-Z): z_c >= 0
        r3,                  // Front of camera:  w_c > 0
    ]
}

fn is_valid_viewport(size: [f32; 2]) -> bool {
    size[0].is_finite() && size[1].is_finite() && size[0] > 0.0 && size[1] > 0.0
}

fn is_finite_pair(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn aabb_outside_planes(planes: &[Vec4; 7], bmin: Vec3, bmax: Vec3) -> bool {
    for (idx, p) in planes.iter().enumerate() {
        let pv = Vec3::new(
            if p.x >= 0.0 { bmax.x } else { bmin.x },
            if p.y >= 0.0 { bmax.y } else { bmin.y },
            if p.z >= 0.0 { bmax.z } else { bmin.z },
        );
        let dist = p.x * pv.x + p.y * pv.y + p.z * pv.z + p.w;
        let eps = if idx == 6 { 1e-5 } else { 0.0 };
        if dist < eps || !dist.is_finite() {
            return true;
        }
    }
    false
}

fn aabb_in_marquee(
    view_proj: Mat4,
    planes: &[Vec4; 7],
    ndc_min: Vec2,
    ndc_max: Vec2,
    bmin: Vec3,
    bmax: Vec3,
) -> bool {
    if aabb_outside_planes(planes, bmin, bmax) {
        return false;
    }

    // Refine with clip-space AABB edges clipped to Reverse-Z depth bounds to avoid diagonal
    // frustum-corner false positives while still catching boxes straddling the near plane.
    let corners = [
        view_proj * Vec4::new(bmin.x, bmin.y, bmin.z, 1.0),
        view_proj * Vec4::new(bmax.x, bmin.y, bmin.z, 1.0),
        view_proj * Vec4::new(bmin.x, bmax.y, bmin.z, 1.0),
        view_proj * Vec4::new(bmax.x, bmax.y, bmin.z, 1.0),
        view_proj * Vec4::new(bmin.x, bmin.y, bmax.z, 1.0),
        view_proj * Vec4::new(bmax.x, bmin.y, bmax.z, 1.0),
        view_proj * Vec4::new(bmin.x, bmax.y, bmax.z, 1.0),
        view_proj * Vec4::new(bmax.x, bmax.y, bmax.z, 1.0),
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let mut proj_min = Vec2::splat(f32::INFINITY);
    let mut proj_max = Vec2::splat(f32::NEG_INFINITY);
    let mut has_clipped = false;

    for (i, j) in EDGES {
        if let Some((p0, p1)) = clip_edge_reverse_z(corners[i], corners[j]) {
            let s0 = Vec2::new(p0.x / p0.w, p0.y / p0.w);
            let s1 = Vec2::new(p1.x / p1.w, p1.y / p1.w);
            if s0.is_finite() && s1.is_finite() {
                proj_min = proj_min.min(s0).min(s1);
                proj_max = proj_max.max(s0).max(s1);
                has_clipped = true;
            }
        }
    }

    has_clipped
        && proj_max.x >= ndc_min.x
        && proj_min.x <= ndc_max.x
        && proj_max.y >= ndc_min.y
        && proj_min.y <= ndc_max.y
}

fn clip_edge_reverse_z(c0: Vec4, c1: Vec4) -> Option<(Vec4, Vec4)> {
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;

    let half_spaces = [
        (c0.w - c0.z, c1.w - c1.z), // Near: z_c <= w_c
        (c0.z, c1.z),               // Far:  z_c >= 0
        (c0.w - 1e-5, c1.w - 1e-5), // Front: w_c >= 1e-5
    ];
    for (v0, v1) in half_spaces {
        if v0 < 0.0 && v1 < 0.0 {
            return None;
        }
        let dv = v1 - v0;
        if v0 < 0.0 {
            t0 = t0.max(-v0 / dv);
        } else if v1 < 0.0 {
            t1 = t1.min(-v0 / dv);
        }
        if t0 > t1 {
            return None;
        }
    }

    Some((c0.lerp(c1, t0), c0.lerp(c1, t1)))
}
