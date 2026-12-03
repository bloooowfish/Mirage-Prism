use glam::Vec3;

use super::{make_entry, make_placed, make_room_shell};
use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PcbTriangle};
use crate::catalog::HousingCatalog;
use crate::catalog::types::{PlacementCategory, SpecialBehavior};
use crate::editor::document::PlacedObject;
use crate::editor::validation::{
    ValidationIssueKind, ValidationSeverity, validate_objects, validate_preset,
    validate_single_candidate,
};
use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::scene::collision::ShellCollisionData;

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
