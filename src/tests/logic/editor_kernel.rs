#[path = "history_atomic.rs"]
mod history_atomic;

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::db::{
    AquariumObjectState, FurnitureObjectData, StoredHouseExterior, StoredHouseInterior,
};
use crate::editor::clipboard::{build_clipboard_payload, decode_clipboard_json};
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::designs::{
    CUSTOM_DESIGN_SCHEMA_VERSION, CustomDesign, DESIGNS_DIR_NAME, DesignRepository,
    build_design_from_objects, instantiate_design_item_transform,
};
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
    AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings, SnapToggleMemory, selection_centroid,
};
use crate::editor::{BudgetPolicy, EditorSession, HARD_SAFETY_MAX_OBJECTS};
use crate::housing_scene::ids::{FixtureSlot, GroupId, HouseSize, HousingDistrict, ZoneScope};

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
    assert_eq!(session.budget_status(ZoneScope::Interior).limit, 150);

    for i in 0..135u64 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            catalog_id: (i as u16) + 1,
            ..PlacedObject::default()
        });
    }
    let st135 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st135.used, 135);
    assert!(st135.near_limit);
    assert!(!st135.over_limit);

    for _ in 135..150 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    // EnforceLimit rejects 151st object.
    session.budget_policy = BudgetPolicy::EnforceLimit;
    assert!(
        session
            .spawn_object(1, 1, Transform3D::default(), 10)
            .is_err()
    );

    // SoftWarn allows 151st object and flags over_limit.
    session.budget_policy = BudgetPolicy::SoftWarn;
    session
        .spawn_object(1, 1, Transform3D::default(), 11)
        .unwrap();
    let st151 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st151.used, 151);
    assert!(st151.over_limit);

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

fn make_placed_for_design(
    raw_id: u64,
    catalog_id: u16,
    item_id: u32,
    pos: [f32; 3],
    rotation_rad: f32,
    stain: u8,
) -> PlacedObject {
    PlacedObject {
        id: crate::housing_scene::ids::ObjectId::new(raw_id).unwrap(),
        catalog_id,
        item_id,
        transform: Transform3D { pos, rotation_rad },
        stain,
        ..PlacedObject::default()
    }
}

fn assert_transform_close(actual: Transform3D, expected: Transform3D) {
    assert!((actual.pos[0] - expected.pos[0]).abs() < 1e-5);
    assert!((actual.pos[1] - expected.pos[1]).abs() < 1e-5);
    assert!((actual.pos[2] - expected.pos[2]).abs() < 1e-5);
    assert!((actual.rotation_rad - expected.rotation_rad).abs() < 1e-5);
}

fn sample_aquarium_data() -> FurnitureObjectData {
    FurnitureObjectData {
        aquarium: Some(AquariumObjectState {
            trim_item_id: 16_935,
            water_param: 2,
            fish_item_ids: [4912, 0, 0, 0],
            fish_params: [1, 0, 0, 0],
        }),
        values: vec![7],
        ..FurnitureObjectData::default()
    }
}

fn temp_design_repo_root(tag: &str) -> std::path::PathBuf {
    let uniq = format!(
        "mirage_prism_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    std::env::temp_dir().join(uniq)
}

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

    repo.delete(&id).unwrap();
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
fn exterior_entrance_variants_diff_and_part_path_rules() {
    use crate::editor::delta::diff_exterior_fixtures;
    use crate::housing_assets::resolve_exterior_part_sgb_variant;
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind};
    use std::collections::HashSet;

    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Small).len(),
        5
    );
    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Medium).len(),
        4
    );
    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Large).len(),
        5
    );
    assert!(ExteriorEntrance::variants_for_size(HouseSize::Apartment).is_empty());
    assert!(ExteriorEntrance::variants_for_size(HouseSize::FcRoom).is_empty());

    let mut seen_sgbs = HashSet::new();
    for size in [HouseSize::Small, HouseSize::Medium, HouseSize::Large] {
        for &ent in ExteriorEntrance::variants_for_size(size) {
            let sgb = ent
                .representative_plot_sgb(size)
                .expect("valid plot SGB for S/M/L entrance");
            assert!(seen_sgbs.insert(sgb), "duplicate SGB {sgb}");
        }
    }
    assert_eq!(seen_sgbs.len(), 14);
    assert_eq!(
        ExteriorEntrance::LeftSideFront.clamp_for_size(HouseSize::Small),
        ExteriorEntrance::FrontCenter
    );
    assert_eq!(
        ExteriorEntrance::FrontFarRight.clamp_for_size(HouseSize::Large),
        ExteriorEntrance::FrontCenter
    );

    // Fence suffix a/b/c/d preservation + 2F balcony door _ca substitution
    let fence_a = "bg/ffxiv/sea_s1/hou/dyna/c_fnc/0001/asset/s1h0_f_fnc0001a.sgb";
    assert_eq!(
        resolve_exterior_part_sgb_variant(
            fence_a,
            ExteriorFixtureKind::Fence,
            "bgcommon/hou/dyna/com/c_fnc/0004/asset/com_f_fnc0004c.sgb"
        )
        .as_deref(),
        Some("bg/ffxiv/sea_s1/hou/dyna/c_fnc/0001/asset/s1h0_f_fnc0001c.sgb")
    );
    assert_eq!(
        resolve_exterior_part_sgb_variant(fence_a, ExteriorFixtureKind::Fence, fence_a),
        None
    );
    let door_co = "bgcommon/hou/dyna/s1h0/dor/0002/asset/s1h0_co_dor0002.sgb";
    assert_eq!(
        resolve_exterior_part_sgb_variant(
            door_co,
            ExteriorFixtureKind::Door,
            "bgcommon/hou/dyna/s1h0/dor/0001/asset/s1h0_ca_dor0001.sgb"
        )
        .as_deref(),
        Some("bgcommon/hou/dyna/s1h0/dor/0002/asset/s1h0_ca_dor0002.sgb")
    );

    // Exterior fixture diff & SetExteriorEntrance undo/redo
    let mut ext_old = StoredHouseExterior::default();
    let mut ext_new = StoredHouseExterior::default();
    ext_new.apply_united_parts([1, 2, 3, 4, 5, 6, 7, 8]);
    ext_new.roof_stain = 42;
    let diff = diff_exterior_fixtures(&ext_old, &ext_new);
    assert_eq!(diff.changed_styles.len(), 8);
    assert!(diff.changed_stains.is_empty());

    ext_old.apply_united_parts([1, 2, 3, 4, 5, 6, 7, 8]);
    let stain_only = diff_exterior_fixtures(&ext_old, &ext_new);
    assert!(stain_only.changed_styles.is_empty());
    assert_eq!(
        stain_only.changed_stains,
        vec![(FixtureSlot::Exterior(ExteriorFixtureKind::Roof), 42)]
    );

    let mut session = blank_session(HouseSize::Large);
    session.document.shell.active_scope = ZoneScope::Exterior;
    let d1 = session
        .set_exterior_entrance(ExteriorEntrance::LeftSideCenter, 50)
        .unwrap();
    assert!(matches!(
        d1.as_slice(),
        [SceneDelta::RebuildShell {
            reason: ShellRebuildReason::EntranceChanged
        }]
    ));
    assert_eq!(
        session.document.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::LeftSideCenter
    );
    let _ = session.undo().unwrap();
    assert_eq!(
        session.document.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::FrontCenter
    );
}

#[test]
fn reset_for_house_size_wipes_both_scopes_adapts_single_room_and_undo_restores() {
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorSurroundings};

    let mut session = blank_session(HouseSize::Large);
    let (in_id, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 10)
        .unwrap();
    session.select(&[in_id], SelectionMode::Replace, true);
    session
        .group_selected("Indoor Group".to_owned(), 15)
        .unwrap();
    session
        .set_interior_fixtures(
            StoredHouseInterior {
                renovation_row_id: 5,
                ground_walls: 123,
                window_stain: 11,
                ..StoredHouseInterior::default()
            },
            20,
        )
        .unwrap();
    session.document.shell.renovation_row_id = 5;

    session.document.shell.active_scope = ZoneScope::Exterior;
    let (out_id, _) = session
        .spawn_object(20, 2020, Transform3D::default(), 30)
        .unwrap();
    session.select(&[out_id], SelectionMode::Replace, true);
    session.group_selected("Yard Group".to_owned(), 35).unwrap();
    session
        .set_exterior_fixtures(
            StoredHouseExterior {
                roof_id: 77,
                walls_stain: 24,
                ..StoredHouseExterior::default()
            },
            40,
        )
        .unwrap();
    session
        .set_exterior_entrance(ExteriorEntrance::LeftSideCenter, 45)
        .unwrap();
    session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 12,
            },
            50,
        )
        .unwrap();

    let before_large = session.document.clone();

    // Large -> Small wipes both interior and exterior furniture, groups, and fixtures.
    let deltas = session
        .reset_for_house_size(HouseSize::Small, HousingDistrict::Shirogane, 60)
        .unwrap();
    assert_eq!(
        deltas,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged,
        }]
    );
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert_eq!(session.document.shell.district, HousingDistrict::Shirogane);
    assert_eq!(session.document.shell.renovation_row_id, 0);
    assert!(session.document.interior.furniture.is_empty());
    assert!(session.document.interior.groups.is_empty());
    assert_eq!(
        session.document.interior.fixtures,
        StoredHouseInterior::default()
    );
    let ext = session
        .document
        .exterior
        .as_ref()
        .expect("Small keeps exterior");
    assert!(ext.furniture.is_empty());
    assert!(ext.groups.is_empty());
    assert_eq!(ext.fixtures, StoredHouseExterior::default());
    assert_eq!(ext.entrance, ExteriorEntrance::FrontCenter);
    assert_eq!(ext.surroundings, ExteriorSurroundings::MeadowStudio);
    assert!(session.selection.is_empty());

    // Undo restores BOTH interior and exterior completely.
    let undo_deltas = session.undo().unwrap();
    assert_eq!(
        undo_deltas,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged,
        }]
    );
    assert_eq!(session.document, before_large);

    // Redo re-applies the Small wipe.
    session.redo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert!(session.document.interior.furniture.is_empty());

    // Small (Exterior) -> Apartment adapts to single-room Interior and clears exterior.
    session
        .reset_for_house_size(HouseSize::Apartment, HousingDistrict::LavenderBeds, 70)
        .unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Apartment);
    assert_eq!(session.document.shell.active_scope, ZoneScope::Interior);
    assert!(session.document.exterior.is_none());

    // Apartment -> FcRoom stays single-room, then FcRoom -> Medium recreates exterior.
    session
        .reset_for_house_size(HouseSize::FcRoom, HousingDistrict::Goblet, 80)
        .unwrap();
    assert!(session.document.exterior.is_none());
    session
        .reset_for_house_size(HouseSize::Medium, HousingDistrict::Empyreum, 90)
        .unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Medium);
    assert!(session.document.exterior.is_some());

    // Undo back from Medium -> FcRoom -> Apartment -> Small -> Large restores original document.
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::FcRoom);
    assert!(session.document.exterior.is_none());
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Apartment);
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert!(session.document.exterior.is_some());
    session.undo().unwrap();
    assert_eq!(session.document, before_large);
}

#[test]
fn set_exterior_surroundings_emits_rebuild_clamps_plot_and_roundtrips_undo_redo() {
    use crate::housing_scene::ids::ExteriorSurroundings;

    let mut session = blank_session(HouseSize::Large);
    session.document.shell.active_scope = ZoneScope::Exterior;

    let d1 = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 99,
            },
            10,
        )
        .unwrap();
    assert_eq!(
        d1,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );

    // Identical surroundings emits no rebuild delta.
    let d_noop = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 60,
            },
            20,
        )
        .unwrap();
    assert!(d_noop.is_empty());

    // Plot 0 clamps to 1.
    let d2 = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Mist,
                plot_number: 0,
            },
            30,
        )
        .unwrap();
    assert_eq!(
        d2,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Mist,
            plot_number: 1,
        }
    );

    // Undo / Redo round-trip.
    let d_undo = session.undo().unwrap();
    assert_eq!(
        d_undo,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::MeadowStudio
    );
    let d_redo = session.redo().unwrap();
    assert_eq!(
        d_redo,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );

    // In Interior scope, updating exterior surroundings mutates state without rebuilding interior shell.
    session.document.shell.active_scope = ZoneScope::Interior;
    let d_in = session
        .set_exterior_surroundings(ExteriorSurroundings::FlatStudio, 40)
        .unwrap();
    assert!(d_in.is_empty());
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::FlatStudio
    );
}

#[test]
fn compute_nearby_wall_snap_aligns_pos_and_yaw_within_threshold() {
    use crate::editor::transforms::{WALL_AUTO_ATTACH_MAX_DIST, compute_nearby_wall_snap};
    use glam::Vec3;

    // Wall plane at z = -5.0 facing +Z (normal = (0, 0, +1)). Item is at z = -4.75 (0.25m away),
    // yaw rotated slightly away from wall normal.
    let wall_probe = |origin: Vec3, dir: Vec3| -> Option<(Vec3, Vec3, f32)> {
        if dir.z < -0.5 && origin.z > -5.0 {
            let t = (-5.0 - origin.z) / dir.z;
            if t >= 0.0 {
                let hit = origin + dir * t;
                return Some((hit, Vec3::Z, t));
            }
        }
        None
    };

    let snapped = compute_nearby_wall_snap(
        Vec3::new(1.2, 2.0, -4.75),
        0.5,
        WALL_AUTO_ATTACH_MAX_DIST,
        wall_probe,
    )
    .expect("wall within 0.45m must snap");
    assert!((snapped.pos[0] - 1.2).abs() < 1e-4);
    assert!((snapped.pos[1] - 2.0).abs() < 1e-4);
    assert!((snapped.pos[2] - (-4.995)).abs() < 1e-4);
    assert!(snapped.rotation_rad.abs() < 1e-3);

    // Wall farther than 0.45m must not snap.
    assert!(
        compute_nearby_wall_snap(
            Vec3::new(0.0, 2.0, -4.3),
            0.0,
            WALL_AUTO_ATTACH_MAX_DIST,
            wall_probe,
        )
        .is_none()
    );

    // Non-vertical surface (e.g. floor) must be ignored.
    let floor_only = |origin: Vec3, _dir: Vec3| Some((origin, Vec3::Y, 0.1));
    assert!(
        compute_nearby_wall_snap(
            Vec3::new(0.0, 2.0, -4.75),
            0.0,
            WALL_AUTO_ATTACH_MAX_DIST,
            floor_only,
        )
        .is_none()
    );

    // Item already flush & facing wall returns None (no-op undo entry avoided).
    assert!(
        compute_nearby_wall_snap(
            Vec3::new(1.2, 2.0, -4.995),
            0.0,
            WALL_AUTO_ATTACH_MAX_DIST,
            wall_probe,
        )
        .is_none()
    );

    // Back-facing hit behind a wall or partition (normal points same way as probe ray)
    // must be rejected cleanly rather than flipping 180 degrees.
    let backface_probe = |_origin: Vec3, dir: Vec3| -> Option<(Vec3, Vec3, f32)> {
        if dir.z < -0.5 {
            Some((Vec3::new(1.2, 2.15, -5.1), Vec3::NEG_Z, 0.20))
        } else {
            None
        }
    };
    assert!(
        compute_nearby_wall_snap(
            Vec3::new(1.2, 2.0, -4.90),
            0.0,
            WALL_AUTO_ATTACH_MAX_DIST,
            backface_probe,
        )
        .is_none()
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
fn stage2_clipboard_rejects_indoor_catalog_key_one_in_yard_before_allocating() {
    let mut session = blank_session(HouseSize::Medium);
    let (inside, _) = session
        .spawn_object(1, 6601, Transform3D::default(), 1)
        .unwrap();
    let payload =
        build_clipboard_payload(&session.document, ZoneScope::Interior, &[inside]).unwrap();
    let payload = decode_clipboard_json(&serde_json::to_string(&payload).unwrap()).unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    let _ = session
        .spawn_object(1, 6686, Transform3D::default(), 2)
        .unwrap();
    let before = session.document.clone();
    let revision = session.history.current_revision();
    let selection = session.selection.clone();
    assert!(
        session
            .paste_payload(&payload, [0.25, 0.0, 0.25], 3)
            .is_err()
    );
    assert_eq!(session.document, before);
    assert_eq!(session.history.current_revision(), revision);
    assert_eq!(session.selection, selection);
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

#[test]
fn snap_toggle_memory_preserves_custom_steps_and_history_lists_recent_labels() {
    let mut mem = SnapToggleMemory::default();
    let mut snap = SnapSettings {
        grid_step: Some(0.05),
        angle_step_deg: Some(45.0),
        free_float: false,
    };
    mem.remember(snap);
    mem.toggle_grid(&mut snap);
    mem.toggle_angle(&mut snap);
    assert_eq!(snap.grid_step, None);
    assert_eq!(snap.angle_step_deg, None);
    mem.toggle_grid(&mut snap);
    mem.toggle_angle(&mut snap);
    assert_eq!(snap.grid_step, Some(0.05));
    assert_eq!(snap.angle_step_deg, Some(45.0));

    let mut session = blank_session(HouseSize::Small);
    let (id1, _) = session
        .spawn_object(1, 6601, Transform3D::default(), 100)
        .unwrap();
    let (id2, _) = session
        .spawn_object(1, 6602, Transform3D::default(), 200)
        .unwrap();
    session.select(&[id1, id2], SelectionMode::Replace, true);
    session.delete_selected(300).unwrap();

    assert_eq!(session.history.undo_labels(5).len(), 3);
    assert_eq!(session.history.undo_labels(2).len(), 2);
    assert!(session.history.redo_labels(5).is_empty());
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(session.history.undo_labels(5).len(), 1);
    assert_eq!(session.history.redo_labels(5).len(), 2);
    assert_eq!(
        session.history.redo_labels(1)[0],
        session.history.redo_label().unwrap()
    );
}

#[test]
fn group_merge_detach_and_empty_group_cleanup_are_atomic_and_undoable() {
    let mut session = blank_session(HouseSize::Small);
    let mut ids = Vec::new();
    for i in 0..5u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                700 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .unwrap();
        ids.push(id);
    }
    let [a, b, c, d, e] = [ids[0], ids[1], ids[2], ids[3], ids[4]];

    // Ungroup on ungrouped selection is a clean no-op (no undo record).
    session.select(&[a, b], SelectionMode::Replace, true);
    let rev_before = session.history.current_revision();
    session.ungroup_selected(10).unwrap();
    assert_eq!(session.history.current_revision(), rev_before);

    // Grouping ungrouped {a, b} creates Group A; repeating group on {a, b} is a no-op.
    let gid_a = session
        .group_selected("Group A".into(), 11)
        .unwrap()
        .unwrap();
    let rev_after_a = session.history.current_revision();
    assert_eq!(
        session.group_selected("Dup".into(), 12).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.history.current_revision(), rev_after_a);
    assert_eq!(session.document.interior.groups.len(), 1);

    // Merging Group A + ungrouped c absorbs c into Group A, keeping Group A's name/id.
    session.select(&[a, b, c], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 13).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.document.interior.groups.len(), 1);
    assert_eq!(session.document.interior.groups[0].name, "Group A");
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[2].group_id, None);
    session.redo().unwrap();
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));

    // Create Group B on {d, e}, then merge Group A + Group B into Group A and remove emptied Group B.
    session.select(&[d, e], SelectionMode::Replace, true);
    let gid_b = session
        .group_selected("Group B".into(), 14)
        .unwrap()
        .unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);
    session.select(&[a, b, c, d, e], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 15).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.document.interior.groups.len(), 1);
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| o.group_id == Some(gid_a))
    );
    session.undo().unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);
    assert_eq!(session.document.interior.furniture[3].group_id, Some(gid_b));
    assert_eq!(session.document.interior.furniture[4].group_id, Some(gid_b));

    // Ungrouping Group A + Group B together clears all memberships and deletes BOTH groups.
    session.select(&[a, b, c, d, e], SelectionMode::Replace, true);
    session.ungroup_selected(16).unwrap();
    assert!(session.document.interior.groups.is_empty());
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| o.group_id.is_none())
    );
    session.undo().unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);

    // Drill-down select {a} inside Group A ({a, b, c}) -> ungroup detaches only `a`.
    session.select(&[a], SelectionMode::Replace, true);
    session.ungroup_selected(17).unwrap();
    assert_eq!(session.document.interior.furniture[0].group_id, None);
    assert_eq!(session.document.interior.furniture[1].group_id, Some(gid_a));
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));
    assert_eq!(session.document.interior.groups.len(), 2);
}

#[test]
fn group_selected_clears_hidden_when_merging_visible_object_into_hidden_group() {
    let mut session = blank_session(HouseSize::Small);
    let (a, _) = session
        .spawn_object(1, 710, Transform3D::default(), 1)
        .unwrap();
    let (b, _) = session
        .spawn_object(2, 711, Transform3D::default(), 2)
        .unwrap();
    let (visible, _) = session
        .spawn_object(3, 712, Transform3D::default(), 3)
        .unwrap();

    session.select(&[a, b], SelectionMode::Replace, true);
    let gid = session
        .group_selected("Hidden Group".into(), 10)
        .unwrap()
        .unwrap();
    // Stale `group.hidden == true` (e.g. from legacy saved state) while member `a` is visible.
    session.document.interior.furniture[1].hidden = true;
    session.document.interior.groups[0].hidden = true;

    // Merging visible object `visible` with visible member `a` clears stale `group.hidden`.
    session.select(&[a, visible], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 11).unwrap(),
        Some(gid)
    );
    assert!(!session.document.interior.groups[0].hidden);
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid));

    session.undo().unwrap();
    assert!(session.document.interior.groups[0].hidden);
    assert_eq!(session.document.interior.furniture[2].group_id, None);
}

#[test]
fn finish_placement_gesture_queues_wall_attach_only_for_single_ungrouped_move() {
    use std::collections::HashSet;

    let mut session = blank_session(HouseSize::Small);
    let (a, _) = session
        .spawn_object(1, 720, Transform3D::default(), 1)
        .unwrap();
    let (b, _) = session
        .spawn_object(2, 721, Transform3D::default(), 2)
        .unwrap();
    let (free, _) = session
        .spawn_object(3, 722, Transform3D::default(), 3)
        .unwrap();

    session.select(&[a, b], SelectionMode::Replace, true);
    session.group_selected("Piano".into(), 10).unwrap().unwrap();

    let mut pending = HashSet::new();
    let run_gesture = |session: &mut EditorSession,
                       pending: &mut HashSet<crate::housing_scene::ids::ObjectId>,
                       initial: &[(crate::housing_scene::ids::ObjectId, Transform3D)],
                       moved: Vec<(crate::housing_scene::ids::ObjectId, Transform3D)>,
                       now_ms: u64| {
        session
            .history
            .begin_gesture("Move", &session.selection)
            .unwrap();
        session
            .history
            .preview_gesture(
                &mut session.document,
                vec![EditOp::SetTransforms {
                    scope: ZoneScope::Interior,
                    entries: moved,
                    teleport: false,
                }],
            )
            .unwrap();
        session
            .finish_placement_gesture(initial, pending, Some(vec![]), now_ms)
            .unwrap();
    };
    let tf_at = |x: f32, y: f32| Transform3D {
        pos: [x, y, 0.0],
        rotation_rad: 0.0,
    };

    // 1) Multi-item / group drag must NOT queue wall auto-attach.
    run_gesture(
        &mut session,
        &mut pending,
        &[(a, Transform3D::default()), (b, Transform3D::default())],
        vec![(a, tf_at(0.0, 1.0)), (b, tf_at(1.0, 1.0))],
        20,
    );
    assert!(pending.is_empty());

    // 2) Single grouped member move (via Outliner drill-down) must NOT queue wall auto-attach.
    let a_start = session.document.interior.furniture[0].transform;
    run_gesture(
        &mut session,
        &mut pending,
        &[(a, a_start)],
        vec![(a, tf_at(0.2, 1.0))],
        30,
    );
    assert!(pending.is_empty());

    // 3) Single ungrouped move DOES queue wall auto-attach.
    run_gesture(
        &mut session,
        &mut pending,
        &[(free, Transform3D::default())],
        vec![(free, tf_at(0.5, 1.0))],
        40,
    );
    assert_eq!(pending, HashSet::from([free]));
}
