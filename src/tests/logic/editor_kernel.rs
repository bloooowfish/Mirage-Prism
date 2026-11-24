use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::db::{
    AquariumObjectState, FurnitureObjectData, StoredHouseExterior, StoredHouseInterior,
};
use crate::editor::clipboard::{build_clipboard_payload, decode_clipboard_json};
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::document::{
    AtmosphereSettings, CameraBookmark, EstateShellConfig, ExteriorSection, ObjectGroup,
    PlacedObject, PresetDocument, PresetId, Transform3D, normalize_yaw,
};
use crate::editor::history::MAX_UNDO_DEPTH;
use crate::editor::interchange::{
    NativeMprismCodec, PresetCodec, build_shopping_list, export_shopping_csv,
    export_shopping_markdown,
};
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{
    AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings, selection_centroid,
};
use crate::editor::{BudgetPolicy, EditorSession, HARD_SAFETY_MAX_OBJECTS};
use crate::scene::ids::{FixtureSlot, GroupId, HouseSize, HousingDistrict, ZoneScope};

fn blank_session(size: HouseSize) -> EditorSession {
    let doc = PresetDocument::new_blank(
        PresetId::new("kernel-test").unwrap(),
        "Kernel Test".to_owned(),
        size,
        HousingDistrict::Mist,
        1_700_000_000,
    );
    EditorSession::new(doc)
}

fn assert_op_roundtrip(session: &mut EditorSession, op: EditOp, now_ms: u64) -> Vec<SceneDelta> {
    let before = session.document.clone();
    let deltas = session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Test Op",
            None,
            now_ms,
            vec![op],
        )
        .unwrap();
    let after = session.document.clone();
    assert_ne!(after, before, "op must mutate document state");
    session.undo().unwrap();
    assert_eq!(session.document, before, "undo must restore exact state");
    session.redo().unwrap();
    assert_eq!(session.document, after, "redo must restore exact state");
    deltas
}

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
            atmosphere: AtmosphereSettings {
                light_level: 4,
                enable_ssao: false,
                eorzea_hour: 21.0,
                weather_id: Some(7),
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
fn set_interior_fixtures_diffs_stain_vs_style_vs_renovation_rebuild() {
    let mut session = blank_session(HouseSize::Large);

    // 1. Stain-only change on window & door -> Tier 1 SetFixtureStain
    let stain_only = StoredHouseInterior {
        window_stain: 14,
        door_stain: 27,
        ..StoredHouseInterior::default()
    };
    let d1 = session
        .set_interior_fixtures(stain_only.clone(), 10)
        .unwrap();
    assert_eq!(
        d1,
        vec![
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorWindow,
                stain: 14,
            },
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorDoor,
                stain: 27,
            },
        ]
    );

    // 2. Style changes (walls/floors/chandelier/window/door) -> Tier 3 SetFixtureStyle
    let style_change = StoredHouseInterior {
        window_style: 3,
        window_stain: 14,
        door_style: 5,
        door_stain: 33,
        ground_walls: 101,
        ground_floor: 202,
        ground_chandelier: 303,
        grand_chandelier: 404,
        ..stain_only
    };
    let d2 = session
        .set_interior_fixtures(style_change.clone(), 20)
        .unwrap();
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::InteriorWindow,
        fixture_id: 3,
        stain: 14,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::InteriorDoor,
        fixture_id: 5,
        stain: 33,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundWalls,
        fixture_id: 101,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundFloor,
        fixture_id: 202,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundChandelier,
        fixture_id: 303,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GrandChandelier,
        fixture_id: 404,
        stain: 0,
    }));
    assert!(
        !d2.iter()
            .any(|d| matches!(d, SceneDelta::SetFixtureStain { .. }))
    );

    // 3. Renovation change -> Tier 3 RebuildShell (supersedes per-slot fixture diffs)
    let reno_change = StoredHouseInterior {
        renovation_row_id: 18,
        top_walls: 555,
        ..style_change
    };
    let d3 = session.set_interior_fixtures(reno_change, 30).unwrap();
    assert_eq!(
        d3,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::RenovationChanged,
        }]
    );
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
fn selection_groups_cycle_breaking_and_lock_hide_guards() {
    let mut session = blank_session(HouseSize::Large);
    let (a, _) = session
        .spawn_object(1, 10, Transform3D::default(), 1)
        .unwrap();
    let (b, _) = session
        .spawn_object(2, 20, Transform3D::default(), 2)
        .unwrap();
    let (c, _) = session
        .spawn_object(3, 30, Transform3D::default(), 3)
        .unwrap();

    let parent_gid = session.document.allocate_group_id();
    let child_gid = session.document.allocate_group_id();
    session.document.interior.groups.push(ObjectGroup {
        id: parent_gid,
        name: "Parent".to_owned(),
        ..ObjectGroup::default()
    });
    session.document.interior.groups.push(ObjectGroup {
        id: child_gid,
        name: "Child".to_owned(),
        parent_id: Some(parent_gid),
        ..ObjectGroup::default()
    });
    session.document.interior.furniture[0].group_id = Some(parent_gid);
    session.document.interior.furniture[1].group_id = Some(child_gid);
    session.document.interior.furniture[2].group_id = Some(child_gid);
    session.document.interior.furniture[2].hidden = true;

    // Group expansion pulls visible siblings across root group, skipping hidden `c`.
    session.select(&[a], SelectionMode::Replace, false);
    assert!(session.selection.contains(a));
    assert!(session.selection.contains(b));
    assert!(!session.selection.contains(c));

    // Drill-down selects only the targeted object; test Add, Toggle, Remove modes and ungroup.
    session.select(&[a], SelectionMode::Replace, true);
    assert_eq!(session.selection.ordered_ids(), &[a]);
    session.select(&[b], SelectionMode::Add, true);
    assert_eq!(session.selection.primary(), Some(b));
    session.select(&[b], SelectionMode::Toggle, true);
    assert_eq!(session.selection.ordered_ids(), &[a]);
    session.select(&[b], SelectionMode::Toggle, true);
    session.select(&[a], SelectionMode::Remove, true);
    assert_eq!(session.selection.ordered_ids(), &[b]);

    session.ungroup_selected(9).unwrap();
    assert_eq!(session.document.interior.furniture[1].group_id, None);
    session.undo().unwrap();
    assert_eq!(
        session.document.interior.furniture[1].group_id,
        Some(child_gid)
    );

    // Item lock + group lock guard delete/dye/translate.
    session.document.interior.furniture[0].locked = true;
    session.document.interior.groups[1].locked = true;
    session.select(&[a, b], SelectionMode::Replace, true);
    let (deleted, skipped, _) = session.delete_selected(10).unwrap();
    assert_eq!((deleted, skipped), (0, 2));
    assert!(session.dye_selected(5, 11).unwrap().is_empty());

    // Unlocking group allows deleting `b` while `a` stays protected.
    session.document.interior.groups[1].locked = false;
    let (deleted, skipped, _) = session.delete_selected(12).unwrap();
    assert_eq!((deleted, skipped), (1, 1));
    assert_eq!(session.document.interior.furniture.len(), 2);
    assert!(!session.selection.contains(b));
    // Redo of delete must not resurrect deleted `b` into selection.
    session.undo().unwrap();
    session.redo().unwrap();
    assert!(!session.selection.contains(b));

    // Cycle breaking in validate_and_sanitize.
    let g1 = GroupId::new(10).unwrap();
    let g2 = GroupId::new(11).unwrap();
    let g3 = GroupId::new(12).unwrap();
    let g4 = GroupId::new(13).unwrap();
    let g_root = GroupId::new(14).unwrap();
    let g_ok = GroupId::new(15).unwrap();
    let mut cyclic_doc = PresetDocument::default();
    cyclic_doc.interior.groups = vec![
        ObjectGroup {
            id: g1,
            parent_id: Some(g1),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g2,
            parent_id: Some(g3),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g3,
            parent_id: Some(g2),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g4,
            parent_id: Some(g2),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g_root,
            parent_id: None,
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g_ok,
            parent_id: Some(g_root),
            ..ObjectGroup::default()
        },
    ];
    cyclic_doc.validate_and_sanitize().unwrap();
    assert_eq!(cyclic_doc.interior.groups[0].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[1].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[2].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[3].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[4].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[5].parent_id, Some(g_root));
}

#[test]
fn duplicate_and_clipboard_json_remap_object_and_group_ids() {
    let mut session = blank_session(HouseSize::Large);
    let (a, _) = session
        .spawn_object(
            11,
            101,
            Transform3D {
                pos: [1.0, 0.0, 2.0],
                rotation_rad: 0.5,
            },
            1,
        )
        .unwrap();
    let (b, _) = session
        .spawn_object(
            12,
            102,
            Transform3D {
                pos: [3.0, 0.0, 4.0],
                rotation_rad: -0.5,
            },
            2,
        )
        .unwrap();
    session.select(&[a, b], SelectionMode::Replace, true);
    let root_gid = session
        .group_selected("Root".to_owned(), 3)
        .unwrap()
        .unwrap();
    let child_gid = session.document.allocate_group_id();
    session.document.interior.groups.push(ObjectGroup {
        id: child_gid,
        name: "Child".to_owned(),
        parent_id: Some(root_gid),
        ..ObjectGroup::default()
    });
    session.document.interior.furniture[1].group_id = Some(child_gid);
    session.document.interior.furniture[0].locked = true;

    let payload = build_clipboard_payload(&session.document, ZoneScope::Interior, &[a, b]).unwrap();
    assert_eq!(payload.pivot, [2.0, 0.0, 3.0]);
    assert_eq!(payload.groups.len(), 2);

    let json = serde_json::to_string(&payload).unwrap();
    let decoded = decode_clipboard_json(&json).unwrap();
    assert_eq!(decoded, payload);
    assert!(
        decode_clipboard_json(
            r#"{"format":"wrong","source_scope":"interior","pivot":[0,0,0],"objects":[]}"#
        )
        .is_err()
    );

    session
        .paste_payload(&decoded, [10.0, 0.0, 0.0], 4)
        .unwrap();
    assert_eq!(session.document.interior.furniture.len(), 4);
    assert_eq!(session.document.interior.groups.len(), 4);

    let copy_a = &session.document.interior.furniture[2];
    let copy_b = &session.document.interior.furniture[3];
    assert_ne!(copy_a.id, a);
    assert_ne!(copy_b.id, b);
    assert!(!copy_a.locked);
    assert_eq!(copy_a.transform.pos, [11.0, 0.0, 2.0]);
    assert_eq!(copy_b.transform.pos, [13.0, 0.0, 4.0]);

    let new_root = copy_a.group_id.unwrap();
    let new_child = copy_b.group_id.unwrap();
    assert_ne!(new_root, root_gid);
    assert_ne!(new_child, child_gid);
    let child_grp = session
        .document
        .interior
        .groups
        .iter()
        .find(|g| g.id == new_child)
        .unwrap();
    assert_eq!(child_grp.parent_id, Some(new_root));

    // Duplicate selected creates another disjoint pair.
    session.duplicate_selected([0.0, 1.0, 0.0], 5).unwrap();
    assert_eq!(session.document.interior.furniture.len(), 6);
}

#[test]
fn align_distribute_mirror_and_snap_transforms() {
    let mut session = blank_session(HouseSize::Large);
    let (a, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [0.0, 1.0, 0.0],
                rotation_rad: FRAC_PI_4,
            },
            1,
        )
        .unwrap();
    let (b, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [2.0, 3.0, 4.0],
                rotation_rad: 0.6,
            },
            2,
        )
        .unwrap();
    let (c, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [10.0, 5.0, 2.0],
                rotation_rad: -0.3,
            },
            3,
        )
        .unwrap();
    session.select(&[a, b, c], SelectionMode::Replace, true);

    // Distribute along X: [0, 2, 10] -> [0, 5, 10]
    session.distribute_selected(Axis::X, 10).unwrap();
    assert!((session.document.interior.furniture[0].transform.pos[0] - 0.0).abs() < 1e-5);
    assert!((session.document.interior.furniture[1].transform.pos[0] - 5.0).abs() < 1e-5);
    assert!((session.document.interior.furniture[2].transform.pos[0] - 10.0).abs() < 1e-5);

    // Align along Y to Primary (`c`, y = 5.0)
    session
        .align_selected(Axis::Y, AlignMode::Primary, 20)
        .unwrap();
    for obj in &session.document.interior.furniture {
        assert!((obj.transform.pos[1] - 5.0).abs() < 1e-5);
    }
    session
        .align_selected(Axis::Z, AlignMode::Center, 21)
        .unwrap();
    for obj in &session.document.interior.furniture {
        assert!((obj.transform.pos[2] - 2.0).abs() < 1e-5);
    }

    // Mirror across Axis::X -> x becomes 2*5 - x, yaw becomes -yaw
    let yaws_before: Vec<f32> = session
        .document
        .interior
        .furniture
        .iter()
        .map(|o| o.transform.rotation_rad)
        .collect();
    session.mirror_selected(Axis::X, true, 30).unwrap();
    assert!((session.document.interior.furniture[0].transform.pos[0] - 10.0).abs() < 1e-5);
    assert!((session.document.interior.furniture[2].transform.pos[0] - 0.0).abs() < 1e-5);
    for (obj, prev_yaw) in session.document.interior.furniture.iter().zip(&yaws_before) {
        let expected = normalize_yaw(-prev_yaw);
        assert!((obj.transform.rotation_rad - expected).abs() < 1e-5);
    }

    // Mirror across Axis::Z -> yaw becomes normalize_yaw(PI - yaw)
    let yaws_after_x: Vec<f32> = session
        .document
        .interior
        .furniture
        .iter()
        .map(|o| o.transform.rotation_rad)
        .collect();
    session.mirror_selected(Axis::Z, true, 40).unwrap();
    for (obj, prev_yaw) in session
        .document
        .interior
        .furniture
        .iter()
        .zip(&yaws_after_x)
    {
        let expected = normalize_yaw(PI - prev_yaw);
        assert!((obj.transform.rotation_rad - expected).abs() < 1e-5);
    }

    // Snap rotation & translation
    session.snap = SnapSettings {
        grid_step: Some(0.5),
        angle_step_deg: Some(45.0),
        free_float: false,
    };
    session.select(&[a], SelectionMode::Replace, true);
    session
        .rotate_selected(0.1, RotationPivot::IndividualOrigins, 50)
        .unwrap();
    let step = FRAC_PI_4;
    let snapped = session.document.interior.furniture[0]
        .transform
        .rotation_rad;
    assert!(((snapped / step).round() * step - snapped).abs() < 1e-4);

    // Local translation rotates delta by object's +Y yaw (FRAC_PI_2 maps +Z to +X).
    session.snap = SnapSettings::default();
    let (d, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [0.0, 0.0, 0.0],
                rotation_rad: FRAC_PI_2,
            },
            55,
        )
        .unwrap();
    session.select(&[d], SelectionMode::Replace, true);
    session
        .translate_selected([0.0, 0.0, 2.0], CoordSpace::Local, false, 56)
        .unwrap();
    let moved_d = session
        .document
        .interior
        .furniture
        .last()
        .unwrap()
        .transform
        .pos;
    assert!((moved_d[0] - 2.0).abs() < 1e-5 && moved_d[2].abs() < 1e-5);
}

#[test]
fn budget_policy_soft_warn_vs_enforce_limit() {
    let mut session = blank_session(HouseSize::Apartment);
    assert_eq!(session.budget_status(ZoneScope::Interior).limit, 100);

    for i in 0..90u64 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            catalog_id: (i as u16) + 1,
            ..PlacedObject::default()
        });
    }
    let st90 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st90.used, 90);
    assert!(st90.near_limit);
    assert!(!st90.over_limit);

    for _ in 90..100 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    // EnforceLimit rejects 101st object.
    session.budget_policy = BudgetPolicy::EnforceLimit;
    assert!(
        session
            .spawn_object(1, 1, Transform3D::default(), 10)
            .is_err()
    );

    // SoftWarn allows 101st object and flags over_limit.
    session.budget_policy = BudgetPolicy::SoftWarn;
    session
        .spawn_object(1, 1, Transform3D::default(), 11)
        .unwrap();
    let st101 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st101.used, 101);
    assert!(st101.over_limit);

    // Hard safety cap blocks even under SoftWarn.
    while session.document.interior.furniture.len() < HARD_SAFETY_MAX_OBJECTS {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    assert!(
        session
            .spawn_object(1, 1, Transform3D::default(), 12)
            .is_err()
    );
}

#[test]
fn native_codec_and_shopping_list_csv_markdown_export() {
    let mut doc = PresetDocument::new_blank(
        PresetId::new("shop-test").unwrap(),
        "Tea House".to_owned(),
        HouseSize::Small,
        HousingDistrict::Shirogane,
        1_700_000_000,
    );
    let items = [
        (10u16, 100u32, 0u8),
        (10, 100, 0),
        (10, 100, 5),
        (22, 220, 5),
    ];
    for (cat, item, stain) in items {
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id: cat,
            item_id: item,
            stain,
            ..PlacedObject::default()
        });
    }

    let codec = NativeMprismCodec;
    let encoded = codec.encode(&doc).unwrap();
    let decoded = codec.decode(&encoded).unwrap();
    assert_eq!(decoded, doc);
    assert!(
        codec
            .decode(r#"{"format":"bad","schema_version":1}"#)
            .is_err()
    );

    let list = build_shopping_list(&doc, ZoneScope::Interior);
    assert_eq!(list.items.len(), 3);
    assert_eq!(list.stains.get(&5), Some(&2));
    assert!(!list.stains.contains_key(&0));

    let resolve_item = |cat: u16, _item: u32| match cat {
        10 => "Partition, \"White\"".to_owned(),
        _ => "Tatami Mat".to_owned(),
    };
    let resolve_stain = |stain: u8| match stain {
        0 => "None".to_owned(),
        5 => "Snow White".to_owned(),
        _ => format!("Stain {stain}"),
    };

    let csv = export_shopping_csv(&list, resolve_item, resolve_stain);
    assert!(csv.starts_with("kind,id,item_id,stain_id,name,stain_name,count\n"));
    assert!(csv.contains("furniture,10,100,0,\"Partition, \"\"White\"\"\",None,2"));
    assert!(csv.contains("furniture,10,100,5,\"Partition, \"\"White\"\"\",Snow White,1"));
    assert!(csv.contains("dye,5,0,5,Snow White,Snow White,2"));

    let md = export_shopping_markdown(&list, resolve_item, resolve_stain);
    assert!(md.contains("# Tea House — Shopping List (Interior)"));
    assert!(md.contains("| Partition, \"White\" | - | 2 |"));
    assert!(md.contains("## Dyes"));
    assert!(md.contains("| Snow White | 2 |"));
}

#[test]
fn session_wrappers_drag_deltas_and_transform_pivots() {
    let mut session = blank_session(HouseSize::Large);
    assert!(session.selection.is_empty());
    assert_eq!(session.selection.len(), 0);
    assert_eq!(session.history.current_revision(), 0);
    assert!(!session.history.can_redo());
    assert_eq!(session.history.redo_label(), None);

    let (a, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [0.0, 0.0, 0.0],
                rotation_rad: 0.0,
            },
            10,
        )
        .unwrap();
    let (b, _) = session
        .spawn_object(
            2,
            20,
            Transform3D {
                pos: [4.0, 2.0, 0.0],
                rotation_rad: 0.0,
            },
            20,
        )
        .unwrap();
    session.select(&[a, b], SelectionMode::Replace, true);
    assert_eq!(session.selection.len(), 2);
    assert_eq!(
        selection_centroid(&session.document, ZoneScope::Interior, &[a, b]),
        Some([2.0, 1.0, 0.0])
    );

    // Align Min & Max, plus RotationPivot::PrimaryObject.
    session.align_selected(Axis::X, AlignMode::Min, 30).unwrap();
    assert!((session.document.interior.furniture[1].transform.pos[0]).abs() < 1e-5);
    session.undo().unwrap();
    assert!(session.history.can_redo());
    assert_eq!(session.history.redo_label(), Some("Align furniture"));
    session.align_selected(Axis::X, AlignMode::Max, 40).unwrap();
    assert!((session.document.interior.furniture[0].transform.pos[0] - 4.0).abs() < 1e-5);
    session.undo().unwrap();
    session
        .rotate_selected(FRAC_PI_2, RotationPivot::PrimaryObject, 50)
        .unwrap();
    assert!((session.document.interior.furniture[0].transform.pos[0] - 4.0).abs() < 1e-4);

    // EditorSession wrappers for atmosphere (MergeKey::Atmosphere), exterior fixtures, shell config.
    session
        .set_atmosphere(
            AtmosphereSettings {
                light_level: 2,
                ..AtmosphereSettings::default()
            },
            true,
            100,
        )
        .unwrap();
    session
        .set_atmosphere(
            AtmosphereSettings {
                light_level: 4,
                ..AtmosphereSettings::default()
            },
            true,
            250,
        )
        .unwrap();
    assert_eq!(session.document.atmosphere.light_level, 4);
    session.undo().unwrap();
    assert_eq!(session.document.atmosphere.light_level, 0);

    session
        .set_exterior_fixtures(
            StoredHouseExterior {
                roof_id: 777,
                ..StoredHouseExterior::default()
            },
            300,
        )
        .unwrap();
    let d_shell = session
        .set_shell_config(
            EstateShellConfig {
                active_scope: ZoneScope::Exterior,
                size: HouseSize::Large,
                district: HousingDistrict::Mist,
                renovation_row_id: 0,
                territory_override: None,
            },
            None,
            400,
        )
        .unwrap();
    assert_eq!(
        d_shell,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::ActiveScopeChanged
        }]
    );
    assert!(session.history.current_revision() > 0);

    // MergeKey::FixtureStain + M2 drag/load delta enum contracts.
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Tint window",
            Some(MergeKey::FixtureStain),
            500,
            vec![EditOp::SetInteriorFixtures {
                fixtures: Box::new(StoredHouseInterior {
                    window_stain: 9,
                    ..StoredHouseInterior::default()
                }),
            }],
        )
        .unwrap();
    let drag_begin = SceneDelta::BeginDrag {
        scope: ZoneScope::Interior,
        ids: vec![a],
    };
    let drag_end = SceneDelta::EndDrag {
        scope: ZoneScope::Interior,
        ids: vec![a],
    };
    let loaded = SceneDelta::RebuildShell {
        reason: ShellRebuildReason::DocumentLoaded,
    };
    assert_ne!(drag_begin, drag_end);
    assert_ne!(drag_begin, loaded);
}
