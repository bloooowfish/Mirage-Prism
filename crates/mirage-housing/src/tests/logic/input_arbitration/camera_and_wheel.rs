use super::{assert_wasd_allowed_with_standard_gates, mouse_down, sample_ghost};
use crate::editor::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CaptureMode, EditTool, GizmoHandle, InputArbitrator,
    InteractionState, KeyMods, MouseBtn, WorkspaceMode,
};
use crate::settings::WheelMode;

#[test]
fn wasd_always_on_across_idle_ghost_and_camera_states() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    arb.handle(ArbitrationEvent::SetTool(EditTool::Rotate));
    assert_eq!(arb.tool(), EditTool::Rotate);

    // Edit Idle: WASD + Shift sprint always available (no RMB needed); 1/2/3/X/G/V/R/F hotkeys work; wheel adjusts fly speed by default.
    assert_wasd_allowed_with_standard_gates(&arb);
    assert!(arb.allows_edit_tool_hotkeys(false, KeyMods::default()));
    assert!(!arb.allows_edit_tool_hotkeys(true, KeyMods::default()));
    assert!(!arb.allows_edit_tool_hotkeys(
        false,
        KeyMods {
            ctrl: true,
            ..Default::default()
        }
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 2.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(2.0)]
    );

    // Edit PlacementGhost: WASD + Shift sprint stay available while positioning ghost.
    arb.handle(ArbitrationEvent::ArmGhost(sample_ghost()));
    assert!(matches!(arb.state(), InteractionState::PlacementGhost(_)));
    assert_wasd_allowed_with_standard_gates(&arb);
    arb.handle(ArbitrationEvent::Escape {
        ui_wants_keyboard: false,
        has_selection: false,
    });

    // Edit RMB FreeLook: WASD + Shift sprint enabled, tool hotkeys suppressed, wheel adjusts fly speed.
    arb.handle(mouse_down(
        MouseBtn::Right,
        [100.0, 100.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    assert_wasd_allowed_with_standard_gates(&arb);
    assert!(!arb.allows_edit_tool_hotkeys(false, KeyMods::default()));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(1.0)]
    );
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Right,
        px: [100.0, 100.0],
        mods: KeyMods::default(),
    });

    // Edit MMB Pan: WASD stays enabled.
    arb.handle(mouse_down(
        MouseBtn::Middle,
        [100.0, 100.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    assert!(matches!(arb.state(), InteractionState::CameraPan { .. }));
    assert_wasd_allowed_with_standard_gates(&arb);
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Middle,
        px: [100.0, 100.0],
        mods: KeyMods::default(),
    });
}

#[test]
fn wasd_blocked_during_gizmo_drag_and_alt_lmb_orbits() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let alt_mod = KeyMods {
        alt: true,
        ..Default::default()
    };
    let shift_mod = KeyMods {
        shift: true,
        ..Default::default()
    };

    // Alt+LMB CameraOrbit: orbits around pivot; WASD allowed when Alt is not held.
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Left,
            [120.0, 120.0],
            alt_mod,
            false,
            None,
            None,
        )),
        vec![ArbitrationEffect::SetCapture(CaptureMode::LockedLook)]
    );
    assert!(matches!(arb.state(), InteractionState::CameraOrbit { .. }));
    assert_wasd_allowed_with_standard_gates(&arb);
    assert_eq!(
        arb.handle(ArbitrationEvent::RawMouseDelta { dx: 8.0, dy: -3.0 }),
        vec![ArbitrationEffect::CameraOrbit {
            pivot: [1.0, 2.0, 3.0],
            distance: 5.0,
            dx: 8.0,
            dy: -3.0,
        }]
    );
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Left,
        px: [120.0, 120.0],
        mods: KeyMods::default(),
    });

    // GizmoDrag: WASD is strictly blocked while actively dragging a transform gizmo.
    arb.handle(mouse_down(
        MouseBtn::Left,
        [150.0, 150.0],
        KeyMods::default(),
        false,
        Some(GizmoHandle::AxisX),
        None,
    ));
    assert!(matches!(arb.state(), InteractionState::GizmoDrag { .. }));
    assert!(!arb.allows_camera_wasd(false, KeyMods::default()));
    assert!(!arb.allows_camera_wasd(false, shift_mod));
    assert!(!arb.allows_edit_tool_hotkeys(false, KeyMods::default()));
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Left,
        px: [150.0, 150.0],
        mods: KeyMods::default(),
    });
    assert_wasd_allowed_with_standard_gates(&arb);
}

#[test]
fn wheel_defaults_to_fly_speed_with_alt_dolly_and_ghost_elevation() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let alt_mod = KeyMods {
        alt: true,
        ..Default::default()
    };

    assert_eq!(arb.wheel_mode(), WheelMode::FlySpeed);

    // Default FlySpeed mode: bare wheel adjusts fly speed; Alt+Wheel dollies.
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.5,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(1.5)]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: -1.0,
            mods: alt_mod,
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::CameraDolly(-1.0)]
    );

    // PlacementGhost: Alt+Wheel adjusts elevation, bare wheel follows wheel_mode.
    arb.handle(ArbitrationEvent::ArmGhost(sample_ghost()));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 2.0,
            mods: alt_mod,
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustGhostElevation(2.0)]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(1.0)]
    );
    arb.handle(ArbitrationEvent::Escape {
        ui_wants_keyboard: false,
        has_selection: false,
    });

    // CameraOrbit: wheel always dollies around pivot.
    arb.handle(mouse_down(
        MouseBtn::Left,
        [100.0, 100.0],
        alt_mod,
        false,
        None,
        None,
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::CameraDolly(1.0)]
    );
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Left,
        px: [100.0, 100.0],
        mods: KeyMods::default(),
    });
}

#[test]
fn wheel_mode_dolly_switches_edit_bare_wheel_while_preserving_freelook_and_view() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let alt_mod = KeyMods {
        alt: true,
        ..Default::default()
    };

    arb.set_wheel_mode(WheelMode::Dolly);
    assert_eq!(arb.wheel_mode(), WheelMode::Dolly);
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.25,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::CameraDolly(1.25)]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: -0.75,
            mods: alt_mod,
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::CameraDolly(-0.75)]
    );

    arb.handle(ArbitrationEvent::ArmGhost(sample_ghost()));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 0.5,
            mods: alt_mod,
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustGhostElevation(0.5)]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 0.5,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::CameraDolly(0.5)]
    );
    arb.handle(ArbitrationEvent::Escape {
        ui_wants_keyboard: false,
        has_selection: false,
    });

    arb.handle(mouse_down(
        MouseBtn::Right,
        [100.0, 100.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(1.0)]
    );
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Right,
        px: [100.0, 100.0],
        mods: KeyMods::default(),
    });

    arb.handle(ArbitrationEvent::SetMode(WorkspaceMode::View));
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: -1.0,
            mods: KeyMods::default(),
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustFlySpeed(-1.0)]
    );

    // UI pointer hover always takes priority.
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: alt_mod,
            ui_wants_pointer: true,
        }),
        vec![ArbitrationEffect::ForwardToUi]
    );
}
