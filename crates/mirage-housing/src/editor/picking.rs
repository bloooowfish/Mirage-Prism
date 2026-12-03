use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{Mat4, Vec3};

use crate::housing_scene::ids::{ObjectId, SceneOwner};
pub use crate::scene::picking::{
    BVH_TRIANGLE_THRESHOLD, FastRay, FlatBvh, OCCLUSION_DEPTH_EPS, PickMesh, PickRay, TriangleCull,
    ray_aabb, ray_triangle, ray_triangle_culled,
};
use crate::scene::picking::{MarqueeFrustum, intersect_mesh_instance};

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

/// Viewport CPU raycast returning unoccluded `Placed` hits (closest-first) and the closest
/// `Shell`/`Fixture` hit, dropping placed items strictly behind opaque occluding surfaces.
pub fn pick_viewport_sorted(
    ray: &PickRay,
    instances: &[PickInstance],
    meshes: &HashMap<u32, PickMesh>,
) -> ViewportPickResult {
    let Some(fast) = FastRay::from_ray(ray) else {
        return ViewportPickResult::default();
    };
    let mut candidates: Vec<(f32, usize)> = Vec::with_capacity(instances.len().min(64));
    for (idx, inst) in instances.iter().enumerate() {
        if !inst.pickable {
            continue;
        }
        if let Some(aabb_t) = fast.ray_aabb(inst.world_aabb.0, inst.world_aabb.1) {
            candidates.push((aabb_t, idx));
        }
    }
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));

    let mut per_placed: BTreeMap<ObjectId, PickHit> = BTreeMap::new();
    let mut first_shell_hit: Option<PickHit> = None;
    let mut nearest_occluder_t = f32::INFINITY;

    for (aabb_t, idx) in candidates {
        let inst = &instances[idx];
        let max_t = nearest_occluder_t + OCCLUSION_DEPTH_EPS;
        if aabb_t > max_t {
            if first_shell_hit.is_some_and(|h| aabb_t >= h.t) {
                break;
            }
            if !inst.occludes_placed && matches!(inst.owner, SceneOwner::Placed(_)) {
                continue;
            }
        }
        if !inst.occludes_placed || aabb_t >= nearest_occluder_t {
            match inst.owner {
                SceneOwner::Placed(id) => {
                    if per_placed.get(&id).is_some_and(|prev| aabb_t >= prev.t) {
                        continue;
                    }
                }
                SceneOwner::Shell | SceneOwner::Fixture(_) => {
                    if first_shell_hit.is_some_and(|prev| aabb_t >= prev.t) {
                        continue;
                    }
                }
            }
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
    let fast = FastRay::from_ray(ray)?;
    let mut candidates: Vec<(f32, &PickInstance)> = Vec::new();
    for inst in instances {
        if !inst.pickable || exclude_owners.contains(&inst.owner) {
            continue;
        }
        if let Some(aabb_t) = fast.ray_aabb(inst.world_aabb.0, inst.world_aabb.1) {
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
    let Some(frustum) =
        MarqueeFrustum::from_screen_rect(view_proj, rect_min_px, rect_max_px, viewport_size)
    else {
        return Vec::new();
    };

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
        if frustum.intersects_aabb(bmin, bmax) {
            seen.insert(id);
            selected.push(id);
        }
    }
    selected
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
    let hit = intersect_mesh_instance(
        ray,
        inst.world,
        inst.inv_world,
        inst.two_sided,
        mesh,
        front_face_only,
    )?;
    Some(PickHit {
        owner: inst.owner,
        t: hit.t,
        world_pos: hit.world_pos,
        world_normal: hit.world_normal,
    })
}
