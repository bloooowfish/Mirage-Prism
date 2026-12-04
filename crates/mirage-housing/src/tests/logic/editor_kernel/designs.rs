use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::path::PathBuf;

use super::helpers::{
    assert_transform_close, blank_session, make_placed_for_design, sample_aquarium_data,
    temp_design_repo_root,
};
use crate::editor::BudgetPolicy;
use crate::editor::delta::SceneDelta;
use crate::editor::designs::{
    CUSTOM_DESIGN_SCHEMA_VERSION, CustomDesign, DESIGNS_DIR_NAME, DesignRepository,
    build_design_from_objects, instantiate_design_item_transform,
};
use crate::editor::document::{PlacedObject, PresetId, Transform3D};
use crate::editor::selection::SelectionMode;
use crate::housing_scene::ids::{HouseSize, ZoneScope};

#[test]
fn custom_design_pivot_extraction_and_summary() {
    let empty_id = PresetId::new("empty-check").unwrap();
    assert!(
        build_design_from_objects(
            empty_id,
            "Empty".to_owned(),
            ZoneScope::Interior,
            &[],
            1_700_000_000_000,
        )
        .is_err()
    );

    let custom_data = sample_aquarium_data();
    let mut a = make_placed_for_design(1, 100, 1000, [2.0, 1.0, 4.0], 0.0, 14);
    a.material_item_key = 55;
    a.sgb_state = 2;
    a.object_data = custom_data.clone();
    let objs = [
        a,
        make_placed_for_design(2, 200, 2000, [6.0, 3.0, 4.0], FRAC_PI_2, 27),
        make_placed_for_design(3, 100, 1000, [4.0, 2.0, 7.0], 3.0 * PI, 0),
        make_placed_for_design(4, 300, 3000, [4.0, 4.0, 1.0], -FRAC_PI_4, 5),
        make_placed_for_design(5, 400, 4000, [4.0, 5.0, 4.0], 0.0, 0),
        make_placed_for_design(6, 500, 5000, [4.0, 6.0, 4.0], 0.0, 0),
    ];

    // avg_x = 4.0, min_y = 1.0, avg_z = 4.0
    let design = build_design_from_objects(
        PresetId::new("tea-lounge").unwrap(),
        "  Tea Lounge  ".to_owned(),
        ZoneScope::Interior,
        &objs,
        1_700_000_123_999,
    )
    .unwrap();

    assert_eq!(design.schema_version, CUSTOM_DESIGN_SCHEMA_VERSION);
    assert_eq!(design.name, "Tea Lounge");
    assert_eq!(design.created_at_unix, 1_700_000_123);
    assert_eq!(design.updated_at_unix, 1_700_000_123);
    assert_eq!(design.items[0].rel_pos, [-2.0, 0.0, 0.0]);
    assert_eq!(design.items[1].rel_pos, [2.0, 2.0, 0.0]);
    assert_eq!(design.items[2].rel_pos, [0.0, 1.0, 3.0]);
    assert!((design.items[2].rel_rotation_rad - PI).abs() < 1e-5);
    assert_eq!(design.items[0].material_item_key, 55);
    assert_eq!(design.items[0].sgb_state, 2);
    assert_eq!(design.items[0].object_data, custom_data);

    let summary = design.summary();
    assert_eq!(summary.item_count, 6);
    assert_eq!(summary.preview_catalog_ids, vec![100, 200, 300, 400]);
}

#[test]
fn custom_design_instantiation_rotation_90_and_180_deg() {
    let objs = [
        make_placed_for_design(1, 100, 1000, [2.0, 1.0, 4.0], 0.0, 14),
        make_placed_for_design(2, 200, 2000, [6.0, 3.0, 4.0], FRAC_PI_2, 27),
        make_placed_for_design(3, 300, 3000, [4.0, 2.0, 7.0], 0.0, 0),
        make_placed_for_design(4, 400, 4000, [4.0, 2.0, 1.0], 0.0, 0),
    ];
    let design = build_design_from_objects(
        PresetId::new("rot-test").unwrap(),
        "Rot Test".to_owned(),
        ZoneScope::Interior,
        &objs,
        1_700_000_000_000,
    )
    .unwrap();

    let anchor = [10.0, 0.5, -5.0];
    // +90° (+Y right-handed): (-2,0,0)->(0,0,+2); (2,2,0)->(0,2,-2); (0,1,3)->(+3,1,0)
    assert_transform_close(
        instantiate_design_item_transform(&design.items[0], anchor, FRAC_PI_2),
        Transform3D {
            pos: [10.0, 0.5, -3.0],
            rotation_rad: FRAC_PI_2,
        },
    );
    assert_transform_close(
        instantiate_design_item_transform(&design.items[1], anchor, FRAC_PI_2),
        Transform3D {
            pos: [10.0, 2.5, -7.0],
            rotation_rad: PI,
        },
    );
    assert_transform_close(
        instantiate_design_item_transform(&design.items[2], anchor, FRAC_PI_2),
        Transform3D {
            pos: [13.0, 1.5, -5.0],
            rotation_rad: FRAC_PI_2,
        },
    );

    // 180° (+Y): (-2,0,0)->(+2,0,0); (2,2,0)->(-2,2,0)
    assert_transform_close(
        instantiate_design_item_transform(&design.items[0], anchor, PI),
        Transform3D {
            pos: [12.0, 0.5, -5.0],
            rotation_rad: PI,
        },
    );
    assert_transform_close(
        instantiate_design_item_transform(&design.items[1], anchor, PI),
        Transform3D {
            pos: [8.0, 2.5, -5.0],
            rotation_rad: -FRAC_PI_2,
        },
    );
}

#[test]
fn design_repository_list_filter_sort_unique_ids_and_corrupt_tolerance() {
    let presets_root = temp_design_repo_root("design_list");
    let repo = DesignRepository::open(&presets_root);
    assert_eq!(repo.root(), presets_root.join(DESIGNS_DIR_NAME));
    assert!(repo.list(None).is_empty());

    let objs = [
        make_placed_for_design(1, 10, 100, [0.0, 0.0, 0.0], 0.0, 3),
        make_placed_for_design(2, 20, 200, [2.0, 1.0, 0.0], 0.5, 4),
    ];
    let id1 = repo.allocate_unique_id("Cozy Loft");
    assert_eq!(id1.as_str(), "cozy-loft");
    let d1 = build_design_from_objects(
        id1.clone(),
        "Cozy Loft".to_owned(),
        ZoneScope::Interior,
        &objs,
        1_700_000_100_000,
    )
    .unwrap();
    assert!(repo.save(&d1).unwrap().is_file());
    assert_eq!(repo.load(&id1).unwrap(), d1);

    let id2 = repo.allocate_unique_id("Cozy Loft");
    assert_eq!(id2.as_str(), "cozy-loft-2");
    let d2 = build_design_from_objects(
        id2.clone(),
        "Garden Arch".to_owned(),
        ZoneScope::Exterior,
        &objs[..1],
        1_700_000_200_000,
    )
    .unwrap();
    repo.save(&d2).unwrap();
    assert_eq!(repo.allocate_unique_id("Cozy Loft").as_str(), "cozy-loft-3");

    let id3 = repo.allocate_unique_id("Alpha Counter");
    let d3 = build_design_from_objects(
        id3.clone(),
        "Alpha Counter".to_owned(),
        ZoneScope::Interior,
        &objs,
        1_700_000_200_000,
    )
    .unwrap();
    repo.save(&d3).unwrap();

    // Corrupt JSON and temp files are ignored gracefully.
    std::fs::write(repo.root().join("corrupt.json"), b"{not valid json").unwrap();
    std::fs::write(repo.root().join("orphan.json.tmp.1.1"), b"{}").unwrap();

    let all: Vec<PresetId> = repo.list(None).into_iter().map(|s| s.id).collect();
    assert_eq!(all, vec![id3.clone(), id2.clone(), id1.clone()]);
    assert_eq!(repo.list(Some(ZoneScope::Interior)).len(), 2);
    let ext = repo.list(Some(ZoneScope::Exterior));
    assert_eq!(ext.len(), 1);
    assert_eq!(ext[0].id, id2);

    let _ = std::fs::remove_dir_all(&presets_root);
}

#[test]
fn design_repository_rename_overwrite_and_delete() {
    let presets_root = temp_design_repo_root("design_crud");
    let repo = DesignRepository::open(&presets_root);
    let id = repo.allocate_unique_id("Dining Set");
    let orig_objs = [
        make_placed_for_design(1, 10, 100, [0.0, 0.0, 0.0], 0.0, 3),
        make_placed_for_design(2, 20, 200, [2.0, 1.0, 0.0], 0.5, 4),
    ];
    let d1 = build_design_from_objects(
        id.clone(),
        "Dining Set".to_owned(),
        ZoneScope::Interior,
        &orig_objs,
        1_700_000_100_000,
    )
    .unwrap();
    repo.save(&d1).unwrap();

    assert!(repo.rename(&id, "   ", 1_700_000_300).is_err());
    let renamed = repo.rename(&id, "  Reading Nook  ", 1_700_000_300).unwrap();
    assert_eq!(renamed.name, "Reading Nook");
    assert_eq!(renamed.created_at_unix, 1_700_000_100);
    assert_eq!(renamed.updated_at_unix, 1_700_000_300);
    assert_eq!(repo.load(&id).unwrap().name, "Reading Nook");

    assert!(
        repo.overwrite_items(&id, ZoneScope::Interior, &[], 1_700_000_400_000)
            .is_err()
    );
    assert_eq!(repo.load(&id).unwrap().items.len(), 2);

    let new_objs = [
        make_placed_for_design(10, 77, 770, [1.0, 2.0, 3.0], 0.2, 9),
        make_placed_for_design(11, 88, 880, [3.0, 2.0, 3.0], 0.4, 10),
        make_placed_for_design(12, 99, 990, [2.0, 5.0, 3.0], 0.6, 11),
    ];
    let overwritten = repo
        .overwrite_items(&id, d1.scope, &new_objs, 1_700_000_500_000)
        .unwrap();
    assert_eq!(overwritten.name, "Reading Nook");
    assert_eq!(overwritten.created_at_unix, 1_700_000_100);
    assert_eq!(overwritten.updated_at_unix, 1_700_000_500);
    assert_eq!(overwritten.items.len(), 3);
    assert_eq!(repo.load(&id).unwrap(), overwritten);
    // Overwrite keeps the previous version in the designs trash folder.
    let trash_files = || -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(repo.trash_dir())
            .map(|it| it.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        files
    };
    assert_eq!(trash_files().len(), 1);

    // Delete is a soft delete: the file moves to the trash folder, gets a
    // fresh name instead of replacing the backup, and leaves the listing.
    let moved_to = repo.delete(&id).unwrap();
    assert!(moved_to.starts_with(repo.trash_dir()));
    assert!(moved_to.is_file());
    assert_eq!(trash_files().len(), 2);
    assert!(repo.load(&id).is_err());
    assert!(repo.list(None).is_empty());

    let _ = std::fs::remove_dir_all(&presets_root);
}

#[test]
fn spawn_design_group_preserving_and_single_undo_redo() {
    let mut session = blank_session(HouseSize::Large);
    let (existing_id, _) = session
        .spawn_object(5, 50, Transform3D::default(), 10)
        .unwrap();
    session.select(&[existing_id], SelectionMode::Replace, true);

    let mut item_a = make_placed_for_design(1, 301, 3010, [0.0, 1.0, 0.0], 0.0, 19);
    item_a.material_item_key = 42;
    item_a.sgb_state = 1;
    item_a.object_data = sample_aquarium_data();
    let multi_design = build_design_from_objects(
        PresetId::new("aquarium-wall").unwrap(),
        "Aquarium Wall".to_owned(),
        ZoneScope::Interior,
        &[
            item_a,
            make_placed_for_design(2, 302, 3020, [2.0, 3.0, 0.0], FRAC_PI_2, 31),
            make_placed_for_design(3, 303, 3030, [1.0, 1.0, 3.0], -FRAC_PI_4, 0),
        ],
        200_000,
    )
    .unwrap();

    let doc_before = session.document.clone();
    let sel_before = session.selection.clone();
    let anchor = [5.0, 0.0, -4.0];
    let (ids, gid_opt, deltas) = session
        .spawn_design(&multi_design, anchor, FRAC_PI_2, 40)
        .unwrap();
    let gid = gid_opt.expect("multi-item design must create an ObjectGroup");
    assert_eq!(ids.len(), 3);
    assert_eq!(deltas.len(), 3);
    assert!(deltas.iter().all(|d| matches!(d, SceneDelta::AddObject(_))));
    assert_eq!(session.selection.ordered_ids(), ids.as_slice());

    let grp = &session.document.interior.groups[0];
    assert_eq!(grp.id, gid);
    assert_eq!(grp.name, "Aquarium Wall");
    assert!(!grp.locked && !grp.collapsed && !grp.hidden);

    for (id, src) in ids.iter().zip(&multi_design.items) {
        let obj = session
            .document
            .interior
            .furniture
            .iter()
            .find(|o| o.id == *id)
            .unwrap();
        assert_eq!(obj.group_id, Some(gid));
        assert_eq!(
            (
                obj.catalog_id,
                obj.item_id,
                obj.stain,
                obj.material_item_key,
                obj.sgb_state
            ),
            (
                src.catalog_id,
                src.item_id,
                src.stain,
                src.material_item_key,
                src.sgb_state
            )
        );
        assert_eq!(obj.object_data, src.object_data);
        assert_transform_close(
            obj.transform,
            instantiate_design_item_transform(src, anchor, FRAC_PI_2),
        );
    }

    let doc_after = session.document.clone();
    let sel_after = session.selection.clone();

    let undo_deltas = session.undo().unwrap();
    assert_eq!(undo_deltas.len(), 3);
    assert_eq!(
        session.document.interior.furniture,
        doc_before.interior.furniture
    );
    assert!(session.document.interior.groups.is_empty());
    assert_eq!(session.selection, sel_before);

    let redo_deltas = session.redo().unwrap();
    assert_eq!(redo_deltas.len(), 3);
    assert_eq!(session.document, doc_after);
    assert_eq!(session.selection, sel_after);
}

#[test]
fn spawn_design_empty_single_item_and_atomic_slot_limit() {
    let mut session = blank_session(HouseSize::Apartment);
    let empty_design = CustomDesign {
        schema_version: CUSTOM_DESIGN_SCHEMA_VERSION,
        id: PresetId::new("empty").unwrap(),
        name: "Empty".to_owned(),
        scope: ZoneScope::Interior,
        created_at_unix: 1,
        updated_at_unix: 1,
        items: Vec::new(),
    };
    let doc_before_empty = session.document.clone();
    assert!(
        session
            .spawn_design(&empty_design, [0.0; 3], 0.0, 10)
            .is_err()
    );
    assert_eq!(session.document, doc_before_empty);

    // Single-item design creates no ObjectGroup.
    let single_design = build_design_from_objects(
        PresetId::new("lamp").unwrap(),
        "Solo Lamp".to_owned(),
        ZoneScope::Interior,
        &[make_placed_for_design(1, 11, 110, [1.0, 2.0, 3.0], 0.25, 8)],
        100_000,
    )
    .unwrap();
    let (single_ids, single_gid, single_deltas) = session
        .spawn_design(&single_design, [4.0, 1.0, -2.0], 0.0, 20)
        .unwrap();
    assert_eq!(single_ids.len(), 1);
    assert_eq!(single_gid, None);
    assert!(matches!(
        single_deltas.as_slice(),
        [SceneDelta::AddObject(_)]
    ));
    assert!(session.document.interior.groups.is_empty());

    // EnforceLimit fails atomically without partial writes at 148/150 for a 3-item design.
    session.budget_policy = BudgetPolicy::EnforceLimit;
    while session.document.interior.furniture.len() < 148 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    let trio = build_design_from_objects(
        PresetId::new("trio").unwrap(),
        "Trio".to_owned(),
        ZoneScope::Interior,
        &[
            make_placed_for_design(1, 50, 500, [0.0, 0.0, 0.0], 0.0, 0),
            make_placed_for_design(2, 51, 510, [1.0, 0.0, 0.0], 0.0, 0),
            make_placed_for_design(3, 52, 520, [2.0, 0.0, 0.0], 0.0, 0),
        ],
        200_000,
    )
    .unwrap();
    let snap_doc = session.document.clone();
    let snap_sel = session.selection.clone();
    let snap_rev = session.history.current_revision();
    assert!(session.spawn_design(&trio, [0.0; 3], 0.0, 30).is_err());
    assert_eq!(session.document, snap_doc);
    assert_eq!(session.selection, snap_sel);
    assert_eq!(session.history.current_revision(), snap_rev);

    // Exact-fit 2-item design succeeds at 148/150.
    let pair = build_design_from_objects(
        PresetId::new("pair").unwrap(),
        "Pair".to_owned(),
        ZoneScope::Interior,
        &[
            make_placed_for_design(1, 50, 500, [0.0, 0.0, 0.0], 0.0, 0),
            make_placed_for_design(2, 51, 510, [1.0, 0.0, 0.0], 0.0, 0),
        ],
        300_000,
    )
    .unwrap();
    let (pair_ids, pair_gid, _) = session.spawn_design(&pair, [0.0; 3], 0.0, 40).unwrap();
    assert_eq!(pair_ids.len(), 2);
    assert!(pair_gid.is_some());
    assert_eq!(session.document.interior.furniture.len(), 150);
}

#[test]
fn stage2_design_rejects_foreign_scope_before_allocating_group_and_items() {
    let mut session = blank_session(HouseSize::Medium);
    let (id, _) = session
        .spawn_object(1, 6601, Transform3D::default(), 1)
        .unwrap();
    let design = build_design_from_objects(
        PresetId::new("yard-set").unwrap(),
        "Yard set".into(),
        ZoneScope::Exterior,
        &[
            make_placed_for_design(2, 1, 6686, [0.0; 3], 0.0, 0),
            make_placed_for_design(3, 1, 6686, [1.0; 3], 0.0, 0),
        ],
        50,
    )
    .unwrap();
    let before = session.document.clone();
    let revision = session.history.current_revision();
    assert!(
        session
            .spawn_design_with_transforms(&design, &[Transform3D::default(); 2], 2)
            .is_err()
    );
    assert_eq!(session.document, before);
    assert_eq!(session.history.current_revision(), revision);
    assert_eq!(session.selection.primary(), Some(id));
}

#[test]
fn stage2_design_repository_rejects_mismatched_file_identity_without_modifying_source() {
    let temp = temp_design_repo_root("mismatched-design-id");
    let repo = DesignRepository::open(&temp);
    let design = build_design_from_objects(
        PresetId::new("legitimate").unwrap(),
        "Legitimate".into(),
        ZoneScope::Interior,
        &[make_placed_for_design(1, 1, 6601, [0.0; 3], 0.0, 0)],
        1,
    )
    .unwrap();
    let path = repo.save(&design).unwrap();
    let wrong = PresetId::new("wrong").unwrap();
    let other = path.with_file_name("wrong.json");
    let raw = std::fs::read(&path).unwrap();
    std::fs::write(&other, &raw).unwrap();
    let result = repo.load(&wrong);
    let after = std::fs::read(&other).unwrap();
    std::fs::remove_dir_all(&temp).unwrap();
    assert!(result.is_err(), "filename and decoded design id differ");
    assert_eq!(raw, after);
}
