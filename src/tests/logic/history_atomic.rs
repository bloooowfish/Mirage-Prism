use super::{
    EditOp, EditorSession, HouseSize, HousingDistrict, Transform3D, ZoneScope, blank_session,
};
use crate::editor::document::{ExteriorSection, PlacedObject};
use crate::housing_scene::ids::{ExteriorEntrance, ObjectId};

fn run_ops(session: &mut EditorSession, ops: Vec<EditOp>) -> anyhow::Result<()> {
    session.history.execute(
        &mut session.document,
        &session.selection,
        "batch",
        None,
        123,
        ops,
    )?;
    Ok(())
}

#[test]
fn stage2_global_undo_waits_for_other_scope_and_preserves_later_edit() {
    let mut session = blank_session(HouseSize::Large);
    session
        .reset_for_house_size(HouseSize::Small, HousingDistrict::Mist, 1)
        .unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session
        .spawn_object(22, 10, Transform3D::default(), 2)
        .unwrap();
    session.switch_active_scope(ZoneScope::Interior).unwrap();
    let before = session.document.clone();
    let rev = session.history.current_revision();
    let error = session
        .undo()
        .expect_err("later yard edit blocks full-layout restore");
    let message = error.to_string();
    assert!(message.contains("Exterior") && message.contains("Place furniture"));
    assert_eq!(session.document, before);
    assert_eq!(session.history.current_revision(), rev);
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session.undo().unwrap();
    session.switch_active_scope(ZoneScope::Interior).unwrap();
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Large);
    session.redo().unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session.redo().unwrap();
    assert_eq!(session.document.scope_objects(ZoneScope::Exterior).len(), 1);
}

#[test]
fn stage2_global_redo_is_reachable_after_restoring_previous_scope() {
    let mut session = blank_session(HouseSize::Large);
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session
        .reset_for_house_size(HouseSize::Apartment, HousingDistrict::Mist, 1)
        .unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Interior);
    session.undo().unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Exterior);
    assert!(session.history.can_redo());
    session.redo().unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Interior);
    assert_eq!(session.document.shell.size, HouseSize::Apartment);
}

#[test]
fn stage2_shell_undo_restores_entrance_fixtures_and_original_section() {
    let mut session = blank_session(HouseSize::Large);
    session.document.exterior = Some(ExteriorSection {
        entrance: ExteriorEntrance::LeftSideFront,
        ..Default::default()
    });
    session.document.interior.fixtures.window_stain = 45;
    let before = session.document.clone();
    let mut shell = before.shell.clone();
    shell.size = HouseSize::Apartment;
    shell.active_scope = ZoneScope::Exterior;
    let mut fixtures = before.interior.fixtures.clone();
    fixtures.window_stain = 0;
    let applied = session.set_shell_config(shell, Some(fixtures), 10).unwrap();
    assert_eq!(session.active_scope(), ZoneScope::Interior);
    let after = session.document.clone();
    assert_eq!(session.undo().unwrap(), applied);
    assert_eq!(session.document, before);
    assert_eq!(session.redo().unwrap(), applied);
    assert_eq!(session.document, after);

    session.undo().unwrap();
    let mut yard = before.shell.clone();
    yard.active_scope = ZoneScope::Exterior;
    let entered_yard = session.set_shell_config(yard, None, 11).unwrap();
    assert_eq!(session.undo().unwrap(), entered_yard);
    assert_eq!(session.document, before);
}

#[test]
fn stage2_compound_and_multi_entry_failures_are_atomic() {
    let mut session = blank_session(HouseSize::Large);
    let scope = ZoneScope::Interior;
    let (id, _) = session
        .spawn_object(12, 42, Transform3D::default(), 1)
        .unwrap();
    session.mark_saved();
    let before = session.document.clone();
    let selection = session.selection.snapshot();
    let revision = session.history.current_revision();
    let missing = ObjectId::new(500).unwrap();
    let invalid = EditOp::SetStains {
        scope,
        entries: vec![(id, 3), (missing, 4)],
    };
    assert!(run_ops(&mut session, vec![invalid.clone()]).is_err());
    assert_eq!(session.document, before);
    let invalid_delete = EditOp::RemoveObjects {
        scope,
        ids: vec![id, missing],
    };
    assert!(run_ops(&mut session, vec![invalid_delete]).is_err());
    assert_eq!(session.document, before);
    let new_id = ObjectId::new(21).unwrap();
    let add = EditOp::SpawnObjects {
        scope,
        objects: vec![PlacedObject {
            id: new_id,
            ..Default::default()
        }],
    };
    assert!(run_ops(&mut session, vec![add.clone(), invalid]).is_err());
    assert_eq!(session.document, before);
    assert_eq!(session.selection.snapshot(), selection);
    assert_eq!(session.history.current_revision(), revision);
    assert!(!session.is_dirty());
    run_ops(
        &mut session,
        vec![
            add,
            EditOp::SetStains {
                scope,
                entries: vec![(new_id, 11)],
            },
        ],
    )
    .unwrap();
    assert_eq!(
        session.document.interior.furniture.last().unwrap().stain,
        11
    );
}

#[test]
fn stage2_failed_undo_and_redo_can_be_retried() {
    let mut session = blank_session(HouseSize::Large);
    session
        .spawn_object(12, 42, Transform3D::default(), 1)
        .unwrap();
    session.dye_selected(16, 2).unwrap();
    let saved = session.document.interior.furniture.pop().unwrap();
    let revision = session.history.current_revision();
    assert!(session.undo().is_err());
    assert_eq!(session.history.current_revision(), revision);
    session.document.interior.furniture.push(saved);
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[0].stain, 0);
    let saved = session.document.interior.furniture.pop().unwrap();
    let revision = session.history.current_revision();
    assert!(session.redo().is_err());
    assert_eq!(session.history.current_revision(), revision);
    session.document.interior.furniture.push(saved);
    session.redo().unwrap();
    assert_eq!(session.document.interior.furniture[0].stain, 16);
}

#[test]
fn stage2_rejected_allocations_leave_both_id_cursors_unchanged() {
    let mut session = blank_session(HouseSize::Large);
    session
        .spawn_object(12, 42, Transform3D::default(), 1)
        .unwrap();
    session
        .history
        .begin_gesture("drag", &session.selection)
        .unwrap();
    let before = session.document.clone();
    let selected = session.selection.snapshot();
    assert!(
        session
            .spawn_object(31, 52, Transform3D::default(), 2)
            .is_err()
    );
    assert_eq!(session.document, before);
    assert!(
        session
            .group_selected("invalid while dragging".into(), 3)
            .is_err()
    );
    assert_eq!(session.document, before);
    assert_eq!(session.selection.snapshot(), selected);
}

#[test]
fn stage2_recovery_has_no_undo_step_and_stays_dirty_until_saved() {
    let mut source = blank_session(HouseSize::Large);
    source
        .spawn_object(12, 42, Transform3D::default(), 1)
        .unwrap();
    let original = source.document.clone();
    let mut restored = EditorSession::from_recovery(original.clone());
    assert!(restored.is_dirty());
    assert!(!restored.history.can_undo());
    assert!(!restored.history.can_redo());
    assert!(restored.undo().unwrap().is_empty());
    assert_eq!(restored.document, original);
    assert!(restored.is_dirty());
    restored.switch_active_scope(ZoneScope::Exterior).unwrap();
    restored
        .spawn_object(5, 17, Transform3D::default(), 2)
        .unwrap();
    restored.undo().unwrap();
    assert!(restored.is_dirty());
    restored.mark_saved();
    assert!(!restored.is_dirty());
}

#[test]
fn stage2_branch_after_global_undo_discards_dependent_redo_in_both_scopes() {
    let mut session = blank_session(HouseSize::Large);
    session
        .reset_for_house_size(HouseSize::Medium, HousingDistrict::Mist, 0)
        .unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session
        .spawn_object(21, 43, Transform3D::default(), 1)
        .unwrap();
    session.undo().unwrap();
    session.undo().unwrap();
    session.switch_active_scope(ZoneScope::Interior).unwrap();
    session
        .spawn_object(11, 22, Transform3D::default(), 2)
        .unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    assert!(!session.history.can_redo());
    assert!(session.redo().unwrap().is_empty());
    assert!(
        session
            .document
            .scope_objects(ZoneScope::Exterior)
            .is_empty()
    );
    assert_eq!(session.document.shell.size, HouseSize::Large);
}

#[test]
fn stage2_failed_gesture_cancel_keeps_its_inverse_for_retry() {
    let mut session = blank_session(HouseSize::Large);
    let (id, _) = session
        .spawn_object(12, 42, Transform3D::default(), 1)
        .unwrap();
    session
        .history
        .begin_gesture("dye", &session.selection)
        .unwrap();
    session
        .history
        .preview_gesture(
            &mut session.document,
            vec![EditOp::SetStains {
                scope: ZoneScope::Interior,
                entries: vec![(id, 7)],
            }],
        )
        .unwrap();
    let object = session.document.interior.furniture.pop().unwrap();
    let revision = session.history.current_revision();
    assert!(
        session
            .history
            .cancel_gesture(&mut session.document, &mut session.selection)
            .is_err()
    );
    assert!(session.history.gesture_active());
    assert_eq!(session.history.current_revision(), revision);
    session.document.interior.furniture.push(object);
    session
        .history
        .cancel_gesture(&mut session.document, &mut session.selection)
        .unwrap();
    assert_eq!(session.document.interior.furniture[0].stain, 0);
    assert!(!session.history.gesture_active());
}
