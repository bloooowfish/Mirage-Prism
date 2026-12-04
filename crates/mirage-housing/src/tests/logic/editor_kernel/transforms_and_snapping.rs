use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::helpers::blank_session;
use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::editor::EditorSession;
use crate::editor::command::{EditOp, MergeKey};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::document::{AtmosphereSettings, EstateShellConfig, Transform3D, normalize_yaw};
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{
    AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings, SnapToggleMemory, selection_centroid,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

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

#[test]
fn grid_snap_leaves_typed_moves_and_pivot_rotation_positions_exact() {
    let mut session = blank_session(HouseSize::Large);
    let spawn = |session: &mut EditorSession, pos: [f32; 3], t: u64| {
        session
            .spawn_object(
                1,
                10,
                Transform3D {
                    pos,
                    rotation_rad: 0.0,
                },
                t,
            )
            .unwrap()
            .0
    };
    let a = spawn(&mut session, [0.13, 0.27, 0.0], 1);
    let b = spawn(&mut session, [1.13, 0.27, 0.0], 2);
    session.snap = SnapSettings {
        grid_step: Some(0.5),
        angle_step_deg: Some(90.0),
        free_float: false,
    };
    let pos_of = |session: &EditorSession, idx: usize| {
        session.document.interior.furniture[idx].transform.pos
    };

    // A typed inspector delta is applied exactly, not re-snapped per object.
    session.select(&[a, b], SelectionMode::Replace, true);
    session
        .translate_selected([0.03, 0.0, 0.0], CoordSpace::World, false, 10)
        .unwrap();
    assert!((pos_of(&session, 0)[0] - 0.16).abs() < 1e-5);
    assert!((pos_of(&session, 1)[0] - 1.16).abs() < 1e-5);
    assert!((pos_of(&session, 0)[1] - 0.27).abs() < 1e-5);

    // Rotating a group about its centre keeps the exact rotated positions.
    session
        .rotate_selected(FRAC_PI_2, RotationPivot::SelectionCenter, 20)
        .unwrap();
    let (pa, pb) = (pos_of(&session, 0), pos_of(&session, 1));
    assert!(
        (pa[0] - 0.66).abs() < 1e-4 && (pa[2] - 0.5).abs() < 1e-4,
        "{pa:?}"
    );
    assert!(
        (pb[0] - 0.66).abs() < 1e-4 && (pb[2] + 0.5).abs() < 1e-4,
        "{pb:?}"
    );
    assert!((pa[1] - 0.27).abs() < 1e-5 && (pb[1] - 0.27).abs() < 1e-5);
}

#[test]
fn ghost_grid_snap_keeps_surface_height() {
    use crate::editor::transforms::snap_ghost_position;
    // A table top at y=0.83 must not be rounded to 1.0 (floating) or 0.5 (sunk).
    assert_eq!(
        snap_ghost_position([0.26, 0.83, 1.12], Some(0.5)),
        [0.5, 0.83, 1.0]
    );
    assert_eq!(
        snap_ghost_position([0.26, 0.83, 1.12], None),
        [0.26, 0.83, 1.12]
    );
}

#[test]
fn set_objects_axis_and_yaw_apply_exact_values_and_preserve_other_axes() {
    use crate::editor::transforms::{
        Axis, set_objects_axis, set_objects_yaw, shared_axis_value, shared_yaw_deg,
    };

    let mut session = blank_session(HouseSize::Medium);
    let (a, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [1.0, 0.25, -2.0],
                rotation_rad: 0.0,
            },
            1,
        )
        .unwrap();
    let (b, _) = session
        .spawn_object(
            1,
            10,
            Transform3D {
                pos: [3.0, 1.75, 4.0],
                rotation_rad: FRAC_PI_2,
            },
            2,
        )
        .unwrap();
    let scope = session.active_scope();
    let tfs: Vec<_> = session
        .document
        .scope_objects(scope)
        .iter()
        .map(|o| o.transform)
        .collect();
    assert_eq!(shared_axis_value(&tfs, Axis::Y).0, None);
    assert!((shared_axis_value(&tfs, Axis::Y).1 - 1.0).abs() < 1e-5);
    assert_eq!(shared_yaw_deg(&tfs).0, None);

    let y_entries = set_objects_axis(&session.document, scope, &[a, b], Axis::Y, 1.0);
    assert_eq!(y_entries.len(), 2);
    assert!((y_entries[0].1.pos[0] - 1.0).abs() < 1e-5);
    assert!((y_entries[0].1.pos[1] - 1.0).abs() < 1e-5);
    assert!((y_entries[0].1.pos[2] - (-2.0)).abs() < 1e-5);
    assert!((y_entries[1].1.pos[0] - 3.0).abs() < 1e-5);
    assert!((y_entries[1].1.pos[1] - 1.0).abs() < 1e-5);
    assert!((y_entries[1].1.pos[2] - 4.0).abs() < 1e-5);
    assert!((y_entries[1].1.rotation_rad - FRAC_PI_2).abs() < 1e-5);

    let y_tfs = [y_entries[0].1, y_entries[1].1];
    assert_eq!(shared_axis_value(&y_tfs, Axis::Y), (Some(1.0), 1.0));

    let yaw_entries = set_objects_yaw(&session.document, scope, &[a, b], FRAC_PI_2);
    assert!((yaw_entries[0].1.rotation_rad - FRAC_PI_2).abs() < 1e-5);
    assert!((yaw_entries[1].1.rotation_rad - FRAC_PI_2).abs() < 1e-5);
    assert!((yaw_entries[0].1.pos[0] - 1.0).abs() < 1e-5);
}
