use glam::{Mat4, Vec3};

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbTriangle,
};
use crate::catalog::types::PlacementCategory;
use crate::editor::shell_collision::{
    DEFAULT_ITEM_COLLISION_RADIUS, ShellCollisionCheckInput, ShellCollisionReason,
    ShellCollisionStatus, check_shell_fixture_collision, compute_item_collision_radius,
    resolve_forced_shell_snap,
};
use crate::scene::collision::ShellCollisionData;
use crate::scene::ids::{HouseSize, SceneOwner, ZoneScope};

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
    out.append_world_triangles(SceneOwner::Shell, &floor_tris);
    // House building solid volume covering [-4, 4] x [0, 6] x [-10, -2] with outward normals.
    out.append_analytic_box(
        SceneOwner::Shell,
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
    assert_eq!(
        check_shell_fixture_collision(base, &shell),
        ShellCollisionStatus::Ok
    );

    // Floating in open air stays valid (shell collision only, no vanilla ground lock).
    let high_float = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 2.2, 1.0),
        ..base
    };
    assert_eq!(
        check_shell_fixture_collision(high_float, &shell),
        ShellCollisionStatus::Ok
    );

    // Wall overlap at north wall (z = -4.75, r = 0.45 -> -4.75 - 0.45 < -5.0)
    let wall_clip = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 0.0, -4.75),
        ..base
    };
    assert_eq!(
        check_shell_fixture_collision(wall_clip, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap)
    );
    let snapped_wall = resolve_forced_shell_snap(wall_clip, &shell, Some(base.pos));
    assert!(snapped_wall.pos[2] >= -4.55);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_wall.pos),
                ..wall_clip
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Diagonal corner overlap (near NE corner (4.85, 0, -4.80))
    let corner_clip = ShellCollisionCheckInput {
        pos: Vec3::new(4.85, 0.0, -4.80),
        ..base
    };
    assert!(check_shell_fixture_collision(corner_clip, &shell).is_colliding());
    let snapped_corner = resolve_forced_shell_snap(corner_clip, &shell, Some(base.pos));
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_corner.pos),
                ..corner_clip
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Inter-floor ceiling void at y = -0.35 (between -0.5 ceiling and 0.0 ground floor)
    let void_clip = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, -0.35, 1.0),
        ..base
    };
    assert_eq!(
        check_shell_fixture_collision(void_clip, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::CeilingOrVoidOverlap)
    );
    let snapped_void = resolve_forced_shell_snap(void_clip, &shell, None);
    assert!(snapped_void.pos[1].abs() < 0.05);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_void.pos),
                ..void_clip
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Far out of bounds
    let oob = ShellCollisionCheckInput {
        pos: Vec3::new(25.0, 0.0, 25.0),
        ..base
    };
    assert_eq!(
        check_shell_fixture_collision(oob, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped_oob = resolve_forced_shell_snap(oob, &shell, Some(base.pos));
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_oob.pos),
                ..oob
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );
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

    // Completely inside the house footprint (0, 0, -6) -> InsideSolidVolume!
    let inside_house = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 0.0, -6.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(inside_house, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::InsideSolidVolume)
    );
    let snapped_house = resolve_forced_shell_snap(inside_house, &shell, Some(yard_ok.pos));
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_house.pos),
                ..inside_house
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Above 7.0m exterior ceiling -> OutOfBounds!
    let too_high = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 7.5, 6.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(too_high, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped_high = resolve_forced_shell_snap(too_high, &shell, None);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_high.pos),
                ..too_high
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // On top of the house roof (y = 6.0 over PCB_MAT_OBSTACLE roof box) -> WallOrObstacleOverlap & snaps to yard!
    let on_roof = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 6.0, -6.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(on_roof, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap)
    );
    let snapped_roof = resolve_forced_shell_snap(on_roof, &shell, Some(yard_ok.pos));
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped_roof.pos),
                ..on_roof
            },
            &shell
        ),
        ShellCollisionStatus::Ok
    );

    // Outside rotated/offset PlotRangeObb -> OutOfBounds even when floor mesh extends further.
    let outside_range = ShellCollisionCheckInput {
        pos: Vec3::new(12.01, 0.0, 6.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(outside_range, &shell),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
}

#[test]
fn wall_mounted_allows_midroom_partitions_and_snaps_when_behind_wall() {
    let shell = build_interior_room_with_void_and_cutout();
    // 1) WallMounted on a partition in the middle of the room (far from shell walls) -> Ok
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

    // 2) WallMounted flush on north wall facing +Z -> Ok
    let flush_wall = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 1.5, -4.98),
        yaw_rad: 0.0,
        ..midroom
    };
    assert_eq!(
        check_shell_fixture_collision(flush_wall, &shell),
        ShellCollisionStatus::Ok
    );

    // 3) WallMounted buried behind north wall (facing +Z from z = -5.06) -> Colliding & snaps to -4.98
    let behind_wall = ShellCollisionCheckInput {
        pos: Vec3::new(1.0, 1.5, -5.06),
        yaw_rad: 0.0,
        ..midroom
    };
    assert!(check_shell_fixture_collision(behind_wall, &shell).is_colliding());
    let snapped = resolve_forced_shell_snap(behind_wall, &shell, Some(midroom.pos));
    assert!((snapped.pos[2] - (-4.98)).abs() < 0.05);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped.pos),
                yaw_rad: snapped.rotation_rad,
                ..behind_wall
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
    shell.append_world_triangles(SceneOwner::Shell, &base_floor);
    shell.append_analytic_cylinder(
        SceneOwner::Fixture(crate::scene::ids::FixtureSlot::InteriorDoor),
        Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        0.5,
        1.0,
        PCB_MAT_OBSTACLE,
    );
    shell.append_analytic_sphere(
        SceneOwner::Shell,
        Mat4::from_translation(Vec3::new(2.0, 0.5, 2.0)),
        0.4,
        PCB_MAT_OBSTACLE,
    );
    shell.finalize_bounds(Vec3::new(-4.0, 0.0, -4.0), Vec3::new(4.0, 2.0, 4.0));

    let door_owner = SceneOwner::Fixture(crate::scene::ids::FixtureSlot::InteriorDoor);
    let near_cyl = ShellCollisionCheckInput {
        pos: Vec3::new(0.3, 0.0, 0.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Interior,
        size: HouseSize::Small,
        category: PlacementCategory::Floor,
        radius: 0.35,
    };
    assert!(check_shell_fixture_collision(near_cyl, &shell).is_colliding());

    // Live fixture swap replacing the door pillar with an empty collision set clears that obstacle.
    shell.replace_owner(door_owner, &ShellCollisionData::default());
    assert_eq!(
        check_shell_fixture_collision(near_cyl, &shell),
        ShellCollisionStatus::Ok
    );
}
