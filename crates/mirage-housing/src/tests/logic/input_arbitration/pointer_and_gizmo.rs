use super::{assert_effects_valid, mouse_down, obj, sample_ghost};
use crate::editor::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CaptureMode, EditTool, GizmoHandle, InputArbitrator,
    InteractionState, KeyMods, MouseBtn, WorkspaceMode,
};

#[test]
fn ui_capture_priority_owns_events_until_all_buttons_released() {
    let mut arb = InputArbitrator::default();
    assert_eq!(EditTool::default(), EditTool::Move);
    assert_eq!(arb.mode(), WorkspaceMode::Edit);
    assert_eq!(arb.tool(), EditTool::Move);
    assert_eq!(
        InputArbitrator::new(WorkspaceMode::Edit).tool(),
        EditTool::Move
    );
    assert_eq!(arb.state(), InteractionState::Idle);

    let fx = arb.handle(mouse_down(
        MouseBtn::Left,
        [10.0, 10.0],
        KeyMods::default(),
        true,
        Some(GizmoHandle::AxisX),
        Some(obj(1)),
    ));
    assert_eq!(fx, vec![ArbitrationEffect::ForwardToUi]);
    assert_eq!(arb.state(), InteractionState::UiPointerActive);

    // Moving or pressing a second button outside UI stays captured by UI.
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseMove { px: [400.0, 300.0] }),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Right,
            [400.0, 300.0],
            KeyMods::default(),
            false,
            None,
            None,
        )),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert!(
        arb.handle(ArbitrationEvent::RawMouseDelta { dx: 12.0, dy: 4.0 })
            .is_empty()
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::ForwardToUi]
    );

    // Releasing only Left keeps UiPointerActive until Right is also up.
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [400.0, 300.0],
            mods: KeyMods::default(),
        }),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert_eq!(arb.state(), InteractionState::UiPointerActive);

    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Right,
            px: [400.0, 300.0],
            mods: KeyMods::default(),
        }),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert_eq!(arb.state(), InteractionState::Idle);
}

#[test]
fn gizmo_drag_commits_on_lmb_up_and_cancels_on_rmb_esc_or_focus_loss() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    arb.handle(ArbitrationEvent::SetTool(EditTool::Move));
    assert_eq!(arb.tool(), EditTool::Move);

    // Commit path
    let down_fx = arb.handle(mouse_down(
        MouseBtn::Left,
        [100.0, 120.0],
        KeyMods::default(),
        false,
        Some(GizmoHandle::AxisX),
        Some(obj(7)),
    ));
    assert_effects_valid(&down_fx);
    assert_eq!(
        down_fx,
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::ClientVisible),
            ArbitrationEffect::BeginGizmoTx {
                handle: GizmoHandle::AxisX,
                start_px: [100.0, 120.0],
                tx_id: 1,
            },
        ]
    );
    assert!(matches!(
        arb.state(),
        InteractionState::GizmoDrag {
            handle: GizmoHandle::AxisX,
            start_px: [x, y],
            tx_id: 1,
        } if (x - 100.0).abs() < 1e-6 && (y - 120.0).abs() < 1e-6
    ));
    let move_fx = arb.handle(ArbitrationEvent::MouseMove { px: [140.0, 125.0] });
    assert!(matches!(
        move_fx.as_slice(),
        [ArbitrationEffect::UpdateGizmoDrag {
            handle: GizmoHandle::AxisX,
            cur_px: [x, y],
            tx_id: 1,
        }] if (x - 140.0).abs() < 1e-6 && (y - 125.0).abs() < 1e-6
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [140.0, 125.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::CommitGizmoTx(1),
            ArbitrationEffect::SetCapture(CaptureMode::None),
        ]
    );
    assert_eq!(arb.state(), InteractionState::Idle);

    // Cancel via RMB, Esc, FocusLost, CaptureLost across distinct gizmo handles
    let cancel_cases = [
        (
            GizmoHandle::AxisY,
            mouse_down(
                MouseBtn::Right,
                [50.0, 50.0],
                KeyMods::default(),
                false,
                None,
                None,
            ),
        ),
        (
            GizmoHandle::AxisZ,
            ArbitrationEvent::Escape {
                ui_wants_keyboard: false,
                has_selection: true,
            },
        ),
        (GizmoHandle::PlaneXY, ArbitrationEvent::FocusLost),
        (GizmoHandle::PlaneXZ, ArbitrationEvent::CaptureLost),
        (
            GizmoHandle::PlaneYZ,
            ArbitrationEvent::Escape {
                ui_wants_keyboard: false,
                has_selection: false,
            },
        ),
        (
            GizmoHandle::RotateYaw,
            ArbitrationEvent::SetMode(WorkspaceMode::View),
        ),
    ];

    for (idx, (handle, cancel_event)) in cancel_cases.into_iter().enumerate() {
        let expected_tx = idx as u64 + 2;
        arb.handle(ArbitrationEvent::SetMode(WorkspaceMode::Edit));
        let start_fx = arb.handle(mouse_down(
            MouseBtn::Left,
            [50.0, 50.0],
            KeyMods::default(),
            false,
            Some(handle),
            None,
        ));
        assert!(matches!(
            start_fx.as_slice(),
            [
                ArbitrationEffect::SetCapture(CaptureMode::ClientVisible),
                ArbitrationEffect::BeginGizmoTx { tx_id, .. }
            ] if *tx_id == expected_tx
        ));
        let cancel_fx = arb.handle(cancel_event);
        assert_eq!(
            cancel_fx,
            vec![
                ArbitrationEffect::CancelGizmoTx(expected_tx),
                ArbitrationEffect::SetCapture(CaptureMode::None),
            ]
        );
        assert_eq!(arb.state(), InteractionState::Idle);
    }
}

#[test]
fn escape_cascade_in_edit_mode_and_restores_hud_in_view_mode() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);

    // Esc cascade in Edit mode: Ghost -> CancelGhost; Selection -> ClearSelection; Idle empty -> PromptExit.
    arb.handle(ArbitrationEvent::ArmGhost(sample_ghost()));
    assert_eq!(
        arb.handle(ArbitrationEvent::Escape {
            ui_wants_keyboard: false,
            has_selection: true,
        }),
        vec![ArbitrationEffect::CancelGhost]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Escape {
            ui_wants_keyboard: false,
            has_selection: true,
        }),
        vec![ArbitrationEffect::ClearSelection]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Escape {
            ui_wants_keyboard: false,
            has_selection: false,
        }),
        vec![ArbitrationEffect::PromptExit]
    );
    // Esc while typing in UI is ignored.
    assert!(
        arb.handle(ArbitrationEvent::Escape {
            ui_wants_keyboard: true,
            has_selection: true,
        })
        .is_empty()
    );

    // HUD hidden (View mode): bare WASD + Shift sprint enabled, LMB enters FreeLook,
    // and Esc releases capture + restores HUD (WorkspaceMode::Edit) instead of quitting.
    arb.handle(ArbitrationEvent::SetMode(WorkspaceMode::View));
    assert_eq!(arb.mode(), WorkspaceMode::View);
    assert!(arb.allows_camera_wasd(false, KeyMods::default()));
    assert!(arb.allows_camera_wasd(
        false,
        KeyMods {
            shift: true,
            ..Default::default()
        }
    ));
    assert!(!arb.allows_camera_wasd(
        false,
        KeyMods {
            alt: true,
            ..Default::default()
        }
    ));
    assert!(!arb.allows_edit_tool_hotkeys(false, KeyMods::default()));
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Left,
            [50.0, 50.0],
            KeyMods::default(),
            false,
            None,
            None,
        )),
        vec![ArbitrationEffect::SetCapture(CaptureMode::LockedLook)]
    );
    let esc_capture_fx = arb.handle(ArbitrationEvent::Escape {
        ui_wants_keyboard: false,
        has_selection: false,
    });
    assert_effects_valid(&esc_capture_fx);
    assert_eq!(
        esc_capture_fx,
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::RestoreHud,
        ]
    );
    assert_eq!(arb.mode(), WorkspaceMode::Edit);
    assert_eq!(arb.state(), InteractionState::Idle);

    // HUD hidden while Idle (no active capture): Esc restores HUD cleanly without SetCapture.
    arb.handle(ArbitrationEvent::SetMode(WorkspaceMode::View));
    let esc_idle_fx = arb.handle(ArbitrationEvent::Escape {
        ui_wants_keyboard: false,
        has_selection: false,
    });
    assert_effects_valid(&esc_idle_fx);
    assert_eq!(esc_idle_fx, vec![ArbitrationEffect::RestoreHud]);
    assert_eq!(arb.mode(), WorkspaceMode::Edit);
    assert_eq!(arb.state(), InteractionState::Idle);
}
