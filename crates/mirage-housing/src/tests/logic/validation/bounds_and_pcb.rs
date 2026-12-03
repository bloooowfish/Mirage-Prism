use glam::{Mat4, Vec3};

use super::{make_placed, make_room_shell};
use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbMesh, raycast_triangles,
};
use crate::catalog::types::PlacementCategory;
use crate::editor::validation::{ValidationIssueKind, validate_objects, validate_single_candidate};
use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::scene::collision::ShellCollisionData;

fn push_pcb_node(
    buf: &mut Vec<u8>,
    children: [i32; 2],
    bounds: [[f32; 3]; 2],
    raw_verts: &[[f32; 3]],
    comp_verts: &[[u16; 3]],
    prims: &[([u8; 3], u64)],
) {
    buf.extend_from_slice(&0u64.to_le_bytes());
    buf.extend_from_slice(&children[0].to_le_bytes());
    buf.extend_from_slice(&children[1].to_le_bytes());
    for c in bounds[0] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    for c in bounds[1] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    buf.extend_from_slice(&(comp_verts.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(prims.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(raw_verts.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());

    for v in raw_verts {
        for c in v {
            buf.extend_from_slice(&c.to_le_bytes());
        }
    }
    for v in comp_verts {
        for c in v {
            buf.extend_from_slice(&c.to_le_bytes());
        }
    }
    for &(idx, mat) in prims {
        buf.push(idx[0]);
        buf.push(idx[1]);
        buf.push(idx[2]);
        buf.push(0);
        buf.extend_from_slice(&mat.to_le_bytes());
    }
}

fn build_synthetic_pcb(version: i32) -> Vec<u8> {
    let mut child1 = Vec::new();
    push_pcb_node(
        &mut child1,
        [0, 0],
        [[0.0, 0.0, 0.0], [4.0, 4.0, 4.0]],
        &[],
        &[[0, 0, 0], [65535, 0, 0], [65535, 65535, 0]],
        &[([0, 1, 2], PCB_MAT_WALL)],
    );

    let mut root = Vec::new();
    let root_raw = [[-2.0, 0.0, -2.0], [2.0, 0.0, -2.0], [2.0, 0.0, 2.0]];
    let root_size = 48 + root_raw.len() * 12 + 12;
    push_pcb_node(
        &mut root,
        [root_size as i32, -16], // negative offset must be safely ignored
        [[-2.0, 0.0, -2.0], [2.0, 0.0, 2.0]],
        &root_raw,
        &[],
        &[([0, 1, 2], PCB_MAT_FLOOR)],
    );

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&1i32.to_le_bytes());
    bytes.extend_from_slice(&2i32.to_le_bytes());
    bytes.extend_from_slice(&root);
    bytes.extend_from_slice(&child1);
    bytes
}

fn assert_placement_bounds(
    scope: ZoneScope,
    size: HouseSize,
    shell: &ShellCollisionData,
    pos: Vec3,
    expected_inside: bool,
) {
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision,
    };
    let candidate = make_placed(1, 30, pos.to_array(), 0.0);
    let hard = check_shell_fixture_collision(
        ShellCollisionCheckInput {
            pos,
            yaw_rad: 0.0,
            scope,
            size,
            category: PlacementCategory::Floor,
            radius: 0.2,
        },
        shell,
    );
    let soft = validate_single_candidate(&candidate, &[], scope, size, None, Some(shell));
    let is_out_of_bounds = |issue: &crate::editor::validation::ValidationIssue| {
        matches!(issue.kind, ValidationIssueKind::OutOfBounds { .. })
    };
    let report = validate_objects(
        std::slice::from_ref(&candidate),
        scope,
        size,
        None,
        Some(shell),
    );
    assert_eq!(
        soft.issues.iter().any(is_out_of_bounds),
        report.issues_for(candidate.id).iter().any(is_out_of_bounds)
    );
    assert_eq!(
        hard != ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds),
        expected_inside,
        "hard {scope:?} {size:?} at {pos:?}"
    );
    assert_eq!(
        !soft.issues.iter().any(is_out_of_bounds),
        expected_inside,
        "validation {scope:?} {size:?} at {pos:?}"
    );
}

#[test]
fn stage2_all_rooms_share_measured_bounds_and_size_fallbacks() {
    let empty = ShellCollisionData::default();
    let measured = make_room_shell();
    for size in [
        HouseSize::Apartment,
        HouseSize::FcRoom,
        HouseSize::Small,
        HouseSize::Medium,
        HouseSize::Large,
    ] {
        for shell in [&empty, &measured] {
            for inside in [
                Vec3::new(30.0, 0.0, 40.0),
                Vec3::new(0.0, 50.0, 0.0),
                Vec3::new(0.0, -50.0, 0.0),
                Vec3::new(20.0, 0.0, 20.0),
            ] {
                assert_placement_bounds(ZoneScope::Interior, size, shell, inside, true);
            }
            for outside in [
                Vec3::new(30.0, 0.0, 40.01),
                Vec3::new(40.0, 40.0, 0.0),
                Vec3::new(0.0, 50.01, 0.0),
            ] {
                assert_placement_bounds(ZoneScope::Interior, size, shell, outside, false);
            }
        }
    }
}

#[test]
fn stage2_validation_uses_its_own_horizontal_and_vertical_room_margin() {
    let shell = make_room_shell();
    for (pos, allowed) in [
        ([5.40, 0.0, 0.0], true),
        ([0.0, 4.60, 0.0], true),
        ([35.35, 35.35, 0.0], true),
        ([50.01, 0.0, 0.0], false),
        ([35.36, 35.36, 0.0], false),
    ] {
        let candidate = make_placed(1, 30, pos, 0.0);
        let issues = validate_single_candidate(
            &candidate,
            &[],
            ZoneScope::Interior,
            HouseSize::Small,
            None,
            Some(&shell),
        );
        assert_eq!(
            issues
                .issues
                .iter()
                .all(|issue| !matches!(issue.kind, ValidationIssueKind::OutOfBounds { .. })),
            allowed,
            "at {pos:?}"
        );
    }
}

#[test]
fn stage2_yard_validation_uses_actual_rotated_disjoint_plot_ranges() {
    let mut shell = ShellCollisionData::default();
    let rotation = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
    for x in [-5.0, 5.0] {
        let rigid = Mat4::from_translation(Vec3::X * x) * rotation;
        shell.add_plot_range(rigid, Vec3::new(3.0, 2.0, 0.4));
    }
    for (pos, inside) in [
        (Vec3::X * -5.0, true),
        (Vec3::X * 5.0, true),
        (Vec3::ZERO, false),
        (Vec3::new(-3.6, 0.0, 1.4), false),
    ] {
        assert_placement_bounds(ZoneScope::Exterior, HouseSize::Small, &shell, pos, inside);
    }
}

#[test]
fn synthetic_mesh_pcb_parse_raycast_and_guards() {
    for ver in [0, 1, 4] {
        let bytes = build_synthetic_pcb(ver);
        let mesh = PcbMesh::parse(&bytes).expect("supported PCB version should parse");
        assert_eq!(mesh.triangles.len(), 2);
        assert_eq!(mesh.triangles[0].material, PCB_MAT_FLOOR);
        assert_eq!(mesh.triangles[1].material, PCB_MAT_WALL);
        assert!((mesh.triangles[1].v2 - Vec3::new(4.0, 4.0, 0.0)).length() < 1e-3);
    }

    assert!(PcbMesh::parse(&build_synthetic_pcb(99)).is_none());
    assert!(PcbMesh::parse(&[0u8; 8]).is_none());

    // Self-cyclic child offset (0 is null; test positive self-loop via two nodes pointing back)
    let mut cyclic = build_synthetic_pcb(4);
    // Patch child1's child1_off to point back (negative) or out of bounds
    let c1_off = 16 + 48 + 36 + 12;
    cyclic[c1_off + 8..c1_off + 12].copy_from_slice(&99999i32.to_le_bytes());
    let mesh = PcbMesh::parse(&cyclic).expect("OOB child offset should not panic");
    assert_eq!(mesh.triangles.len(), 2);

    // Raycast with material filtering
    let floor_hit = raycast_triangles(
        Vec3::new(1.0, 2.0, -0.5),
        Vec3::NEG_Y,
        5.0,
        PCB_MAT_FLOOR,
        &mesh.triangles,
    )
    .expect("should hit floor");
    assert!((floor_hit.distance - 2.0).abs() < 1e-4);
    assert_eq!(floor_hit.material, PCB_MAT_FLOOR);

    let miss_wall = raycast_triangles(
        Vec3::new(1.0, 2.0, -0.5),
        Vec3::NEG_Y,
        5.0,
        PCB_MAT_WALL,
        &mesh.triangles,
    );
    assert!(miss_wall.is_none());

    // ShellCollisionData material override (tri & !mask) | (id & mask) + world transform
    let mut shell = ShellCollisionData::default();
    shell.append_pcb(
        &mesh,
        Mat4::from_translation(Vec3::new(0.0, 3.0, 0.0)),
        PCB_MAT_TABLETOP,
        PCB_MAT_FLOOR | PCB_MAT_TABLETOP,
    );
    shell.finalize_bounds(Vec3::ZERO, Vec3::ZERO);
    let hit = shell
        .raycast_down(Vec3::new(1.0, 4.0, -0.5), 5.0, PCB_MAT_TABLETOP)
        .expect("overridden tabletop hit");
    assert!((hit.point.y - 3.0).abs() < 1e-4);
}
