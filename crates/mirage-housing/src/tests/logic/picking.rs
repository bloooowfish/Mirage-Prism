use std::collections::HashMap;

use glam::{Mat4, Vec3, Vec4};

use crate::editor::picking::{
    BVH_TRIANGLE_THRESHOLD, FastRay, OCCLUSION_DEPTH_EPS, PickHit, PickInstance, PickMesh, PickRay,
    marquee_select, pick_sorted, pick_viewport_sorted, ray_aabb, ray_triangle, surface_raycast,
};
use crate::housing_scene::ids::{FixtureSlot, ObjectId, SceneOwner};
use crate::scene::camera::Camera;

fn obj(id: u64) -> ObjectId {
    ObjectId::new(id).expect("non-zero test ObjectId")
}

fn quad_mesh_z0(half_w: f32, half_h: f32) -> PickMesh {
    PickMesh::new(
        vec![
            [-half_w, -half_h, 0.0],
            [half_w, -half_h, 0.0],
            [half_w, half_h, 0.0],
            [-half_w, half_h, 0.0],
        ],
        vec![0, 1, 2, 0, 2, 3],
    )
}

fn quad_mesh_y0(half_x: f32, half_z: f32) -> PickMesh {
    PickMesh::new(
        vec![
            [-half_x, 0.0, -half_z],
            [half_x, 0.0, -half_z],
            [half_x, 0.0, half_z],
            [-half_x, 0.0, half_z],
        ],
        vec![0, 2, 1, 0, 3, 2],
    )
}

fn world_aabb_for(world: Mat4, local_aabb: (Vec3, Vec3)) -> (Vec3, Vec3) {
    let (lmin, lmax) = local_aabb;
    let mut wmin = Vec3::splat(f32::INFINITY);
    let mut wmax = Vec3::splat(f32::NEG_INFINITY);
    for dx in [lmin.x, lmax.x] {
        for dy in [lmin.y, lmax.y] {
            for dz in [lmin.z, lmax.z] {
                let p = world.transform_point3(Vec3::new(dx, dy, dz));
                wmin = wmin.min(p);
                wmax = wmax.max(p);
            }
        }
    }
    (wmin, wmax)
}

fn make_instance(
    owner: SceneOwner,
    world: Mat4,
    mesh_id: u32,
    mesh: &PickMesh,
    pickable: bool,
) -> PickInstance {
    PickInstance {
        owner,
        world,
        inv_world: world.inverse(),
        world_aabb: world_aabb_for(world, mesh.local_aabb),
        mesh_id,
        pickable,
        two_sided: true,
        occludes_placed: false,
    }
}

fn make_grid_mesh(cells_x: u16, cells_y: u16) -> PickMesh {
    let cols = cells_x + 1;
    let mut positions = Vec::with_capacity((cols as usize) * ((cells_y + 1) as usize));
    for iy in 0..=cells_y {
        for ix in 0..=cells_x {
            let u = ix as f32 / cells_x as f32;
            let v = iy as f32 / cells_y as f32;
            let x = (u - 0.5) * 4.0;
            let y = (v - 0.5) * 4.0;
            let z = (x * 1.3).sin() * 0.25 + (y * 0.9).cos() * 0.15;
            positions.push([x, y, z]);
        }
    }
    let mut indices = Vec::with_capacity((cells_x as usize) * (cells_y as usize) * 6);
    for iy in 0..cells_y {
        for ix in 0..cells_x {
            let i00 = iy * cols + ix;
            let i10 = i00 + 1;
            let i01 = (iy + 1) * cols + ix;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }
    PickMesh::new(positions, indices)
}

fn brute_force_mesh_hit(mesh: &PickMesh, ray: &PickRay) -> Option<(f32, Vec3)> {
    let mut best: Option<(f32, Vec3)> = None;
    for tri in mesh.indices.chunks_exact(3) {
        let v0 = Vec3::from_array(mesh.positions[tri[0] as usize]);
        let v1 = Vec3::from_array(mesh.positions[tri[1] as usize]);
        let v2 = Vec3::from_array(mesh.positions[tri[2] as usize]);
        if let Some((t, n)) = ray_triangle(ray, v0, v1, v2)
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, n));
        }
    }
    best
}

#[test]
fn pick_ray_from_screen_px_matches_real_camera_reverse_z_finite_and_infinite() {
    let viewport = [1920.0f32, 1080.0];
    let aspect = viewport[0] / viewport[1];
    let cam = Camera::look_at(Vec3::new(2.5, 3.2, 8.0), Vec3::new(-1.0, 1.4, -3.5));
    let view = cam.view_matrix();
    let proj_finite = cam.projection_matrix(aspect);
    let vp_finite = proj_finite * view;

    // Center pixel must produce a ray starting on the near plane pointing straight along forward().
    let center_ray = PickRay::from_screen_px(
        vp_finite.inverse(),
        [viewport[0] * 0.5, viewport[1] * 0.5],
        viewport,
    )
    .expect("valid center pick ray");
    let expected_origin = cam.pos + cam.forward() * cam.near;
    assert!((center_ray.dir - cam.forward()).length() < 1e-5);
    assert!((center_ray.origin - expected_origin).length() < 1e-4);

    // Off-center world point projected to screen must lie directly on the unprojected PickRay.
    let target = Vec3::new(1.8, 2.9, -1.2);
    let clip = vp_finite * target.extend(1.0);
    assert!(clip.w > 0.0);
    let ndc = clip.truncate() / clip.w;
    let px = [
        (ndc.x + 1.0) * 0.5 * viewport[0],
        (1.0 - ndc.y) * 0.5 * viewport[1],
    ];
    let ray = PickRay::from_screen_px(vp_finite.inverse(), px, viewport)
        .expect("valid off-center pick ray");
    let expected_dir = (target - cam.pos).normalize();
    assert!((ray.dir - expected_dir).length() < 1e-4);
    let dist = (target - ray.origin).dot(ray.dir);
    assert!(dist > 0.0);
    assert!((ray.point_at(dist) - target).length() < 1e-3);

    // Infinite Reverse-Z projection (-near -> 1.0, -inf -> 0.0) must work identically.
    let f = 1.0 / (cam.fov_y_rad * 0.5).tan();
    let proj_inf = Mat4::from_cols(
        Vec4::new(f / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 0.0, -1.0),
        Vec4::new(0.0, 0.0, cam.near, 0.0),
    );
    let vp_inf = proj_inf * view;
    let inf_ray =
        PickRay::from_screen_px(vp_inf.inverse(), px, viewport).expect("infinite reverse-z ray");
    assert!((inf_ray.dir - ray.dir).length() < 1e-4);
    assert!((inf_ray.origin - ray.origin).length() < 1e-4);

    // Invalid viewport / non-finite inputs / singular matrix return None.
    assert!(PickRay::from_screen_px(vp_finite.inverse(), px, [0.0, 1080.0]).is_none());
    assert!(PickRay::from_screen_px(vp_finite.inverse(), [f32::NAN, 10.0], viewport).is_none());
    assert!(PickRay::from_screen_px(Mat4::ZERO, px, viewport).is_none());
}

#[test]
fn ray_aabb_and_ray_triangle_cover_edges_inside_and_two_sided_normals() {
    let bmin = Vec3::new(-1.0, -1.0, -1.0);
    let bmax = Vec3::new(1.0, 1.0, 1.0);

    // Front hit, miss, behind-ray, inside-box, parallel-inside, parallel-outside, flat rug, invalid.
    let front = PickRay {
        origin: Vec3::new(0.0, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    assert!((ray_aabb(&front, bmin, bmax).expect("front hit") - 4.0).abs() < 1e-6);

    let miss = PickRay {
        origin: Vec3::new(2.5, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    assert!(ray_aabb(&miss, bmin, bmax).is_none());

    let behind = PickRay {
        origin: Vec3::new(0.0, 0.0, -5.0),
        dir: -Vec3::Z,
    };
    assert!(ray_aabb(&behind, bmin, bmax).is_none());

    let inside = PickRay {
        origin: Vec3::new(0.2, -0.3, 0.4),
        dir: Vec3::X,
    };
    assert_eq!(ray_aabb(&inside, bmin, bmax), Some(0.0));

    let flat_min = Vec3::new(-2.0, 0.0, -2.0);
    let flat_max = Vec3::new(2.0, 0.0, 2.0);
    let down = PickRay {
        origin: Vec3::new(0.5, 3.0, -0.5),
        dir: -Vec3::Y,
    };
    assert!((ray_aabb(&down, flat_min, flat_max).expect("flat hit") - 3.0).abs() < 1e-6);
    assert!(ray_aabb(&front, bmax, bmin).is_none());
    let nan_x = PickRay {
        origin: Vec3::new(f32::NAN, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    assert!(ray_aabb(&nan_x, bmin, bmax).is_none());

    // Two-sided triangle hit from both +Z and -Z flips normal toward ray origin.
    let v0 = Vec3::new(-1.0, -1.0, 0.0);
    let v1 = Vec3::new(1.0, -1.0, 0.0);
    let v2 = Vec3::new(0.0, 1.0, 0.0);
    let (tf, nf) = ray_triangle(&front, v0, v1, v2).expect("front tri hit");
    assert!((tf - 5.0).abs() < 1e-6);
    assert!((nf - Vec3::Z).length() < 1e-6);

    let back = PickRay {
        origin: Vec3::new(0.0, 0.0, -5.0),
        dir: Vec3::Z,
    };
    let (tb, nb) = ray_triangle(&back, v0, v1, v2).expect("back tri hit");
    assert!((tb - 5.0).abs() < 1e-6);
    assert!((nb + Vec3::Z).length() < 1e-6);

    // Shared edge, miss, parallel, degenerate triangle.
    let edge_ray = PickRay {
        origin: Vec3::new(0.0, -1.0, 3.0),
        dir: -Vec3::Z,
    };
    assert!(ray_triangle(&edge_ray, v0, v1, v2).is_some());
    assert!(ray_triangle(&miss, v0, v1, v2).is_none());
    let parallel = PickRay {
        origin: Vec3::new(0.0, 0.0, 1.0),
        dir: Vec3::X,
    };
    assert!(ray_triangle(&parallel, v0, v1, v2).is_none());
    assert!(ray_triangle(&front, v0, v0, v2).is_none());
}

#[test]
fn flat_bvh_above_threshold_matches_brute_force_parity() {
    let small = make_grid_mesh(10, 10);
    assert_eq!(small.indices.len() / 3, 200);
    assert!(small.indices.len() / 3 <= BVH_TRIANGLE_THRESHOLD);
    assert!(small.bvh.is_none());

    let large = make_grid_mesh(16, 16);
    assert_eq!(large.indices.len() / 3, 512);
    assert!(large.indices.len() / 3 > BVH_TRIANGLE_THRESHOLD);
    let bvh = large.bvh.as_ref().expect("BVH built above 256 tris");
    assert_eq!(bvh.triangle_count(), 512);
    assert!(bvh.node_count() > 1);
    assert!(large.approx_bytes() > bvh.approx_bytes());

    let mut hit_count = 0usize;
    let mut miss_count = 0usize;
    for iy in -5..=5 {
        for ix in -5..=5 {
            let x = ix as f32 * 0.45;
            let y = iy as f32 * 0.45;
            for (origin, target) in [
                (Vec3::new(x, y, 5.0), Vec3::new(x * 0.85, y * 0.85, 0.0)),
                (Vec3::new(x, y, -5.0), Vec3::new(x * 0.9, y * 0.9, 0.0)),
            ] {
                let ray = PickRay {
                    origin,
                    dir: (target - origin).normalize(),
                };
                let bvh_hit = large.ray_intersect(&ray);
                let ref_hit = brute_force_mesh_hit(&large, &ray);
                match (bvh_hit, ref_hit) {
                    (Some((tb, nb)), Some((tr, nr))) => {
                        hit_count += 1;
                        assert!(
                            (tb - tr).abs() < 1e-5,
                            "BVH t mismatch: bvh={tb} brute={tr} ray={ray:?}"
                        );
                        assert!(nb.dot(nr) > 0.9999, "BVH normal mismatch: {nb:?} vs {nr:?}");
                    }
                    (None, None) => miss_count += 1,
                    (b, r) => panic!("BVH hit parity mismatch: bvh={b:?} brute={r:?}"),
                }
            }
        }
    }
    assert!(hit_count > 100 && miss_count > 20);
}

#[test]
fn pick_sorted_orders_overlapping_glass_and_deduplicates_owner() {
    let mut meshes = HashMap::new();
    let pane = quad_mesh_z0(1.0, 1.0);
    meshes.insert(1, pane.clone());

    let glass_id = obj(10);
    let table_id = obj(20);
    let buried_id = obj(30);
    let hidden_id = obj(40);

    let instances = vec![
        // Non-pickable object closest to camera must be ignored.
        make_instance(
            SceneOwner::Placed(hidden_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 4.0)),
            1,
            &pane,
            false,
        ),
        // Buried item farthest back.
        make_instance(
            SceneOwner::Placed(buried_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, -2.0)),
            1,
            &pane,
            true,
        ),
        // Multi-submesh owner: back submesh first, front submesh second -> deduplicate to closest.
        make_instance(
            SceneOwner::Placed(table_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            1,
            &pane,
            true,
        ),
        make_instance(
            SceneOwner::Placed(table_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.8)),
            1,
            &pane,
            true,
        ),
        // Transparent glass sheet in front.
        make_instance(
            SceneOwner::Placed(glass_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 2.5)),
            1,
            &pane,
            true,
        ),
    ];

    let ray = PickRay {
        origin: Vec3::new(0.1, -0.1, 6.0),
        dir: -Vec3::Z,
    };
    let hits: Vec<PickHit> = pick_sorted(&ray, &instances, &meshes);
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].owner, SceneOwner::Placed(glass_id));
    assert_eq!(hits[1].owner, SceneOwner::Placed(table_id));
    assert_eq!(hits[2].owner, SceneOwner::Placed(buried_id));
    assert!((hits[0].t - 3.5).abs() < 1e-5);
    assert!((hits[1].t - 5.2).abs() < 1e-5);
    assert!((hits[2].t - 8.0).abs() < 1e-5);
    assert!((hits[1].world_pos - Vec3::new(0.1, -0.1, 0.8)).length() < 1e-5);
}

#[test]
fn surface_raycast_applies_exclusions_and_non_uniform_scale_normal() {
    let mut meshes = HashMap::new();
    let floor = quad_mesh_y0(5.0, 5.0);
    // Sloped triangle in local space with local normal (1, 1, 0).normalize().
    let ramp = PickMesh::new(
        vec![[-1.0, 1.0, -1.0], [1.0, -1.0, -1.0], [0.0, 0.0, 2.0]],
        vec![0, 1, 2],
    );
    meshes.insert(1, floor.clone());
    meshes.insert(2, ramp.clone());

    let table_id = obj(1);
    let ghost_id = obj(2);
    let ramp_id = obj(3);

    let instances = vec![
        make_instance(SceneOwner::Shell, Mat4::IDENTITY, 1, &floor, true),
        make_instance(
            SceneOwner::Placed(table_id),
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            1,
            &floor,
            true,
        ),
        make_instance(
            SceneOwner::Placed(ghost_id),
            Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)),
            1,
            &floor,
            true,
        ),
        make_instance(
            SceneOwner::Placed(ramp_id),
            Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0))
                * Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0)),
            2,
            &ramp,
            true,
        ),
    ];

    let down_ray = PickRay {
        origin: Vec3::new(0.0, 5.0, 0.0),
        dir: -Vec3::Y,
    };
    let on_table = surface_raycast(
        &down_ray,
        &instances,
        &meshes,
        &[SceneOwner::Placed(ghost_id)],
    )
    .expect("hit table");
    assert_eq!(on_table.owner, SceneOwner::Placed(table_id));
    assert!((on_table.world_pos.y - 1.0).abs() < 1e-5);
    assert!((on_table.world_normal - Vec3::Y).length() < 1e-5);

    let on_floor = surface_raycast(
        &down_ray,
        &instances,
        &meshes,
        &[SceneOwner::Placed(ghost_id), SceneOwner::Placed(table_id)],
    )
    .expect("hit shell floor");
    assert_eq!(on_floor.owner, SceneOwner::Shell);
    assert!((on_floor.world_pos.y - 0.0).abs() < 1e-5);

    // Non-uniform X=2 scale stretches local slope (1, 1, 0) to world normal (0.5, 1, 0).normalize().
    let ramp_ray = PickRay {
        origin: Vec3::new(10.0, 4.0, 0.0),
        dir: -Vec3::Y,
    };
    let on_ramp = surface_raycast(&ramp_ray, &instances, &meshes, &[]).expect("hit scaled ramp");
    let expected_n = Vec3::new(0.5, 1.0, 0.0).normalize();
    assert_eq!(on_ramp.owner, SceneOwner::Placed(ramp_id));
    assert!((on_ramp.t - 4.0).abs() < 1e-5);
    assert!((on_ramp.world_normal - expected_n).length() < 1e-5);
}

#[test]
fn marquee_select_handles_inside_outside_occluded_behind_and_spanning() {
    let viewport = [1280.0f32, 720.0];
    let cam = Camera::look_at(Vec3::new(0.0, 1.5, 10.0), Vec3::new(0.0, 1.5, 0.0));
    let vp = cam.projection_matrix(viewport[0] / viewport[1]) * cam.view_matrix();

    let box_mesh = PickMesh::new(vec![[-0.4, -0.4, -0.4], [0.4, 0.4, 0.4]], vec![]);
    let inside_id = obj(1);
    let occluded_id = obj(2);
    let outside_id = obj(3);
    let behind_id = obj(4);
    let hidden_id = obj(5);
    let spanning_id = obj(6);

    let instances = vec![
        make_instance(
            SceneOwner::Shell,
            Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)),
            1,
            &box_mesh,
            true,
        ),
        make_instance(
            SceneOwner::Fixture(FixtureSlot::GroundWalls),
            Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)),
            1,
            &box_mesh,
            true,
        ),
        make_instance(
            SceneOwner::Placed(inside_id),
            Mat4::from_translation(Vec3::new(0.0, 1.5, 2.0)),
            1,
            &box_mesh,
            true,
        ),
        // Duplicate submesh for inside_id must not produce duplicate ObjectId.
        make_instance(
            SceneOwner::Placed(inside_id),
            Mat4::from_translation(Vec3::new(0.2, 1.5, 2.0)),
            1,
            &box_mesh,
            true,
        ),
        // Strictly behind inside_id along camera view ray (occluded, still selected!).
        make_instance(
            SceneOwner::Placed(occluded_id),
            Mat4::from_translation(Vec3::new(0.0, 1.5, -4.0)),
            1,
            &box_mesh,
            true,
        ),
        // Far to the right outside marquee box.
        make_instance(
            SceneOwner::Placed(outside_id),
            Mat4::from_translation(Vec3::new(8.0, 1.5, 0.0)),
            1,
            &box_mesh,
            true,
        ),
        // Behind the camera at z = +16.0.
        make_instance(
            SceneOwner::Placed(behind_id),
            Mat4::from_translation(Vec3::new(0.0, 1.5, 16.0)),
            1,
            &box_mesh,
            true,
        ),
        // Hidden item at center.
        make_instance(
            SceneOwner::Placed(hidden_id),
            Mat4::from_translation(Vec3::new(0.0, 1.5, 1.0)),
            1,
            &box_mesh,
            false,
        ),
        // Long horizontal bar whose corners sit outside the marquee while its body crosses it.
        PickInstance {
            owner: SceneOwner::Placed(spanning_id),
            world: Mat4::IDENTITY,
            inv_world: Mat4::IDENTITY,
            world_aabb: (Vec3::new(-12.0, 1.4, -1.0), Vec3::new(12.0, 1.6, -0.8)),
            mesh_id: 1,
            pickable: true,
            two_sided: true,
            occludes_placed: false,
        },
    ];

    let rect_min = [540.0, 260.0];
    let rect_max = [740.0, 460.0];
    let selected = marquee_select(vp, rect_min, rect_max, viewport, &instances);
    assert_eq!(selected, vec![inside_id, occluded_id, spanning_id]);

    // Reversed drag corners (bottom-right to top-left) produce the exact same selection.
    let reversed = marquee_select(vp, rect_max, rect_min, viewport, &instances);
    assert_eq!(reversed, selected);
}

#[test]
fn coplanar_placed_hits_cycle_by_id_after_nearer_hits() {
    let mesh = quad_mesh_z0(1.0, 1.0);
    let mut instances: Vec<_> = [7, 3, 5, 1, 4, 2, 6, 5]
        .into_iter()
        .map(|id| make_instance(SceneOwner::Placed(obj(id)), Mat4::IDENTITY, 1, &mesh, true))
        .collect();
    instances.push(make_instance(
        SceneOwner::Placed(obj(10)),
        Mat4::from_translation(Vec3::Z),
        1,
        &mesh,
        true,
    ));
    let meshes = HashMap::from([(1, mesh)]);
    let ray = PickRay {
        origin: Vec3::Z * 4.0,
        dir: -Vec3::Z,
    };
    let expected = [10, 1, 2, 3, 4, 5, 6, 7].map(|id| SceneOwner::Placed(obj(id)));
    for _ in 0..instances.len() {
        let pick = pick_viewport_sorted(&ray, &instances, &meshes);
        let actual: Vec<_> = pick.placed_hits.iter().map(|hit| hit.owner).collect();
        assert_eq!(actual, expected);
        instances.rotate_left(1);
    }
}

#[test]
fn pick_viewport_sorted_occludes_placed_behind_opaque_floor() {
    let mut meshes = HashMap::new();
    // CCW when viewed from +Y (normal +Y).
    let floor_mesh = quad_mesh_y0(5.0, 5.0);
    meshes.insert(1, floor_mesh.clone());

    let above_id = obj(10);
    let coplanar_rug_id = obj(11);
    let buried_id = obj(12);
    let floor_owner = SceneOwner::Fixture(FixtureSlot::GroundFloor);

    let mut instances = vec![
        PickInstance {
            occludes_placed: true,
            two_sided: false,
            ..make_instance(floor_owner, Mat4::IDENTITY, 1, &floor_mesh, true)
        },
        // Furniture buried strictly below the opaque floor.
        make_instance(
            SceneOwner::Placed(buried_id),
            Mat4::from_translation(Vec3::new(0.0, -2.0, 0.0)),
            1,
            &floor_mesh,
            true,
        ),
        // Coplanar rug resting flush on the floor within OCCLUSION_DEPTH_EPS.
        make_instance(
            SceneOwner::Placed(coplanar_rug_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            1,
            &floor_mesh,
            true,
        ),
        // Furniture sitting above the floor.
        make_instance(
            SceneOwner::Placed(above_id),
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            1,
            &floor_mesh,
            true,
        ),
    ];

    let down_ray = PickRay {
        origin: Vec3::new(0.2, 4.0, 0.3),
        dir: -Vec3::Y,
    };
    let res = pick_viewport_sorted(&down_ray, &instances, &meshes);
    assert_eq!(res.first_shell_hit.map(|h| h.owner), Some(floor_owner));
    let ids: Vec<ObjectId> = res
        .placed_hits
        .iter()
        .filter_map(|h| match h.owner {
            SceneOwner::Placed(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec![above_id, coplanar_rug_id]);
    assert!(
        res.placed_hits
            .iter()
            .all(|h| h.t <= 4.0 + OCCLUSION_DEPTH_EPS),
        "buried item underneath opaque floor must be occluded"
    );

    // Only buried_id remains under the floor -> placed_hits empty, floor hit returned.
    instances.retain(|i| {
        i.owner != SceneOwner::Placed(above_id) && i.owner != SceneOwner::Placed(coplanar_rug_id)
    });
    let floor_only = pick_viewport_sorted(&down_ray, &instances, &meshes);
    assert!(floor_only.placed_hits.is_empty());
    assert_eq!(
        floor_only.first_shell_hit.map(|h| h.owner),
        Some(floor_owner)
    );
}

#[test]
fn pick_viewport_sorted_respects_wall_culling_mirroring_and_transparency() {
    let mut meshes = HashMap::new();
    // CCW when viewed from +Z (normal +Z).
    let wall_mesh = quad_mesh_z0(5.0, 5.0);
    meshes.insert(2, wall_mesh.clone());

    let room_item = obj(20);
    let buried_id = obj(21);
    let wall_owner = SceneOwner::Fixture(FixtureSlot::GroundWalls);

    // Single-sided back-facing wall in front of furniture inside the room must NOT occlude it,
    // and transparent glass in front of the floor must NOT occlude furniture or hide the wall.
    let mixed_instances = vec![
        PickInstance {
            occludes_placed: false,
            two_sided: true,
            ..make_instance(
                SceneOwner::Shell,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0)),
                2,
                &wall_mesh,
                true,
            )
        },
        // Single-sided wall at z = 2.0 facing +Z; camera at z = 5.0 looking -Z hits its FRONT
        // face -> occludes item at z = 0.0.
        PickInstance {
            occludes_placed: true,
            two_sided: false,
            ..make_instance(
                wall_owner,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0)),
                2,
                &wall_mesh,
                true,
            )
        },
        // Back-facing single-sided wall at z = 4.0 (rotated 180 deg around Y so normal is -Z);
        // camera at z = 5.0 looking -Z hits its BACK face -> culled!
        PickInstance {
            occludes_placed: true,
            two_sided: false,
            ..make_instance(
                SceneOwner::Shell,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 4.0))
                    * Mat4::from_rotation_y(std::f32::consts::PI),
                2,
                &wall_mesh,
                true,
            )
        },
        // Furniture between transparent pane (z=3) and front-facing wall (z=2), behind back-facing wall (z=4).
        make_instance(
            SceneOwner::Placed(room_item),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 2.5)),
            2,
            &wall_mesh,
            true,
        ),
        // Furniture behind the front-facing opaque wall (z=2).
        make_instance(
            SceneOwner::Placed(buried_id),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            2,
            &wall_mesh,
            true,
        ),
    ];
    let cam_ray = PickRay {
        origin: Vec3::new(0.0, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    let room_res = pick_viewport_sorted(&cam_ray, &mixed_instances, &meshes);
    assert_eq!(room_res.placed_hits.len(), 1);
    assert_eq!(room_res.placed_hits[0].owner, SceneOwner::Placed(room_item));

    // Mirrored transform (negative determinant) flips front/back culling.
    let mirrored_wall = vec![
        PickInstance {
            occludes_placed: true,
            two_sided: false,
            ..make_instance(
                wall_owner,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0))
                    * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
                2,
                &wall_mesh,
                true,
            )
        },
        make_instance(
            SceneOwner::Placed(room_item),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0)),
            2,
            &wall_mesh,
            true,
        ),
    ];
    // Original +Z normal becomes CW (back-facing from +Z) under -1 X mirror -> culled, so room_item is picked!
    let mirrored_res = pick_viewport_sorted(&cam_ray, &mirrored_wall, &meshes);
    assert_eq!(mirrored_res.placed_hits.len(), 1);
    assert_eq!(
        mirrored_res.placed_hits[0].owner,
        SceneOwner::Placed(room_item)
    );
}

#[test]
fn quick_no_assets_fastray_and_pick_viewport_sorted_match_brute_force() {
    use std::collections::BTreeMap;

    let mesh = quad_mesh_z0(2.0, 2.0);
    let mut meshes = HashMap::new();
    meshes.insert(1, mesh.clone());

    // FastRay parity across axis-aligned zero-dir (inside and outside) and oblique rays.
    let min = Vec3::new(-1.0, -1.0, -1.0);
    let max = Vec3::new(1.0, 1.0, 1.0);
    let test_rays = [
        PickRay {
            origin: Vec3::new(0.0, 0.0, 0.0),
            dir: Vec3::new(0.0, 0.0, -1.0),
        },
        PickRay {
            origin: Vec3::new(2.0, 0.0, 0.0),
            dir: Vec3::new(0.0, 0.0, -1.0),
        },
        PickRay {
            origin: Vec3::new(0.25, -0.5, 4.0),
            dir: Vec3::new(-0.2, 0.3, -1.0).normalize(),
        },
    ];
    for ray in &test_rays {
        let fast = FastRay::from_ray(ray).expect("valid ray");
        assert_eq!(fast.ray_aabb(min, max), ray_aabb(ray, min, max));
    }

    // Compare front-to-back early-out `pick_viewport_sorted` against exhaustive unordered evaluation.
    let instances = vec![
        PickInstance {
            occludes_placed: true,
            ..make_instance(
                SceneOwner::Placed(obj(10)),
                Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0)),
                1,
                &mesh,
                true,
            )
        },
        PickInstance {
            occludes_placed: false,
            two_sided: true,
            ..make_instance(
                SceneOwner::Shell,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 4.0)),
                1,
                &mesh,
                true,
            )
        },
        PickInstance {
            occludes_placed: true,
            two_sided: true,
            ..make_instance(
                SceneOwner::Shell,
                Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0)),
                1,
                &mesh,
                true,
            )
        },
        // Multi-submesh & coplanar placed items at z=3.0 and z=3.0 (in front of occluder z=2.0).
        make_instance(
            SceneOwner::Placed(obj(2)),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0)),
            1,
            &mesh,
            true,
        ),
        make_instance(
            SceneOwner::Placed(obj(1)),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0)),
            1,
            &mesh,
            true,
        ),
        make_instance(
            SceneOwner::Placed(obj(1)),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 3.5)),
            1,
            &mesh,
            true,
        ),
    ];

    let ray = PickRay {
        origin: Vec3::new(0.0, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    let fast_res = pick_viewport_sorted(&ray, &instances, &meshes);

    // Exhaustive reference over pickable instances without AABB-t sorting or early-out.
    let mut ref_placed: BTreeMap<ObjectId, PickHit> = BTreeMap::new();
    let mut ref_shell: Option<PickHit> = None;
    let mut ref_occ = f32::INFINITY;
    for inst in &instances {
        if !inst.pickable {
            continue;
        }
        if let Some(hit) = crate::scene::picking::intersect_mesh_instance(
            &ray,
            inst.world,
            inst.inv_world,
            inst.two_sided,
            &meshes[&inst.mesh_id],
            false,
        ) {
            let ph = PickHit {
                owner: inst.owner,
                t: hit.t,
                world_pos: hit.world_pos,
                world_normal: hit.world_normal,
            };
            if inst.occludes_placed && ph.t < ref_occ {
                ref_occ = ph.t;
            }
            match inst.owner {
                SceneOwner::Placed(id) => {
                    ref_placed
                        .entry(id)
                        .and_modify(|p| {
                            if ph.t < p.t {
                                *p = ph;
                            }
                        })
                        .or_insert(ph);
                }
                SceneOwner::Shell | SceneOwner::Fixture(_) => {
                    if ref_shell.is_none_or(|p| ph.t < p.t) {
                        ref_shell = Some(ph);
                    }
                }
            }
        }
    }
    let mut expected_placed: Vec<PickHit> = ref_placed
        .into_values()
        .filter(|h| h.t <= ref_occ + OCCLUSION_DEPTH_EPS)
        .collect();
    expected_placed.sort_by(|a, b| a.t.total_cmp(&b.t));

    assert_eq!(fast_res.placed_hits, expected_placed);
    assert_eq!(fast_res.first_shell_hit, ref_shell);
}
