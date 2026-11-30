use glam::{Mat4, Vec3};

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbTriangle,
};
use crate::catalog::types::PlacementCategory;
use crate::editor::shell_collision::{
    DEFAULT_ITEM_COLLISION_RADIUS, ShellCollisionCheckInput, ShellCollisionReason,
    ShellCollisionStatus, check_shell_fixture_collision, compute_item_collision_radius,
    plan_design_shell_snap, resolve_forced_shell_snap,
};
use crate::housing_scene::ids::{HouseSize, SceneOwner, ZoneScope};
use crate::scene::collision::ShellCollisionData;

fn tri(v0: Vec3, v1: Vec3, v2: Vec3, material: u64) -> PcbTriangle {
    PcbTriangle {
        v0,
        v1,
        v2,
        normal: (v1 - v0).cross(v2 - v0).normalize_or_zero(),
        material,
    }
}

fn quad(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, material: u64) -> [PcbTriangle; 2] {
    [tri(p0, p1, p2, material), tri(p0, p2, p3, material)]
}

fn build_interior_room_with_void_and_cutout() -> ShellCollisionData {
    let mut tris = Vec::new();
    // Main floor at y = 0 covering [-5, 5] x [-5, 5], carrying both FLOOR and OBSTACLE flags
    // just like real retail .pcb floors (0x17005).
    tris.extend(quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
        PCB_MAT_FLOOR | PCB_MAT_OBSTACLE,
    ));
    // Basement floor at y = -4.0 and basement ceiling at y = -0.5 facing downward (-Y).
    tris.extend(quad(
        Vec3::new(-5.0, -4.0, -5.0),
        Vec3::new(-5.0, -4.0, 5.0),
        Vec3::new(5.0, -4.0, 5.0),
        Vec3::new(5.0, -4.0, -5.0),
        PCB_MAT_FLOOR | PCB_MAT_OBSTACLE,
    ));
    tris.extend(quad(
        Vec3::new(-5.0, -0.5, -5.0),
        Vec3::new(5.0, -0.5, -5.0),
        Vec3::new(5.0, -0.5, 5.0),
        Vec3::new(-5.0, -0.5, 5.0),
        PCB_MAT_OBSTACLE,
    ));
    // North wall at z = -5 facing +Z (inward).
    tris.extend(quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(5.0, 0.0, -5.0),
        Vec3::new(5.0, 4.0, -5.0),
        Vec3::new(-5.0, 4.0, -5.0),
        PCB_MAT_WALL | PCB_MAT_OBSTACLE,
    ));
    // East wall at x = 5 facing -X (inward).
    tris.extend(quad(
        Vec3::new(5.0, 0.0, -5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 4.0, 5.0),
        Vec3::new(5.0, 4.0, -5.0),
        PCB_MAT_WALL | PCB_MAT_OBSTACLE,
    ));
    // West wall stepped inward at x = -2 for z in [-5, 0] facing +X (L-cutout test).
    tris.extend(quad(
        Vec3::new(-2.0, 0.0, 0.0),
        Vec3::new(-2.0, 0.0, -5.0),
        Vec3::new(-2.0, 4.0, -5.0),
        Vec3::new(-2.0, 4.0, 0.0),
        PCB_MAT_WALL | PCB_MAT_OBSTACLE,
    ));
    ShellCollisionData::from_world_triangles(
        tris,
        Vec3::new(-5.0, -4.0, -5.0),
        Vec3::new(5.0, 4.0, 5.0),
    )
}

fn build_exterior_yard_with_house_box() -> ShellCollisionData {
    let mut out = ShellCollisionData::default();
    // Yard floor covering [-12, 12] x [-12, 12] at y = 0.
    let floor_tris = quad(
        Vec3::new(-12.0, 0.0, -12.0),
        Vec3::new(-12.0, 0.0, 12.0),
        Vec3::new(12.0, 0.0, 12.0),
        Vec3::new(12.0, 0.0, -12.0),
        PCB_MAT_FLOOR | PCB_MAT_OBSTACLE,
    );
    out.append_world_triangles(crate::scene::OwnerTag::WORLD, &floor_tris);
    // House building solid volume covering [-4, 4] x [0, 6] x [-10, -2] with outward normals.
    out.append_analytic_box(
        crate::scene::OwnerTag::WORLD,
        Mat4::IDENTITY,
        Vec3::new(-4.0, 0.0, -10.0),
        Vec3::new(4.0, 6.0, -2.0),
        PCB_MAT_OBSTACLE,
    );
    out.add_plot_range(Mat4::IDENTITY, Vec3::new(12.0, 20.0, 12.0));
    out.finalize_bounds(Vec3::new(-12.0, 0.0, -12.0), Vec3::new(12.0, 6.0, 12.0));
    out
}

#[test]
fn compute_item_collision_radius_matches_retail_min_half_extent() {
    let rect_r =
        compute_item_collision_radius(Vec3::new(-1.0, 0.0, -0.4), Vec3::new(1.0, 1.5, 0.4));
    assert!((rect_r - 0.4).abs() < 1e-5);

    let tiny_r =
        compute_item_collision_radius(Vec3::new(-0.01, 0.0, -0.01), Vec3::new(0.01, 0.1, 0.01));
    assert!((tiny_r - 0.08).abs() < 1e-5);

    let huge_r =
        compute_item_collision_radius(Vec3::new(-6.0, 0.0, -5.0), Vec3::new(6.0, 2.0, 5.0));
    assert!((huge_r - 2.5).abs() < 1e-5);

    let bad_r = compute_item_collision_radius(Vec3::NAN, Vec3::ZERO);
    assert!((bad_r - DEFAULT_ITEM_COLLISION_RADIUS).abs() < 1e-5);
}

#[test]
fn stage2_forced_snap_exhaustion_returns_no_transform() {
    let mut shell = ShellCollisionData::default();
    // No point is both inside this plot and within the exterior's allowed vertical range.
    shell.add_plot_range(Mat4::from_translation(Vec3::Y * 100.0), Vec3::ONE);
    let input = ShellCollisionCheckInput {
        pos: Vec3::ZERO,
        yaw_rad: 0.75,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 0.25,
    };
    let result: Option<crate::editor::document::Transform3D> =
        resolve_forced_shell_snap(input, &shell, Some(Vec3::ZERO));
    assert!(
        result.is_none(),
        "returned an invalid placement: {result:?}"
    );
}

#[test]
fn stage2_design_requires_every_member_to_have_a_valid_snap() {
    use crate::editor::shell_collision::plan_design_shell_snap;

    // 1) Exterior design fails when any member's PlotRangeObb has no valid placement.
    let mut ext_shell = ShellCollisionData::default();
    ext_shell.add_plot_range(Mat4::from_translation(Vec3::Y * 100.0), Vec3::ONE);
    let mut valid_ext_shell = ShellCollisionData::default();
    valid_ext_shell.add_plot_range(Mat4::IDENTITY, Vec3::new(12.0, 20.0, 12.0));
    let ext_item = ShellCollisionCheckInput {
        pos: Vec3::ZERO,
        yaw_rad: 0.6,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 0.5,
    };
    assert_eq!(
        check_shell_fixture_collision(ext_item, &valid_ext_shell),
        ShellCollisionStatus::Ok
    );
    assert!(check_shell_fixture_collision(ext_item, &ext_shell).is_colliding());
    assert!(plan_design_shell_snap(&[ext_item, ext_item], &valid_ext_shell, Vec3::ZERO).is_some());
    assert!(plan_design_shell_snap(&[ext_item, ext_item], &ext_shell, Vec3::ZERO).is_none());

    // 2) Interior design extending beyond R = 50.0m shifts rigidly back inside R = 50.0m.
    let room = build_interior_room_with_void_and_cutout();
    let item_in = ShellCollisionCheckInput {
        pos: Vec3::new(40.0, 0.0, 0.0),
        yaw_rad: 0.25,
        scope: ZoneScope::Interior,
        size: HouseSize::Large,
        category: PlacementCategory::Floor,
        radius: 0.5,
    };
    let item_out = ShellCollisionCheckInput {
        pos: Vec3::new(55.0, 1.5, 0.0),
        ..item_in
    };
    let planned = plan_design_shell_snap(&[item_in, item_out], &room, Vec3::ZERO)
        .expect("interior design beyond 50m sphere should snap inside");
    assert_eq!(planned.len(), 2);
    for tf in &planned {
        let p = Vec3::from_array(tf.pos);
        assert!(
            p.length() <= 50.0 + 1e-4,
            "snapped outside 50m sphere: {p:?}"
        );
    }
    assert!((planned[1].pos[0] - planned[0].pos[0] - 15.0).abs() < 1e-3);
    assert!((planned[1].pos[1] - planned[0].pos[1] - 1.5).abs() < 1e-4);
}

#[test]
fn stage2_flat_floor_without_wall_clearance_only_returns_verified_positions() {
    let tris = quad(
        Vec3::new(-2.0, 0.0, -2.0),
        Vec3::new(-2.0, 0.0, 2.0),
        Vec3::new(2.0, 0.0, 2.0),
        Vec3::new(2.0, 0.0, -2.0),
        PCB_MAT_FLOOR,
    );
    let shell = ShellCollisionData::from_world_triangles(
        tris.into(),
        Vec3::new(-2.0, 0.0, -2.0),
        Vec3::new(2.0, 0.0, 2.0),
    );
    let input = ShellCollisionCheckInput {
        pos: Vec3::new(60.0, 2.0, 0.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Interior,
        size: HouseSize::Small,
        category: PlacementCategory::WallMounted,
        radius: 0.25,
    };
    assert_eq!(
        check_shell_fixture_collision(input, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let tf = resolve_forced_shell_snap(input, &shell, Some(Vec3::ZERO))
        .expect("interior wall-mounted beyond 50m should snap onto sphere");
    let snapped_pos = Vec3::from_array(tf.pos);
    assert!(snapped_pos.length() <= 50.0 + 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: snapped_pos,
                yaw_rad: tf.rotation_rad,
                ..input
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn stage2_last_placeable_fixture_removal_restores_original_fallback_bounds() {
    use crate::housing_scene::ids::FixtureSlot;
    let mut shell = ShellCollisionData::default();
    let fixture = SceneOwner::Fixture(FixtureSlot::InteriorDoor).to_owner_tag();
    shell.append_world_triangles(
        crate::scene::OwnerTag::WORLD,
        &[tri(Vec3::ZERO, Vec3::Y, Vec3::Z, PCB_MAT_OBSTACLE)],
    );
    shell.append_world_triangles(fixture, &[tri(Vec3::ZERO, Vec3::X, Vec3::Z, PCB_MAT_FLOOR)]);
    let fallback_min = Vec3::new(-5.0, -4.0, -8.0);
    let fallback_max = Vec3::new(5.0, 4.0, 8.0);
    shell.finalize_bounds(fallback_min, fallback_max);
    assert_eq!(shell.placeable_bounds_max, Vec3::new(1.0, 0.0, 1.0));
    shell.replace_owner(fixture, &ShellCollisionData::default());
    assert!(shell.has_placeable_bounds);
    assert_eq!(shell.placeable_bounds_min, fallback_min);
    assert_eq!(shell.placeable_bounds_max, fallback_max);
}

#[test]
fn stage2_rejected_drag_restores_floating_and_colliding_members_selection_and_pending_attach() {
    use crate::editor::EditorSession;
    use crate::editor::command::EditOp;
    use crate::editor::delta::SceneDelta;
    use crate::editor::document::{PlacedObject, Transform3D};
    use crate::editor::selection::SelectionMode;
    use crate::housing_scene::ids::ObjectId;
    use std::collections::HashSet;

    let mut session = EditorSession::default();
    let scope = session.active_scope();
    let first = session.document.allocate_object_id();
    let second = session.document.allocate_object_id();
    let unrelated = ObjectId::new(99).unwrap();
    let initial = [
        (
            first,
            Transform3D {
                pos: [0.0, 4.0, 0.0],
                rotation_rad: -0.75,
            },
        ),
        (
            second,
            Transform3D {
                pos: [40.0, -3.0, 40.0],
                rotation_rad: 1.25,
            },
        ),
    ];
    for &(id, transform) in &initial {
        session
            .document
            .scope_objects_mut(scope)
            .push(PlacedObject {
                id,
                transform,
                ..Default::default()
            });
    }
    session.select(&[second, first], SelectionMode::Replace, true);
    let original_document = session.document.clone();
    let original_selection = session.selection.snapshot();
    let revision = session.history.current_revision();
    session
        .history
        .begin_gesture("Transform", &session.selection)
        .unwrap();
    session
        .history
        .preview_gesture(
            &mut session.document,
            vec![EditOp::SetTransforms {
                scope,
                entries: vec![
                    (first, Transform3D::default()),
                    (second, Transform3D::default()),
                ],
                teleport: false,
            }],
        )
        .unwrap();
    session.selection.clear();
    let mut pending = HashSet::from([first, second, unrelated]);
    let deltas = session
        .finish_placement_gesture(&initial, &mut pending, None, 80)
        .unwrap();
    assert_eq!(session.document, original_document);
    assert_eq!(session.selection.snapshot(), original_selection);
    assert_eq!(session.history.current_revision(), revision);
    assert!(!session.history.can_undo() && !session.history.gesture_active());
    assert_eq!(pending, HashSet::from([unrelated]));
    assert_eq!(
        deltas
            .iter()
            .filter(|d| matches!(d, SceneDelta::EndDrag { .. }))
            .count(),
        1
    );
    assert_eq!(
        deltas.last(),
        Some(&SceneDelta::EndDrag {
            scope,
            ids: vec![first, second]
        })
    );
    for &(id, expected) in &initial {
        assert!(deltas.iter().any(|d| matches!(d,
            SceneDelta::SetTransform { id: actual, transform, .. } if *actual == id && *transform == expected
        )));
    }
}

#[test]
fn interior_collision_detection_and_forced_snap_guarantee_valid() {
    let shell = build_interior_room_with_void_and_cutout();
    let base = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 0.0, 1.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Interior,
        size: HouseSize::Small,
        category: PlacementCategory::Floor,
        radius: 0.45,
    };

    // Retail server enforces no interior fixture collision and allows void building anywhere
    // within the origin-centered 50.0m 3D Euclidean sphere.
    for ok_pos in [
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(1.0, 2.2, 1.0),
        Vec3::new(1.0, 0.0, -4.75),
        Vec3::new(4.85, 0.0, -4.80),
        Vec3::new(1.0, -0.35, 1.0),
        Vec3::new(1.0, -6.0, 1.0),
        Vec3::new(25.0, 0.0, 25.0),
        Vec3::new(50.0, 0.0, 0.0),
        Vec3::new(-50.0, 0.0, 0.0),
        Vec3::new(0.0, 50.0, 0.0),
        Vec3::new(0.0, -50.0, 0.0),
        Vec3::new(0.0, 0.0, 50.0),
        Vec3::new(0.0, 0.0, -50.0),
        Vec3::new(35.35, 0.0, 35.35),
        Vec3::new(35.35, 35.35, 0.0),
        Vec3::new(28.86, 28.86, 28.86),
        Vec3::new(30.0, 0.0, 40.0),
        Vec3::new(30.0, 40.0, 0.0),
    ] {
        assert_eq!(
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos: ok_pos,
                    ..base
                },
                &shell
            ),
            ShellCollisionStatus::Ok,
            "retail 50m sphere should accept interior pos {ok_pos:?}"
        );
    }

    // Any position outside ||pos||_2 <= 50.0 is OutOfBounds and projects onto the sphere.
    for oob_pos in [
        Vec3::new(50.01, 0.0, 0.0),
        Vec3::new(-50.01, 0.0, 0.0),
        Vec3::new(0.0, 50.01, 0.0),
        Vec3::new(0.0, -50.01, 0.0),
        Vec3::new(0.0, 0.0, 50.01),
        Vec3::new(0.0, 0.0, -50.01),
        Vec3::new(35.36, 0.0, 35.36),
        Vec3::new(35.36, 35.36, 0.0),
        Vec3::new(28.87, 28.87, 28.87),
        Vec3::new(30.0, 0.0, 40.01),
        Vec3::new(30.0, 40.01, 0.0),
        Vec3::new(40.0, 40.0, 0.0),
        Vec3::new(40.0, -40.0, 0.0),
        Vec3::new(30.0, -30.0, -30.0),
    ] {
        let oob = ShellCollisionCheckInput {
            pos: oob_pos,
            ..base
        };
        assert_eq!(
            check_shell_fixture_collision(oob, &shell),
            ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds),
            "expected OutOfBounds for interior pos {oob_pos:?}"
        );
        let snapped = resolve_forced_shell_snap(oob, &shell, Some(base.pos))
            .expect("interior sphere clamp should succeed");
        let snapped_pos = Vec3::from_array(snapped.pos);
        assert!(
            snapped_pos.length() <= 50.0 + 1e-4,
            "snapped pos exceeded 50m: {snapped_pos:?}"
        );
        assert_eq!(
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos: snapped_pos,
                    ..oob
                },
                &shell
            ),
            ShellCollisionStatus::Ok
        );
    }
}

#[test]
fn exterior_house_volume_and_height_bounds_snap_to_yard() {
    let shell = build_exterior_yard_with_house_box();
    let yard_ok = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 0.0, 6.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 0.5,
    };
    assert_eq!(
        check_shell_fixture_collision(yard_ok, &shell),
        ShellCollisionStatus::Ok
    );

    // Server hard limit does not enforce house-body solid volume, roof PCB, or sinking.
    for pos in [
        Vec3::new(0.0, 0.0, -6.0),
        Vec3::new(0.0, 6.0, -6.0),
        Vec3::new(0.0, -6.99, 6.0),
        Vec3::new(0.0, -7.0, 6.0),
        Vec3::new(0.0, 7.0, 6.0),
    ] {
        assert_eq!(
            check_shell_fixture_collision(ShellCollisionCheckInput { pos, ..yard_ok }, &shell),
            ShellCollisionStatus::Ok,
            "server limit should accept exterior pos {pos:?}"
        );
    }

    // Above +7.0m or below -7.0m exterior ceiling/floor -> OutOfBounds, clamping only Y.
    for (pos, exp_y) in [
        (Vec3::new(0.0, 7.5, 6.0), 7.0),
        (Vec3::new(0.0, -7.5, 6.0), -7.0),
    ] {
        let oob = ShellCollisionCheckInput { pos, ..yard_ok };
        assert_eq!(
            check_shell_fixture_collision(oob, &shell),
            ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
        );
        let snapped =
            resolve_forced_shell_snap(oob, &shell, None).expect("vertical clamp should succeed");
        assert!((snapped.pos[0] - pos.x).abs() < 1e-5);
        assert!((snapped.pos[1] - exp_y).abs() < 1e-5);
        assert!((snapped.pos[2] - pos.z).abs() < 1e-5);
        assert_eq!(
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos: Vec3::from_array(snapped.pos),
                    ..oob
                },
                &shell
            ),
            ShellCollisionStatus::Ok
        );
    }

    // Outside PlotRangeObb -> OutOfBounds, snapping to exact boundary while preserving Y (no radius margin).
    let outside_range = ShellCollisionCheckInput {
        pos: Vec3::new(12.01, 2.25, 6.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(outside_range, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped_edge =
        resolve_forced_shell_snap(outside_range, &shell, None).expect("edge clamp should succeed");
    assert!((snapped_edge.pos[0] - 12.0).abs() < 1e-4);
    assert!((snapped_edge.pos[1] - 2.25).abs() < 1e-4);
    assert!((snapped_edge.pos[2] - 6.0).abs() < 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_edge.pos),
                ..outside_range
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Server ignores item collision radius near plot boundary.
    let large_radius_edge = ShellCollisionCheckInput {
        pos: Vec3::new(11.95, -0.56, 11.95),
        radius: 2.5,
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(large_radius_edge, &shell),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn exterior_rotated_and_disjoint_plot_range_server_snap_preserves_y_and_picks_nearest() {
    let mut rotated_shell = ShellCollisionData::default();
    let rigid = Mat4::from_translation(Vec3::new(2.0, 0.0, -3.0))
        * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
    rotated_shell.add_plot_range(rigid, Vec3::new(10.0, 20.0, 10.0));

    let corner_outside = ShellCollisionCheckInput {
        pos: Vec3::new(19.0, -2.5, -3.0),
        yaw_rad: 0.4,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 1.5,
    };
    assert_eq!(
        check_shell_fixture_collision(corner_outside, &rotated_shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped = resolve_forced_shell_snap(corner_outside, &rotated_shell, None)
        .expect("rotated OBB snap should succeed");
    assert!((snapped.pos[1] - (-2.5)).abs() < 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped.pos),
                ..corner_outside
            },
            &rotated_shell
        ),
        ShellCollisionStatus::Ok
    );

    // Disjoint plot ranges where one box is above exterior vertical cap and one is valid at y = 0.
    let mut disjoint = ShellCollisionData::default();
    disjoint.add_plot_range(Mat4::from_translation(Vec3::Y * 100.0), Vec3::ONE);
    disjoint.add_plot_range(
        Mat4::from_translation(Vec3::new(-4.0, 0.0, 0.0)),
        Vec3::new(3.0, 20.0, 3.0),
    );
    let oob = ShellCollisionCheckInput {
        pos: Vec3::new(2.0, -1.25, 0.0),
        ..corner_outside
    };
    let snapped_disjoint =
        resolve_forced_shell_snap(oob, &disjoint, None).expect("reachable OBB should succeed");
    assert!((snapped_disjoint.pos[0] - (-1.0)).abs() < 1e-4);
    assert!((snapped_disjoint.pos[1] - (-1.25)).abs() < 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_disjoint.pos),
                ..oob
            },
            &disjoint
        ),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn exterior_design_shell_snap_shifts_overlapping_items_into_plot_range() {
    use crate::editor::shell_collision::plan_design_shell_snap;

    let shell = build_exterior_yard_with_house_box();
    let item_in = ShellCollisionCheckInput {
        pos: Vec3::new(9.5, -1.5, 4.0),
        yaw_rad: 0.25,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 1.0,
    };
    let item_out = ShellCollisionCheckInput {
        pos: Vec3::new(13.5, 2.5, 4.0),
        ..item_in
    };
    let planned = plan_design_shell_snap(&[item_in, item_out], &shell, Vec3::ZERO)
        .expect("exterior design snap should fit rigidly inside plot");
    assert_eq!(planned.len(), 2);
    // Rigidly shifted left by -1.5 while preserving relative offset and Y elevations.
    assert!((planned[0].pos[0] - 8.0).abs() < 1e-4);
    assert!((planned[0].pos[1] - (-1.5)).abs() < 1e-4);
    assert!((planned[1].pos[0] - 12.0).abs() < 1e-4);
    assert!((planned[1].pos[1] - 2.5).abs() < 1e-4);
    assert!((planned[1].pos[0] - planned[0].pos[0] - 4.0).abs() < 1e-4);
}

#[test]
fn wall_mounted_allows_midroom_partitions_and_snaps_when_behind_wall() {
    let shell = build_interior_room_with_void_and_cutout();
    let midroom = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 1.5, 0.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Interior,
        size: HouseSize::Small,
        category: PlacementCategory::WallMounted,
        radius: 0.25,
    };
    assert_eq!(
        check_shell_fixture_collision(midroom, &shell),
        ShellCollisionStatus::Ok
    );

    let flush_wall = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 1.5, -4.98),
        yaw_rad: 0.0,
        ..midroom
    };
    assert_eq!(
        check_shell_fixture_collision(flush_wall, &shell),
        ShellCollisionStatus::Ok
    );

    // WallMounted buried behind north wall (void building / inside shell) -> Ok under retail server rule
    let behind_wall = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 1.5, -5.06),
        yaw_rad: 0.0,
        ..midroom
    };
    assert_eq!(
        check_shell_fixture_collision(behind_wall, &shell),
        ShellCollisionStatus::Ok
    );

    // Outside 50.0m sphere -> OutOfBounds and snaps onto R <= 50.0m
    let far_wall = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 1.5, -55.0),
        ..midroom
    };
    assert_eq!(
        check_shell_fixture_collision(far_wall, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped = resolve_forced_shell_snap(far_wall, &shell, Some(midroom.pos))
        .expect("wall-mounted beyond 50m should snap onto sphere");
    assert!(Vec3::from_array(snapped.pos).length() <= 50.0 + 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped.pos),
                yaw_rad: snapped.rotation_rad,
                ..far_wall
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn shell_collision_analytic_primitives_and_replace_owner() {
    let mut shell = ShellCollisionData::default();
    let base_floor = quad(
        Vec3::new(-4.0, 0.0, -4.0),
        Vec3::new(-4.0, 0.0, 4.0),
        Vec3::new(4.0, 0.0, 4.0),
        Vec3::new(4.0, 0.0, -4.0),
        PCB_MAT_FLOOR | PCB_MAT_TABLETOP,
    );
    shell.append_world_triangles(crate::scene::OwnerTag::WORLD, &base_floor);
    shell.append_analytic_cylinder(
        SceneOwner::Fixture(crate::housing_scene::ids::FixtureSlot::InteriorDoor).to_owner_tag(),
        Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        0.5,
        1.0,
        PCB_MAT_OBSTACLE,
    );
    shell.append_analytic_sphere(
        crate::scene::OwnerTag::WORLD,
        Mat4::from_translation(Vec3::new(2.0, 0.5, 2.0)),
        0.4,
        PCB_MAT_OBSTACLE,
    );
    shell.finalize_bounds(Vec3::new(-4.0, 0.0, -4.0), Vec3::new(4.0, 2.0, 4.0));

    let door_owner =
        SceneOwner::Fixture(crate::housing_scene::ids::FixtureSlot::InteriorDoor).to_owner_tag();
    assert!(
        shell
            .raycast(Vec3::new(0.0, 1.0, 2.0), Vec3::NEG_Z, 5.0, PCB_MAT_OBSTACLE)
            .is_some()
    );
    assert!(
        shell
            .raycast(Vec3::new(2.0, 2.0, 2.0), Vec3::NEG_Y, 5.0, PCB_MAT_OBSTACLE)
            .is_some()
    );

    // Live fixture swap replacing the door pillar with an empty collision set clears its triangles.
    shell.replace_owner(door_owner, &ShellCollisionData::default());
    assert!(
        shell
            .raycast(Vec3::new(0.0, 1.0, 2.0), Vec3::NEG_Z, 5.0, PCB_MAT_OBSTACLE)
            .is_none()
    );
    assert!(
        shell
            .raycast(Vec3::new(2.0, 2.0, 2.0), Vec3::NEG_Y, 5.0, PCB_MAT_OBSTACLE)
            .is_some()
    );
}

#[test]
fn plan_design_shell_snap_keeps_rigid_offsets_across_two_axes_and_rejects_oversize_design() {
    let mut shell = ShellCollisionData::default();
    shell.add_plot_range(Mat4::IDENTITY, Vec3::new(3.0, 20.0, 3.0));

    let make_input = |pos: Vec3| ShellCollisionCheckInput {
        pos,
        yaw_rad: 0.0,
        scope: ZoneScope::Exterior,
        size: HouseSize::Small,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 0.25,
    };

    // Two items placed near a corner so X overflows on item 0 and Z overflows on item 1.
    let p0 = Vec3::new(3.2, 0.0, 2.0);
    let p1 = Vec3::new(2.0, 0.0, 3.3);
    let shifted = plan_design_shell_snap(&[make_input(p0), make_input(p1)], &shell, Vec3::ZERO)
        .expect("multi-axis corner overshoot should resolve via rigid translation");
    let offset = Vec3::from_array(shifted[1].pos) - Vec3::from_array(shifted[0].pos);
    assert!(
        (offset - (p1 - p0)).length() < 1e-4,
        "rigid snap distorted relative offset: got {offset:?}, expected {:?}",
        p1 - p0
    );

    // Design spanning 7.0m exceeds 6.0m plot width: must return None instead of crushing layout.
    let wide = plan_design_shell_snap(
        &[
            make_input(Vec3::new(-3.5, 0.0, 0.0)),
            make_input(Vec3::new(3.5, 0.0, 0.0)),
        ],
        &shell,
        Vec3::ZERO,
    );
    assert!(
        wide.is_none(),
        "oversize design should fail rigid snap rather than collapsing members together: {wide:?}"
    );
}
