use super::{make_entry, make_placed};
use crate::catalog::HousingCatalog;
use crate::catalog::types::{HousingPileLimitRow, PlacementCategory, SpecialBehavior};
use crate::editor::document::{PresetDocument, PresetId};
use crate::editor::validation::{
    SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationSeverity,
    pile_rects_overlap_2d, special_category_cap, validate_objects, validate_preset,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ObjectId, ZoneScope};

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
