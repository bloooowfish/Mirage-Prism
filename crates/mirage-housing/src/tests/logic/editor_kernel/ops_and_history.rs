use std::f32::consts::FRAC_PI_2;

use super::helpers::{assert_op_roundtrip, blank_session};
use crate::db::{
    AquariumObjectState, FurnitureObjectData, StoredHouseExterior, StoredHouseInterior,
};
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::document::{
    CameraBookmark, EstateShellConfig, ExteriorSection, ObjectGroup, PlacedObject, Transform3D,
};
use crate::editor::history::MAX_UNDO_DEPTH;
use crate::editor::transforms::CoordSpace;
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

#[test]
fn edit_op_object_and_group_variants_round_trip_undo_redo() {
    let mut session = blank_session(HouseSize::Large);
    let obj_id = session.document.allocate_object_id();
    let grp_id = session.document.allocate_group_id();
    let obj = PlacedObject {
        id: obj_id,
        catalog_id: 100,
        item_id: 2000,
        transform: Transform3D {
            pos: [1.0, 0.0, 2.0],
            rotation_rad: 0.25,
        },
        ..PlacedObject::default()
    };

    let d_spawn = assert_op_roundtrip(
        &mut session,
        EditOp::SpawnObjects {
            scope: ZoneScope::Interior,
            objects: vec![obj],
        },
        10,
    );
    assert!(matches!(d_spawn.as_slice(), [SceneDelta::AddObject(_)]));

    let d_tf = assert_op_roundtrip(
        &mut session,
        EditOp::SetTransforms {
            scope: ZoneScope::Interior,
            entries: vec![(
                obj_id,
                Transform3D {
                    pos: [3.0, 1.5, -2.0],
                    rotation_rad: FRAC_PI_2,
                },
            )],
            teleport: true,
        },
        20,
    );
    assert!(matches!(
        d_tf.as_slice(),
        [SceneDelta::SetTransform { teleport: true, .. }]
    ));

    let d_stain = assert_op_roundtrip(
        &mut session,
        EditOp::SetStains {
            scope: ZoneScope::Interior,
            entries: vec![(obj_id, 77)],
        },
        30,
    );
    assert!(matches!(
        d_stain.as_slice(),
        [SceneDelta::SetStain { stain: 77, .. }]
    ));

    let grp = ObjectGroup {
        id: grp_id,
        name: "Wall Set".to_owned(),
        ..ObjectGroup::default()
    };
    assert_op_roundtrip(
        &mut session,
        EditOp::UpsertGroup {
            scope: ZoneScope::Interior,
            group: grp.clone(),
        },
        40,
    );
    let mut renamed = grp;
    renamed.name = "Wall Set Renamed".to_owned();
    assert_op_roundtrip(
        &mut session,
        EditOp::UpsertGroup {
            scope: ZoneScope::Interior,
            group: renamed,
        },
        50,
    );

    let d_flags = assert_op_roundtrip(
        &mut session,
        EditOp::SetEditorFlags {
            scope: ZoneScope::Interior,
            entries: vec![ObjectFlagsPatch {
                id: obj_id,
                locked: Some(true),
                hidden: Some(true),
                vfx_disabled: None,
                label: Some("Desk".to_owned()),
                group_id: Some(Some(grp_id)),
            }],
        },
        60,
    );
    assert!(matches!(
        d_flags.as_slice(),
        [SceneDelta::SetHidden { hidden: true, .. }]
    ));

    assert_op_roundtrip(
        &mut session,
        EditOp::RemoveGroup {
            scope: ZoneScope::Interior,
            id: grp_id,
        },
        70,
    );

    let d_rm = assert_op_roundtrip(
        &mut session,
        EditOp::RemoveObjects {
            scope: ZoneScope::Interior,
            ids: vec![obj_id],
        },
        80,
    );
    assert!(matches!(d_rm.as_slice(), [SceneDelta::RemoveObject { .. }]));
}

#[test]
fn edit_op_environment_fixtures_cameras_and_metadata_round_trip() {
    let mut session = blank_session(HouseSize::Medium);
    session.document.exterior = Some(ExteriorSection::default());

    assert_op_roundtrip(
        &mut session,
        EditOp::SetInteriorFixtures {
            fixtures: Box::new(StoredHouseInterior {
                window_stain: 19,
                ground_walls: 500,
                ..StoredHouseInterior::default()
            }),
        },
        10,
    );
    assert_op_roundtrip(
        &mut session,
        EditOp::SetExteriorFixtures {
            fixtures: Box::new(StoredHouseExterior {
                roof_id: 901,
                fence_stain: 12,
                ..StoredHouseExterior::default()
            }),
        },
        20,
    );
    let d_shell = assert_op_roundtrip(
        &mut session,
        EditOp::SetShellConfig {
            shell: EstateShellConfig {
                active_scope: ZoneScope::Interior,
                size: HouseSize::Large,
                district: HousingDistrict::Shirogane,
                renovation_row_id: 12,
                territory_override: None,
            },
            adjusted_fixtures: Some(Box::new(StoredHouseInterior {
                renovation_row_id: 12,
                ..StoredHouseInterior::default()
            })),
        },
        30,
    );
    assert_eq!(
        d_shell,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged
        }]
    );

    let d_atmo = assert_op_roundtrip(
        &mut session,
        EditOp::SetAtmosphere {
            changes: crate::editor::command::AtmospherePatch {
                light_level: Some(4),
                enable_ssao: Some(false),
                eorzea_hour: Some(21.0),
                weather_id: Some(Some(7)),
            },
        },
        40,
    );
    assert!(matches!(
        d_atmo.as_slice(),
        [SceneDelta::UpdateAtmosphere(_)]
    ));

    let cam = CameraBookmark {
        id: 1,
        name: "Loft".to_owned(),
        pos: [1.0, 2.0, 3.0],
        yaw_rad: 0.4,
        pitch_rad: -0.2,
        hfov_deg: 70.0,
    };
    assert_op_roundtrip(
        &mut session,
        EditOp::UpsertCameraBookmark {
            bookmark: cam.clone(),
        },
        50,
    );
    let mut cam2 = cam;
    cam2.name = "Loft Updated".to_owned();
    assert_op_roundtrip(
        &mut session,
        EditOp::UpsertCameraBookmark { bookmark: cam2 },
        60,
    );
    assert_op_roundtrip(&mut session, EditOp::RemoveCameraBookmark { id: 1 }, 70);

    assert_op_roundtrip(
        &mut session,
        EditOp::SetMetadata {
            name: "Renamed".to_owned(),
            description: "New desc".to_owned(),
            tags: vec!["modern".to_owned()],
        },
        80,
    );
}

#[test]
fn set_custom_data_emits_tier2_replace_object_including_sgb_state_toggle() {
    let mut session = blank_session(HouseSize::Small);
    let (id, _) = session
        .spawn_object(321, 16_930, Transform3D::default(), 100)
        .unwrap();

    let custom = FurnitureObjectData {
        aquarium: Some(AquariumObjectState {
            trim_item_id: 16_935,
            water_param: 2,
            fish_item_ids: [4912, 0, 0, 0],
            fish_params: [1, 0, 0, 0],
        }),
        values: vec![1],
        ..FurnitureObjectData::default()
    };
    let before_custom = session.document.clone();
    let deltas = session
        .set_custom_data(id, 44, 1, custom.clone(), 200)
        .unwrap();
    let after_custom = session.document.clone();
    assert_eq!(deltas.len(), 1);
    match &deltas[0] {
        SceneDelta::ReplaceObject(spec) => {
            assert_eq!(spec.id, id);
            assert_eq!(spec.material_item_key, 44);
            assert_eq!(spec.sgb_state, 1);
            assert_eq!(spec.object_data, custom);
        }
        other => panic!("expected ReplaceObject, got {other:?}"),
    }

    let undo_deltas = session.undo().unwrap();
    assert_eq!(session.document, before_custom);
    match &undo_deltas[0] {
        SceneDelta::ReplaceObject(spec) => {
            assert_eq!(spec.sgb_state, 0);
            assert_eq!(spec.material_item_key, 0);
            assert!(spec.object_data.is_empty());
        }
        other => panic!("expected ReplaceObject on undo, got {other:?}"),
    }
    let redo_deltas = session.redo().unwrap();
    assert_eq!(session.document, after_custom);
    assert!(matches!(
        redo_deltas.as_slice(),
        [SceneDelta::ReplaceObject(spec)] if spec.sgb_state == 1
    ));
}

#[test]
fn interactive_gesture_commit_and_cancel_semantics() {
    let mut session = blank_session(HouseSize::Small);
    let (id, _) = session
        .spawn_object(10, 100, Transform3D::default(), 100)
        .unwrap();
    session.mark_saved();
    let initial_doc = session.document.clone();
    let initial_sel = session.selection.clone();

    // Commit gesture collapses multiple previews into 1 transaction.
    session
        .history
        .begin_gesture("Drag move", &session.selection)
        .unwrap();
    assert!(session.history.gesture_active());
    assert!(!session.history.can_undo());
    assert!(
        session
            .translate_selected([1.0, 0.0, 0.0], CoordSpace::World, false, 110)
            .is_err()
    );

    for x in [1.0, 2.0, 3.5] {
        session
            .history
            .preview_gesture(
                &mut session.document,
                vec![EditOp::SetTransforms {
                    scope: ZoneScope::Interior,
                    entries: vec![(
                        id,
                        Transform3D {
                            pos: [x, 0.0, 0.0],
                            rotation_rad: 0.0,
                        },
                    )],
                    teleport: false,
                }],
            )
            .unwrap();
    }
    assert!(session.is_dirty());
    assert!(
        session
            .history
            .commit_gesture(&session.selection, 150)
            .unwrap()
    );
    assert!(!session.history.gesture_active());
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 3.5);

    // Single undo reverts all 3 preview steps at once.
    session.undo().unwrap();
    assert_eq!(session.document, initial_doc);
    assert!(!session.is_dirty());
    session.redo().unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 3.5);

    // Empty gesture commits nothing.
    session
        .history
        .begin_gesture("No-op drag", &session.selection)
        .unwrap();
    assert!(
        !session
            .history
            .commit_gesture(&session.selection, 200)
            .unwrap()
    );

    // Cancel gesture reverts live preview edits with 0 transactions pushed.
    session.mark_saved();
    let before_cancel = session.document.clone();
    session
        .history
        .begin_gesture("Cancel drag", &session.selection)
        .unwrap();
    session
        .history
        .preview_gesture(
            &mut session.document,
            vec![EditOp::SetTransforms {
                scope: ZoneScope::Interior,
                entries: vec![(
                    id,
                    Transform3D {
                        pos: [9.0, 4.0, -2.0],
                        rotation_rad: 1.0,
                    },
                )],
                teleport: false,
            }],
        )
        .unwrap();
    let cancel_deltas = session
        .history
        .cancel_gesture(&mut session.document, &mut session.selection)
        .unwrap();
    assert!(!cancel_deltas.is_empty());
    assert_eq!(session.document, before_cancel);
    assert_eq!(session.selection, initial_sel);
    assert!(!session.is_dirty());
    assert_eq!(session.history.undo_label(), Some("Drag move"));
}

#[test]
fn merge_key_coalescing_saved_boundary_depth_eviction_and_dirty_tracking() {
    let mut session = blank_session(HouseSize::Large);
    let (id, _) = session
        .spawn_object(10, 100, Transform3D::default(), 0)
        .unwrap();
    session.mark_saved();
    assert!(!session.is_dirty());

    // Within 500ms -> coalesces into single transaction.
    session
        .translate_selected([1.0, 0.0, 0.0], CoordSpace::World, true, 100)
        .unwrap();
    session
        .translate_selected([1.0, 0.0, 0.0], CoordSpace::World, true, 600)
        .unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 2.0);
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 0.0);
    assert!(!session.is_dirty());
    session.redo().unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 2.0);

    // > 500ms -> separate transaction.
    session
        .translate_selected([1.0, 0.0, 0.0], CoordSpace::World, true, 1101)
        .unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 3.0);

    // Save boundary prevents coalescing even within 500ms with identical MergeKey.
    session.mark_saved();
    assert!(!session.is_dirty());
    session
        .translate_selected([1.0, 0.0, 0.0], CoordSpace::World, true, 1200)
        .unwrap();
    assert!(session.is_dirty());
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 4.0);
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[0].transform.pos[0], 3.0);
    assert!(!session.is_dirty());

    // Branching after undo from saved revision must remain dirty (no revision collision).
    session.redo().unwrap();
    session.mark_saved(); // saved at x=4.0
    session.undo().unwrap(); // back to x=3.0
    assert!(session.is_dirty());
    session
        .translate_selected([0.0, 5.0, 0.0], CoordSpace::World, false, 2000)
        .unwrap();
    assert!(session.is_dirty());
    session.undo().unwrap();
    assert!(session.is_dirty());

    // MAX_UNDO_DEPTH eviction invalidates unreachable saved_rev.
    session.history.reset_saved();
    assert!(!session.is_dirty());
    let extra = 5usize;
    for i in 0..(MAX_UNDO_DEPTH + extra) {
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Step",
                Some(MergeKey::Label(id)),
                (i as u64 + 1) * 1000,
                vec![EditOp::SetStains {
                    scope: ZoneScope::Interior,
                    entries: vec![(id, (i % 250) as u8)],
                }],
            )
            .unwrap();
    }
    let mut undone = 0usize;
    while session.history.can_undo() {
        session.undo().unwrap();
        undone += 1;
    }
    assert_eq!(undone, MAX_UNDO_DEPTH);
    assert!(
        session.is_dirty(),
        "evicted saved revision cannot become clean"
    );
}

#[test]
fn vfx_disabled_flag_emits_delta_and_roundtrips_undo_redo() {
    let mut session = blank_session(HouseSize::Small);
    let (id, _) = session
        .spawn_object(100, 1000, Transform3D::default(), 10)
        .unwrap();
    let d_off = session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Disable VFX",
            None,
            20,
            vec![EditOp::SetEditorFlags {
                scope: ZoneScope::Interior,
                entries: vec![ObjectFlagsPatch {
                    id,
                    locked: None,
                    hidden: None,
                    vfx_disabled: Some(true),
                    label: None,
                    group_id: None,
                }],
            }],
        )
        .unwrap();
    assert_eq!(
        d_off,
        vec![SceneDelta::SetVfxDisabled {
            scope: ZoneScope::Interior,
            id,
            vfx_disabled: true,
        }]
    );
    assert!(session.document.interior.furniture[0].vfx_disabled);

    let d_undo = session
        .history
        .undo(&mut session.document, &mut session.selection)
        .unwrap();
    assert_eq!(
        d_undo,
        vec![SceneDelta::SetVfxDisabled {
            scope: ZoneScope::Interior,
            id,
            vfx_disabled: false,
        }]
    );
    assert!(!session.document.interior.furniture[0].vfx_disabled);
}

#[test]
fn independent_indoor_outdoor_undo_stacks_and_non_undoable_scope_switch() {
    let mut session = blank_session(HouseSize::Large);
    assert!(!session.is_dirty());
    assert!(!session.history.can_undo());

    // Switching scope with no edits does not mark dirty or create undo entry.
    let d_ext = session.switch_active_scope(ZoneScope::Exterior).unwrap();
    assert_eq!(
        d_ext,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::ActiveScopeChanged,
        }]
    );
    assert!(!session.is_dirty());
    assert!(!session.history.can_undo());

    // Switch back to Interior, spawn one indoor item.
    session.switch_active_scope(ZoneScope::Interior).unwrap();
    let (in_id, _) = session
        .spawn_object(100, 1000, Transform3D::default(), 10)
        .unwrap();
    assert!(session.history.can_undo());
    assert!(session.is_dirty());

    // Switch to Exterior: outdoor stack is empty so Ctrl+Z in Exterior cannot switch back to Interior.
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Exterior);
    assert!(!session.history.can_undo());
    let noop_undo = session.undo().unwrap();
    assert!(noop_undo.is_empty());
    assert_eq!(session.active_scope(), ZoneScope::Exterior);
    assert_eq!(session.document.interior.furniture.len(), 1);

    // Spawn an outdoor item, undo in Exterior removes only the outdoor item.
    let (out_id, _) = session
        .spawn_object(200, 2000, Transform3D::default(), 20)
        .unwrap();
    assert!(session.history.can_undo());
    assert_eq!(session.document.scope_objects(ZoneScope::Exterior).len(), 1);
    assert_eq!(
        session.document.scope_objects(ZoneScope::Exterior)[0].id,
        out_id
    );
    session.undo().unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Exterior);
    assert!(
        session
            .document
            .scope_objects(ZoneScope::Exterior)
            .is_empty()
    );
    assert!(!session.history.can_undo());

    // Switching back to Interior still retains the indoor undo history.
    session.switch_active_scope(ZoneScope::Interior).unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Interior);
    assert!(session.history.can_undo());
    assert_eq!(session.document.interior.furniture[0].id, in_id);
    session.undo().unwrap();
    assert!(session.document.interior.furniture.is_empty());
    assert!(!session.is_dirty());
}

#[test]
fn preview_gesture_coalesces_consecutive_set_transforms_steps() {
    let mut session = blank_session(HouseSize::Small);
    let (id_a, _) = session
        .spawn_object(1, 100, Transform3D::default(), 10)
        .unwrap();
    let (id_b, _) = session
        .spawn_object(
            2,
            200,
            Transform3D {
                pos: [0.0, 0.0, 4.0],
                rotation_rad: 0.0,
            },
            11,
        )
        .unwrap();
    let confirmed_doc = session.document.clone();

    session
        .history
        .begin_gesture("Coalesce drag", &session.selection)
        .unwrap();
    for step in 1..=50u32 {
        let mut entries = vec![(
            id_a,
            Transform3D {
                pos: [step as f32 * 0.1, 0.0, 0.0],
                rotation_rad: 0.0,
            },
        )];
        if step >= 25 {
            entries.push((
                id_b,
                Transform3D {
                    pos: [0.0, step as f32 * 0.05, 4.0],
                    rotation_rad: 0.5,
                },
            ));
        }
        session
            .history
            .preview_gesture(
                &mut session.document,
                vec![EditOp::SetTransforms {
                    scope: ZoneScope::Interior,
                    entries,
                    teleport: false,
                }],
            )
            .unwrap();
    }
    assert_eq!(session.history.active_gesture_step_counts(), Some((1, 1)));
    let snapshot = session
        .history
        .confirmed_document_snapshot(&session.document)
        .unwrap();
    assert_eq!(snapshot.as_ref(), &confirmed_doc);

    assert!(
        session
            .history
            .commit_gesture(&session.selection, 100)
            .unwrap()
    );
    assert!((session.document.interior.furniture[0].transform.pos[0] - 5.0).abs() < 1e-4);
    assert!((session.document.interior.furniture[1].transform.pos[1] - 2.5).abs() < 1e-4);

    session.undo().unwrap();
    assert_eq!(session.document, confirmed_doc);
    session.redo().unwrap();
    assert!((session.document.interior.furniture[0].transform.pos[0] - 5.0).abs() < 1e-4);
    assert!((session.document.interior.furniture[1].transform.pos[1] - 2.5).abs() < 1e-4);
}
