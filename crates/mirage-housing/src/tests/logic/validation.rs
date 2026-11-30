use glam::{Mat4, Vec3};

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbMesh, PcbTriangle,
    raycast_triangles,
};
use crate::catalog::HousingCatalog;
use crate::catalog::types::{
    FurnitureEntry, HousingPileLimitRow, PlacementCategory, SpecialBehavior,
};
use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
use crate::editor::validation::{
    SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationSeverity,
    pile_rects_overlap_2d, special_category_cap, validate_objects, validate_preset,
    validate_single_candidate,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ObjectId, ZoneScope};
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

fn make_entry(
    catalog_id: u16,
    category: PlacementCategory,
    special: SpecialBehavior,
    pile_limit_id: u8,
) -> FurnitureEntry {
    FurnitureEntry {
        domain: category.scope(),
        catalog_id,
        item_id: 20_000 + u32::from(catalog_id),
        model_key: catalog_id,
        category,
        sub_tags: 0,
        role_mask: 0,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special,
        pile_limit_id,
        dye_count: 1,
        destroy_on_removal: false,
        allow_storeroom: true,
        icon_id: 0,
        sort_key: catalog_id,
        name: format!("Item {catalog_id}"),
        description: String::new(),
        alias_name: String::new(),
        name_folded: format!("item {catalog_id}"),
        alias_folded: String::new(),
        chosung: String::new(),
    }
}

fn make_placed(id: u64, catalog_id: u16, pos: [f32; 3], yaw: f32) -> PlacedObject {
    PlacedObject {
        id: ObjectId::new(id).expect("non-zero test ObjectId"),
        catalog_id,
        item_id: 20_000 + u32::from(catalog_id),
        transform: Transform3D {
            pos,
            rotation_rad: yaw,
        },
        ..PlacedObject::default()
    }
}

fn make_room_shell() -> ShellCollisionData {
    let tris = vec![
        // Floor at y = 0 covering [-5, 5] x [-5, 5]
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, -5.0),
            v2: Vec3::new(5.0, 0.0, 5.0),
            normal: Vec3::Y,
            material: PCB_MAT_FLOOR,
        },
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, 5.0),
            v2: Vec3::new(-5.0, 0.0, 5.0),
            normal: Vec3::Y,
            material: PCB_MAT_FLOOR,
        },
        // North wall at z = -5, y in [0, 4]
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, -5.0),
            v2: Vec3::new(5.0, 4.0, -5.0),
            normal: Vec3::Z,
            material: PCB_MAT_WALL | PCB_MAT_OBSTACLE,
        },
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 4.0, -5.0),
            v2: Vec3::new(-5.0, 4.0, -5.0),
            normal: Vec3::Z,
            material: PCB_MAT_WALL | PCB_MAT_OBSTACLE,
        },
        // Built-in shelf tabletop at y = 1.0 covering [1, 3] x [-1, 1]
        PcbTriangle {
            v0: Vec3::new(1.0, 1.0, -1.0),
            v1: Vec3::new(3.0, 1.0, -1.0),
            v2: Vec3::new(3.0, 1.0, 1.0),
            normal: Vec3::Y,
            material: PCB_MAT_TABLETOP,
        },
        PcbTriangle {
            v0: Vec3::new(1.0, 1.0, -1.0),
            v1: Vec3::new(3.0, 1.0, 1.0),
            v2: Vec3::new(1.0, 1.0, 1.0),
            normal: Vec3::Y,
            material: PCB_MAT_TABLETOP,
        },
    ];

    ShellCollisionData::from_world_triangles(
        tris,
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(5.0, 4.0, 5.0),
    )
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

#[test]
fn housing_pile_limit_obb_and_vertical_overlap_matrix() {
    let pile_rows = vec![
        HousingPileLimitRow {
            id: 1,
            width_cm: 200,
            depth_cm: 100,
            height_cm: 100,
            compat: [false; 5],
        },
        HousingPileLimitRow {
            id: 2,
            width_cm: 300,
            depth_cm: 60,
            height_cm: 150,
            compat: [false; 5],
        },
        HousingPileLimitRow {
            id: 3,
            width_cm: 200,
            depth_cm: 100,
            height_cm: 100,
            compat: [true, false, false, false, false], // compatible with id=1
        },
    ];
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(
                10,
                PlacementCategory::Floor,
                SpecialBehavior::Aquarium { tier: 1 },
                1,
            ),
            make_entry(20, PlacementCategory::Floor, SpecialBehavior::None, 2),
            make_entry(30, PlacementCategory::Floor, SpecialBehavior::None, 3),
            make_entry(40, PlacementCategory::Floor, SpecialBehavior::None, 0),
        ],
        pile_rows,
    );

    // 1) Cross-shaped 90-degree overlap where no corner lies inside the other rect (edge-edge test)
    assert!(pile_rects_overlap_2d(
        [0.0, 0.0],
        [2.0, 0.2],
        0.0,
        [0.0, 0.0],
        [2.0, 0.2],
        std::f32::consts::FRAC_PI_2,
    ));
    // Separated after 45-degree rotation
    assert!(!pile_rects_overlap_2d(
        [0.0, 0.0],
        [1.0, 0.3],
        0.0,
        [1.6, 0.0],
        [1.0, 0.3],
        std::f32::consts::FRAC_PI_2,
    ));

    // 2) Same-Y overlapping pair -> Error on both
    let overlapping = [
        make_placed(1, 10, [0.0, 0.0, 0.0], 0.0),
        make_placed(2, 20, [0.2, 0.5, 0.0], std::f32::consts::FRAC_PI_2),
    ];
    let rep = validate_objects(
        &overlapping,
        ZoneScope::Interior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert_eq!(rep.error_object_count, 2);
    assert!(rep.issues_for(overlapping[0].id).iter().any(|i| matches!(
        i.kind,
        ValidationIssueKind::PileLimitOverlap { other_id, .. } if other_id == overlapping[1].id
    )));

    // 3) Stacked above height_a (y = 1.05 > 0.0 + 1.00) -> Ok!
    let stacked = [
        make_placed(1, 10, [0.0, 0.0, 0.0], 0.0),
        make_placed(2, 20, [0.0, 1.05, 0.0], 0.0),
    ];
    let rep_stacked = validate_objects(
        &stacked,
        ZoneScope::Interior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert!(!rep_stacked.has_errors());

    // 4) Compatible pile_limit pair (id=1 and id=3 where row3.compat[0] == true) -> Ok!
    let compat_pair = [
        make_placed(1, 10, [0.0, 0.0, 0.0], 0.0),
        make_placed(2, 30, [0.0, 0.0, 0.0], 0.0),
    ];
    let rep_compat = validate_objects(
        &compat_pair,
        ZoneScope::Interior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert!(!rep_compat.has_errors());

    // 5) Normal non-pile items (pile_limit_id == 0) overlapping at exact same coords -> Ok!
    let normal_pair = [
        make_placed(1, 40, [0.0, 0.0, 0.0], 0.0),
        make_placed(2, 40, [0.0, 0.0, 0.0], 0.0),
    ];
    let rep_normal = validate_objects(
        &normal_pair,
        ZoneScope::Interior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert!(!rep_normal.has_errors());
}

#[test]
fn slot_caps_and_special_category_caps_match_758() {
    assert_eq!(HouseSize::Apartment.interior_slot_cap(), 150);
    assert_eq!(HouseSize::FcRoom.interior_slot_cap(), 150);
    assert_eq!(HouseSize::Small.interior_slot_cap(), 300);
    assert_eq!(HouseSize::Medium.interior_slot_cap(), 450);
    assert_eq!(HouseSize::Large.interior_slot_cap(), 600);

    for (size, aq, mq, fp, npc, gp) in [
        (HouseSize::Apartment, 4, 4, 2, 2, 0),
        (HouseSize::FcRoom, 4, 4, 2, 2, 0),
        (HouseSize::Small, 6, 6, 2, 4, 1),
        (HouseSize::Medium, 8, 8, 3, 6, 2),
        (HouseSize::Large, 10, 10, 4, 8, 3),
    ] {
        assert_eq!(special_category_cap(size, SpecialCapKind::Aquarium), aq);
        assert_eq!(special_category_cap(size, SpecialCapKind::Mannequin), mq);
        assert_eq!(special_category_cap(size, SpecialCapKind::Flowerpot), fp);
        assert_eq!(special_category_cap(size, SpecialCapKind::NpcPermit), npc);
        assert_eq!(special_category_cap(size, SpecialCapKind::GardenPatch), gp);
        assert_eq!(special_category_cap(size, SpecialCapKind::Orchestrion), 1);
        assert_eq!(special_category_cap(size, SpecialCapKind::MessageBook), 1);
        assert_eq!(
            special_category_cap(size, SpecialCapKind::AetherialWheel),
            1
        );
        assert_eq!(special_category_cap(size, SpecialCapKind::TripleTriad), 1);
        assert_eq!(special_category_cap(size, SpecialCapKind::ChocoboStable), 1);
    }

    // Special category cap: 5 aquariums in Apartment (limit 4) + 2 orchestrions (limit 1)
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(
                100,
                PlacementCategory::Floor,
                SpecialBehavior::Aquarium { tier: 1 },
                0,
            ),
            make_entry(
                101,
                PlacementCategory::Floor,
                SpecialBehavior::Orchestrion,
                0,
            ),
        ],
        Vec::new(),
    );
    let objs = vec![
        make_placed(1, 100, [-2.0, 0.0, 0.0], 0.0),
        make_placed(2, 100, [-1.0, 0.0, 0.0], 0.0),
        make_placed(3, 100, [0.0, 0.0, 0.0], 0.0),
        make_placed(4, 100, [1.0, 0.0, 0.0], 0.0),
        make_placed(5, 100, [2.0, 0.0, 0.0], 0.0),
        make_placed(6, 101, [0.0, 0.0, 2.0], 0.0),
        make_placed(7, 101, [1.0, 0.0, 2.0], 0.0),
    ];
    let cap_rep = validate_objects(
        &objs,
        ZoneScope::Interior,
        HouseSize::Apartment,
        Some(&catalog),
        None,
    );
    assert_eq!(cap_rep.error_object_count, 2);
    assert_eq!(cap_rep.summary_violation_count(), 2);
    assert_eq!(cap_rep.severity_for(objs[3].id), ValidationSeverity::Ok);
    assert_eq!(cap_rep.severity_for(objs[4].id), ValidationSeverity::Error);
    assert_eq!(cap_rep.severity_for(objs[5].id), ValidationSeverity::Ok);
    assert_eq!(cap_rep.severity_for(objs[6].id), ValidationSeverity::Error);
}

#[test]
fn total_slot_limit_is_global_only_even_with_per_object_error() {
    let mut doc = PresetDocument::new_blank(
        PresetId::new("cap-test").unwrap(),
        "Cap Test".to_owned(),
        HouseSize::Apartment,
        HousingDistrict::Mist,
        1,
    );
    for i in 1..=151u64 {
        doc.interior
            .furniture
            .push(make_placed(i, 1, [0.0, 0.0, 0.0], 0.0));
    }
    let rep = validate_preset(&doc, ZoneScope::Interior, None, None);
    assert!(rep.has_errors());
    assert_eq!(rep.error_object_count, 0);
    assert!(rep.per_object.is_empty());
    assert_eq!(
        rep.global_issues,
        vec![ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::TotalSlotLimitExceeded {
                used: 151,
                limit: 150,
            },
        }]
    );
    assert_eq!(
        rep.severity_for(ObjectId::new(150).unwrap()),
        ValidationSeverity::Ok
    );
    assert_eq!(
        rep.severity_for(ObjectId::new(151).unwrap()),
        ValidationSeverity::Ok
    );
    assert_eq!(rep.summary_violation_count(), 1);

    doc.interior.furniture[0].transform.pos = [500.0, 0.0, 0.0];
    let combined = validate_preset(&doc, ZoneScope::Interior, None, None);
    assert_eq!(combined.error_object_count, 1);
    assert_eq!(combined.summary_violation_count(), 2);
    assert_eq!(
        combined.severity_for(ObjectId::new(1).unwrap()),
        ValidationSeverity::Error
    );
    assert_eq!(
        combined.severity_for(ObjectId::new(151).unwrap()),
        ValidationSeverity::Ok
    );
}

#[test]
fn retail_binary_ox_allows_float_wall_clip_void_and_clusters_within_50m() {
    let shell = make_room_shell();
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(1, PlacementCategory::Floor, SpecialBehavior::None, 0),
            make_entry(2, PlacementCategory::Tabletop, SpecialBehavior::None, 0),
            make_entry(3, PlacementCategory::WallMounted, SpecialBehavior::None, 0),
            make_entry(
                4,
                PlacementCategory::OutdoorFurnishing,
                SpecialBehavior::None,
                0,
            ),
        ],
        Vec::new(),
    );

    let grounded = make_placed(1, 1, [0.0, 0.0, 0.0], 0.0);
    let low_float = make_placed(2, 1, [0.0, 0.18, 0.0], 0.0);
    let high_float = make_placed(3, 1, [0.0, 1.80, 0.0], 0.0);
    let wall_clip = make_placed(4, 1, [0.0, 0.0, -4.95], 0.0);
    let tt_on_shelf = make_placed(5, 2, [2.0, 1.0, 0.0], 0.0);
    let tt_low_floor = make_placed(6, 2, [-2.0, 0.12, 0.0], 0.0);
    let out_of_bounds = make_placed(7, 1, [55.0, 0.0, 0.0], 0.0);
    let wrong_scope = make_placed(8, 4, [0.0, 0.0, 0.0], 0.0);
    let invalid_tf = make_placed(9, 1, [f32::NAN, 0.0, 0.0], 0.0);
    let unattached_wall = make_placed(10, 3, [0.0, 1.5, 0.0], 0.0);
    let void_build = make_placed(11, 1, [20.0, 0.0, 0.0], 0.0);

    let all = vec![
        grounded.clone(),
        low_float.clone(),
        high_float.clone(),
        wall_clip.clone(),
        tt_on_shelf.clone(),
        tt_low_floor.clone(),
        out_of_bounds.clone(),
        wrong_scope.clone(),
        invalid_tf.clone(),
        unattached_wall.clone(),
        void_build.clone(),
    ];

    let rep = validate_objects(
        &all,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert_eq!(rep.severity_for(grounded.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(low_float.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(high_float.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(wall_clip.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(tt_on_shelf.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(tt_low_floor.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(unattached_wall.id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(void_build.id), ValidationSeverity::Ok);
    assert_eq!(
        rep.severity_for(out_of_bounds.id),
        ValidationSeverity::Error
    );
    assert_eq!(rep.severity_for(wrong_scope.id), ValidationSeverity::Error);
    assert_eq!(rep.severity_for(invalid_tf.id), ValidationSeverity::Error);

    let ext_high = [make_placed(1, 4, [0.0, 7.5, 0.0], 0.0)];
    let ext_rep = validate_objects(
        &ext_high,
        ZoneScope::Exterior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert_eq!(
        ext_rep.severity_for(ext_high[0].id),
        ValidationSeverity::Error
    );
}

#[test]
fn dense_cluster_is_ok_and_single_candidate_checks_retail_errors() {
    let shell = make_room_shell();
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(1, PlacementCategory::Floor, SpecialBehavior::None, 0),
            make_entry(2, PlacementCategory::Tabletop, SpecialBehavior::None, 0),
        ],
        Vec::new(),
    );

    let mut cluster: Vec<PlacedObject> = (1..=10u64)
        .map(|i| make_placed(i, 2, [2.0, 1.0, 0.0], 0.0))
        .collect();
    let rep10 = validate_objects(
        &cluster,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert!(!rep10.has_errors());

    let candidate_ok = make_placed(99, 1, [0.0, 1.5, 0.0], 0.0);
    let cand_ok_val = validate_single_candidate(
        &candidate_ok,
        &cluster,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert!(cand_ok_val.is_ok());

    let candidate_err = make_placed(100, 1, [55.0, 0.0, 0.0], 0.0);
    let cand_err_val = validate_single_candidate(
        &candidate_err,
        &cluster,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert!(cand_err_val.has_error());

    let candidate_11 = make_placed(11, 2, [2.05, 1.0, 0.0], 0.0);
    let cand_val = validate_single_candidate(
        &candidate_11,
        &cluster,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert!(cand_val.is_ok());

    cluster.push(candidate_11);
    let rep11 = validate_objects(
        &cluster,
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&catalog),
        Some(&shell),
    );
    assert!(!rep11.has_errors());
}

#[test]
fn exterior_bounds_and_yard_special_caps_match_retail() {
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(
                10,
                PlacementCategory::OutdoorFurnishing,
                SpecialBehavior::GardenPatch,
                0,
            ),
            make_entry(
                11,
                PlacementCategory::OutdoorFurnishing,
                SpecialBehavior::ChocoboStable,
                0,
            ),
        ],
        Vec::new(),
    );

    // Large plot is 40m x 48m (|X| <= 20, |Z| <= 24, |Y| <= 7.0)
    let ok_l = make_placed(1, 10, [19.5, 6.5, 23.5], 0.0);
    let bad_x_l = make_placed(2, 10, [20.5, 0.0, 0.0], 0.0);
    let bad_y_l = make_placed(3, 10, [0.0, 7.5, 0.0], 0.0);
    let bad_s = make_placed(4, 10, [12.5, 0.0, 0.0], 0.0);

    let rep_l = validate_objects(
        &[ok_l, bad_x_l, bad_y_l],
        ZoneScope::Exterior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert_eq!(
        rep_l.severity_for(ObjectId::new(1).unwrap()),
        ValidationSeverity::Ok
    );
    assert!(
        rep_l
            .issues_for(ObjectId::new(2).unwrap())
            .iter()
            .any(|i| { matches!(i.kind, ValidationIssueKind::OutOfBounds { .. }) })
    );
    assert!(
        rep_l
            .issues_for(ObjectId::new(3).unwrap())
            .iter()
            .any(|i| { matches!(i.kind, ValidationIssueKind::OutOfBounds { .. }) })
    );

    let rep_s = validate_objects(
        &[bad_s],
        ZoneScope::Exterior,
        HouseSize::Small,
        Some(&catalog),
        None,
    );
    assert_eq!(
        rep_s.severity_for(ObjectId::new(4).unwrap()),
        ValidationSeverity::Error
    );

    // ChocoboStable cap is 1 regardless of house size; GardenPatch cap is 1/2/3.
    let stables = [
        make_placed(10, 11, [1.0, 0.0, 1.0], 0.0),
        make_placed(11, 11, [3.0, 0.0, 1.0], 0.0),
    ];
    let stable_rep = validate_objects(
        &stables,
        ZoneScope::Exterior,
        HouseSize::Large,
        Some(&catalog),
        None,
    );
    assert_eq!(
        stable_rep.severity_for(ObjectId::new(10).unwrap()),
        ValidationSeverity::Ok
    );
    assert_eq!(
        stable_rep.severity_for(ObjectId::new(11).unwrap()),
        ValidationSeverity::Error
    );
}

fn make_tri(v0: Vec3, v1: Vec3, v2: Vec3, material: u64) -> PcbTriangle {
    PcbTriangle {
        v0,
        v1,
        v2,
        normal: (v1 - v0).cross(v2 - v0).normalize_or_zero(),
        material,
    }
}

fn make_yard_shell() -> ShellCollisionData {
    // Yard floor at y = 0 spanning [-15, 15] x [-15, 15] and an obstacle wall at z = -5.0.
    let tris = vec![
        make_tri(
            Vec3::new(-15.0, 0.0, -15.0),
            Vec3::new(15.0, 0.0, -15.0),
            Vec3::new(15.0, 0.0, 15.0),
            PCB_MAT_FLOOR,
        ),
        make_tri(
            Vec3::new(-15.0, 0.0, -15.0),
            Vec3::new(15.0, 0.0, 15.0),
            Vec3::new(-15.0, 0.0, 15.0),
            PCB_MAT_FLOOR,
        ),
        make_tri(
            Vec3::new(-15.0, 0.0, -5.0),
            Vec3::new(15.0, 0.0, -5.0),
            Vec3::new(15.0, 4.0, -5.0),
            PCB_MAT_OBSTACLE,
        ),
        make_tri(
            Vec3::new(-15.0, 0.0, -5.0),
            Vec3::new(15.0, 4.0, -5.0),
            Vec3::new(-15.0, 4.0, -5.0),
            PCB_MAT_OBSTACLE,
        ),
    ];
    ShellCollisionData::from_world_triangles(
        tris,
        Vec3::new(-15.0, 0.0, -15.0),
        Vec3::new(15.0, 4.0, 15.0),
    )
}

#[test]
fn exterior_retail_ox_allows_float_and_obstacle_clip_only_rejects_oob() {
    let yard_shell = make_yard_shell();
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![make_entry(
            10,
            PlacementCategory::OutdoorFurnishing,
            SpecialBehavior::None,
            0,
        )],
        Vec::new(),
    );

    let grounded = make_placed(1, 10, [0.0, 0.0, 0.0], 0.0);
    let low_float = make_placed(2, 10, [0.0, 0.15, 0.0], 0.0);
    let high_float = make_placed(3, 10, [0.0, 1.50, 0.0], 0.0);
    let obstacle_clip = make_placed(4, 10, [0.0, 0.0, -4.95], 0.0);
    let out_of_bounds = make_placed(5, 10, [16.5, 0.0, 0.0], 0.0);
    let objs = [
        grounded,
        low_float,
        high_float,
        obstacle_clip,
        out_of_bounds,
    ];

    let rep = validate_objects(
        &objs,
        ZoneScope::Exterior,
        HouseSize::Large,
        Some(&catalog),
        Some(&yard_shell),
    );
    assert_eq!(rep.severity_for(objs[0].id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(objs[1].id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(objs[2].id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(objs[3].id), ValidationSeverity::Ok);
    assert_eq!(rep.severity_for(objs[4].id), ValidationSeverity::Error);
}

#[test]
fn stage2_old_preset_reports_ambiguous_catalog_number_with_conflicting_item_metadata() {
    let mut indoor = make_entry(1, PlacementCategory::Floor, SpecialBehavior::None, 0);
    indoor.item_id = 6601;
    let mut yard = make_entry(
        1,
        PlacementCategory::OutdoorFurnishing,
        SpecialBehavior::None,
        0,
    );
    yard.item_id = 6686;
    let cat = HousingCatalog::from_furniture_and_pile_limits(vec![indoor, yard], vec![]);
    let mut obj = make_placed(1, 1, [0.0; 3], 0.0);
    obj.item_id = 6601;
    let issues = validate_single_candidate(
        &obj,
        &[],
        ZoneScope::Exterior,
        HouseSize::Small,
        Some(&cat),
        None,
    );
    assert!(issues.issues.iter().any(|issue| matches!(
        issue.kind,
        ValidationIssueKind::ItemIdMismatch {
            catalog_id: 1,
            stored: 6601,
            expected: 6686
        }
    )));
    assert_eq!(obj.item_id, 6601);
}

#[test]
fn missing_catalog_placeholder_skips_false_item_id_mismatch_and_wrong_scope() {
    let mut in_entry = make_entry(1, PlacementCategory::Floor, SpecialBehavior::None, 0);
    in_entry.item_id = 6601;
    let cat = HousingCatalog::from_furniture_and_pile_limits(vec![in_entry], vec![]);

    let mut missing = make_placed(1, 0, [0.0; 3], 0.0);
    missing.item_id = 999_999;
    let issues = validate_single_candidate(
        &missing,
        &[],
        ZoneScope::Interior,
        HouseSize::Small,
        Some(&cat),
        None,
    );
    assert!(
        !issues.issues.iter().any(|issue| matches!(
            issue.kind,
            ValidationIssueKind::ItemIdMismatch { .. } | ValidationIssueKind::WrongScope { .. }
        )),
        "missing catalog placeholders must not emit ItemIdMismatch or WrongScope: {:?}",
        issues.issues
    );
}

#[test]
fn external_rmp_preset_preserves_out_of_bounds_transforms_without_auto_snap() {
    use crate::editor::document::PresetSource;
    use crate::editor::makeplace::PresetInput;

    let mut in_entry = make_entry(1, PlacementCategory::Floor, SpecialBehavior::None, 0);
    in_entry.item_id = 6601;
    let mut ext_entry = make_entry(
        2,
        PlacementCategory::OutdoorFurnishing,
        SpecialBehavior::None,
        0,
    );
    ext_entry.item_id = 6686;
    let catalog = HousingCatalog::from_furniture_and_pile_limits(vec![in_entry, ext_entry], vec![]);

    let raw = r#"{
        "houseSize": "Large",
        "interiorScale": 100.0,
        "exteriorScale": 100.0,
        "interiorFurniture": [
            {
                "itemId": 6601,
                "name": "",
                "transform": {
                    "location": [6250.0, -350.0, 125.0],
                    "rotation": [0.0, 0.0, 0.0, 1.0],
                    "scale": [1.0, 1.0, 1.0]
                }
            }
        ],
        "exteriorFurniture": [
            {
                "itemId": 6686,
                "name": "",
                "transform": {
                    "location": [0.0, 0.0, 950.0],
                    "rotation": [0.0, 0.0, 0.0, 1.0],
                    "scale": [1.0, 1.0, 1.0]
                }
            }
        ]
    }"#;
    let input = PresetInput::parse(raw, Some("rmp_oob")).expect("parse RMP JSON");
    let doc = input
        .resolve(Some(&catalog))
        .expect("resolve PresetDocument");
    assert_eq!(doc.meta.source, Some(PresetSource::ImportedFile));

    let in_obj = &doc.interior.furniture[0];
    assert_eq!(in_obj.transform.pos, [62.5, 1.25, -3.5]);
    let ext_obj = &doc.exterior.as_ref().expect("exterior section").furniture[0];
    assert_eq!(ext_obj.transform.pos, [0.0, 9.5, 0.0]);

    let int_rep = validate_preset(&doc, ZoneScope::Interior, Some(&catalog), None);
    assert_eq!(int_rep.severity_for(in_obj.id), ValidationSeverity::Error);
    assert!(
        int_rep
            .issues_for(in_obj.id)
            .iter()
            .any(|i| matches!(i.kind, ValidationIssueKind::OutOfBounds { .. }))
    );

    let ext_rep = validate_preset(&doc, ZoneScope::Exterior, Some(&catalog), None);
    assert_eq!(ext_rep.severity_for(ext_obj.id), ValidationSeverity::Error);
    assert!(
        ext_rep
            .issues_for(ext_obj.id)
            .iter()
            .any(|i| matches!(i.kind, ValidationIssueKind::OutOfBounds { .. }))
    );
}
