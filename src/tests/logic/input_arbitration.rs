use std::f32::consts::{FRAC_PI_2, PI};

use crate::housing_scene::ids::ObjectId;
use crate::settings::WheelMode;
use crate::window::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CLICK_CYCLE_RADIUS_PX, CaptureMode, DRAG_THRESHOLD_PX,
    EditTool, GhostState, GizmoHandle, InputArbitrator, InteractionState, KeyMods, MouseBtn,
    PickSelectOp, WorkspaceMode,
};

fn obj(id: u64) -> ObjectId {
    ObjectId::new(id).expect("non-zero test object id")
}

fn mouse_down(
    btn: MouseBtn,
    px: [f32; 2],
    mods: KeyMods,
    ui_wants_pointer: bool,
    gizmo_hit: Option<GizmoHandle>,
    object_hit: Option<ObjectId>,
) -> ArbitrationEvent {
    ArbitrationEvent::MouseDown {
        btn,
        px,
        mods,
        ui_wants_pointer,
        gizmo_hit,
        object_hit,
        orbit_pivot: [1.0, 2.0, 3.0],
        orbit_distance: 5.0,
    }
}

fn sample_ghost() -> GhostState {
    GhostState {
        yaw_rad: 0.0,
        elev_y: 0.5,
        surface_snap: true,
    }
}

fn assert_effects_valid(effects: &[ArbitrationEffect]) {
    for fx in effects {
        match *fx {
            ArbitrationEffect::SetCapture(_)
            | ArbitrationEffect::ForwardToUi
            | ArbitrationEffect::CommitGizmoTx(_)
            | ArbitrationEffect::CancelGizmoTx(_)
            | ArbitrationEffect::CancelGhost
            | ArbitrationEffect::ClearSelection
            | ArbitrationEffect::RestoreHud
            | ArbitrationEffect::PromptExit => {}
            ArbitrationEffect::BeginGizmoTx {
                handle,
                start_px: [x, y],
                tx_id,
            } => {
                assert!(x.is_finite() && y.is_finite() && tx_id > 0);
                let _ = handle;
            }
            ArbitrationEffect::UpdateGizmoDrag {
                handle,
                cur_px: [x, y],
                tx_id,
            } => {
                assert!(x.is_finite() && y.is_finite() && tx_id > 0);
                let _ = handle;
            }
            ArbitrationEffect::PickClick {
                px: [x, y],
                hit,
                op,
                cycle_index,
            } => {
                assert!(x.is_finite() && y.is_finite() && cycle_index < 1000);
                let _ = (hit, op);
            }
            ArbitrationEffect::UpdateMarquee {
                start_px: [sx, sy],
                cur_px: [cx, cy],
            } => {
                assert!(sx.is_finite() && sy.is_finite() && cx.is_finite() && cy.is_finite());
            }
            ArbitrationEffect::CommitMarquee {
                start_px: [sx, sy],
                end_px: [ex, ey],
                mods,
            } => {
                assert!(sx.is_finite() && sy.is_finite() && ex.is_finite() && ey.is_finite());
                let _ = (mods.shift, mods.ctrl, mods.alt);
            }
            ArbitrationEffect::UpdateGhostHover { px: [x, y], ghost } => {
                assert!(x.is_finite() && y.is_finite() && ghost.yaw_rad.is_finite());
                let _ = ghost.surface_snap;
            }
            ArbitrationEffect::PlaceGhost {
                px: [x, y],
                ghost,
                keep_placing,
            } => {
                assert!(x.is_finite() && y.is_finite() && ghost.elev_y.is_finite());
                let _ = keep_placing;
            }
            ArbitrationEffect::GhostResume(ghost) => {
                assert!(ghost.yaw_rad.is_finite());
            }
            ArbitrationEffect::CameraRotate { dx, dy }
            | ArbitrationEffect::CameraPan { dx, dy } => {
                assert!(dx.is_finite() && dy.is_finite());
            }
            ArbitrationEffect::CameraOrbit {
                pivot: [px, py, pz],
                distance,
                dx,
                dy,
            } => {
                assert!(
                    px.is_finite()
                        && py.is_finite()
                        && pz.is_finite()
                        && distance.is_finite()
                        && dx.is_finite()
                        && dy.is_finite()
                );
            }
            ArbitrationEffect::CameraDolly(d)
            | ArbitrationEffect::AdjustFlySpeed(d)
            | ArbitrationEffect::AdjustGhostElevation(d) => {
                assert!(d.is_finite());
            }
        }
    }
}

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
fn placement_ghost_hover_rotate_snap_and_multi_place() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let ghost = sample_ghost();
    assert!(arb.handle(ArbitrationEvent::ArmGhost(ghost)).is_empty());
    assert_eq!(arb.state(), InteractionState::PlacementGhost(ghost));

    // Hover, rotate (wraps to (-PI, PI]), snap toggle, and Alt+Wheel elevation.
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseMove { px: [200.0, 210.0] }),
        vec![ArbitrationEffect::UpdateGhostHover {
            px: [200.0, 210.0],
            ghost,
        }]
    );
    let rot_fx = arb.handle(ArbitrationEvent::RotateGhost {
        delta_rad: PI + FRAC_PI_2,
    });
    let expected_yaw = -FRAC_PI_2;
    let InteractionState::PlacementGhost(rotated) = arb.state() else {
        panic!("expected PlacementGhost after rotate");
    };
    assert!((rotated.yaw_rad - expected_yaw).abs() < 1e-5);
    assert_eq!(rotated.elev_y, ghost.elev_y);
    assert!((rotated.elev_y - 0.5).abs() < 1e-6);
    assert_eq!(rot_fx, vec![ArbitrationEffect::GhostResume(rotated)]);

    let snap_fx = arb.handle(ArbitrationEvent::ToggleGhostSnap);
    let toggled = GhostState {
        surface_snap: false,
        ..rotated
    };
    assert_eq!(snap_fx, vec![ArbitrationEffect::GhostResume(toggled)]);
    assert_eq!(
        arb.handle(ArbitrationEvent::Wheel {
            delta: 1.0,
            mods: KeyMods {
                alt: true,
                ..Default::default()
            },
            ui_wants_pointer: false,
        }),
        vec![ArbitrationEffect::AdjustGhostElevation(1.0)]
    );

    // UI click while armed restores PlacementGhost on release without placing.
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Left,
            [5.0, 5.0],
            KeyMods::default(),
            true,
            None,
            None,
        )),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [5.0, 5.0],
            mods: KeyMods::default(),
        }),
        vec![ArbitrationEffect::ForwardToUi]
    );
    assert_eq!(arb.state(), InteractionState::PlacementGhost(toggled));

    for (px, keep_placing) in [([300., 250.], true), ([420., 310.], false)] {
        let mods = KeyMods {
            shift: keep_placing,
            ..Default::default()
        };
        assert!(
            arb.handle(mouse_down(MouseBtn::Left, px, mods, false, None, None))
                .is_empty()
        );
        assert_eq!(
            arb.handle(ArbitrationEvent::MouseUp {
                btn: MouseBtn::Left,
                px,
                mods: KeyMods::default()
            }),
            vec![ArbitrationEffect::PlaceGhost {
                px,
                ghost: toggled,
                keep_placing
            }]
        );
        if keep_placing {
            assert_eq!(arb.state(), InteractionState::PlacementGhost(toggled));
        }
    }
    assert_eq!(arb.state(), InteractionState::Idle);
}

#[test]
fn stage2_ghost_placement_requires_matching_release_and_discards_cancelled_or_stale_presses() {
    let mut arb = InputArbitrator::default();
    let ghost = sample_ghost();
    let px = [305., 250.];
    let down = || mouse_down(MouseBtn::Left, px, KeyMods::default(), false, None, None);
    let up = |btn| ArbitrationEvent::MouseUp {
        btn,
        px,
        mods: KeyMods::default(),
    };
    for cancelled in [ArbitrationEvent::CaptureLost, ArbitrationEvent::FocusLost] {
        arb.handle(ArbitrationEvent::ArmGhost(ghost));
        assert!(
            arb.handle(down()).is_empty(),
            "an interrupted press must not place on Down"
        );
        assert!(arb.handle(up(MouseBtn::Right)).is_empty());
        arb.handle(cancelled);
        assert!(arb.handle(up(MouseBtn::Left)).is_empty());
        assert_eq!(arb.state(), InteractionState::PlacementGhost(ghost));
    }
    arb.handle(down());
    assert!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [-10., 20.],
            mods: KeyMods::default()
        })
        .is_empty()
    );
    arb.handle(down());
    arb.scene_changed();
    arb.handle(ArbitrationEvent::ArmGhost(ghost));
    assert!(arb.handle(up(MouseBtn::Left)).is_empty());
    arb.handle(down());
    assert_eq!(
        arb.handle(up(MouseBtn::Left)),
        vec![ArbitrationEffect::PlaceGhost {
            px,
            ghost,
            keep_placing: false
        }]
    );
    assert!(arb.handle(up(MouseBtn::Left)).is_empty());
}

#[test]
fn placement_ghost_rmb_smart_disambiguation_and_mmb_pan() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let ghost = sample_ghost();
    arb.handle(ArbitrationEvent::ArmGhost(ghost));

    // RMB drag >= 4px rotates camera and restores ghost on RMB up.
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Right,
            [300.0, 250.0],
            KeyMods::default(),
            false,
            None,
            None,
        )),
        vec![ArbitrationEffect::SetCapture(CaptureMode::LockedLook)]
    );
    assert!(arb.allows_camera_wasd(false, KeyMods::default()));
    assert_eq!(
        arb.handle(ArbitrationEvent::RawMouseDelta {
            dx: DRAG_THRESHOLD_PX,
            dy: 0.0,
        }),
        vec![ArbitrationEffect::CameraRotate {
            dx: DRAG_THRESHOLD_PX,
            dy: 0.0,
        }]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Right,
            px: [300.0, 250.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::GhostResume(ghost),
        ]
    );
    assert_eq!(arb.state(), InteractionState::PlacementGhost(ghost));

    // MMB pan restores ghost on release.
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Middle,
            [100.0, 100.0],
            KeyMods::default(),
            false,
            None,
            None,
        )),
        vec![ArbitrationEffect::SetCapture(CaptureMode::ClientVisible)]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseMove { px: [115.0, 95.0] }),
        vec![ArbitrationEffect::CameraPan { dx: 15.0, dy: -5.0 }]
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Middle,
            px: [115.0, 95.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::GhostResume(ghost),
        ]
    );

    // Short RMB click < 4px cancels ghost without rotating camera.
    arb.handle(mouse_down(
        MouseBtn::Right,
        [300.0, 250.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    assert!(
        arb.handle(ArbitrationEvent::RawMouseDelta { dx: 2.0, dy: 2.0 })
            .is_empty()
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Right,
            px: [300.0, 250.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::CancelGhost,
        ]
    );
    assert_eq!(arb.state(), InteractionState::Idle);
}

#[test]
fn click_cycle_within_4px_and_modifier_selection() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);

    // First click with tiny 4.0px move stays a click (<= 4px threshold).
    assert_eq!(
        arb.handle(mouse_down(
            MouseBtn::Left,
            [100.0, 100.0],
            KeyMods::default(),
            false,
            None,
            Some(obj(10)),
        )),
        vec![ArbitrationEffect::SetCapture(CaptureMode::ClientVisible)]
    );
    assert!(
        arb.handle(ArbitrationEvent::MouseMove {
            px: [100.0 + DRAG_THRESHOLD_PX, 100.0],
        })
        .is_empty()
    );
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [100.0 + DRAG_THRESHOLD_PX, 100.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::PickClick {
                px: [104.0, 100.0],
                hit: Some(obj(10)),
                op: PickSelectOp::Replace,
                cycle_index: 0,
            },
        ]
    );

    // Second click within <= 4px cycles to index 1.
    arb.handle(mouse_down(
        MouseBtn::Left,
        [104.0, 100.0 + CLICK_CYCLE_RADIUS_PX],
        KeyMods::default(),
        false,
        None,
        Some(obj(10)),
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [104.0, 104.0],
            mods: KeyMods::default(),
        }),
        vec![
            ArbitrationEffect::SetCapture(CaptureMode::None),
            ArbitrationEffect::PickClick {
                px: [104.0, 104.0],
                hit: Some(obj(10)),
                op: PickSelectOp::CycleNext,
                cycle_index: 1,
            },
        ]
    );

    // Ctrl+Click toggles, Shift+Click adds, empty click clears.
    for (mods, hit, expected_op) in [
        (
            KeyMods {
                ctrl: true,
                ..Default::default()
            },
            Some(obj(11)),
            PickSelectOp::Toggle,
        ),
        (
            KeyMods {
                shift: true,
                ..Default::default()
            },
            Some(obj(12)),
            PickSelectOp::Add,
        ),
        (KeyMods::default(), None, PickSelectOp::Clear),
    ] {
        arb.handle(mouse_down(
            MouseBtn::Left,
            [200.0, 200.0],
            mods,
            false,
            None,
            hit,
        ));
        let fx = arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [200.0, 200.0],
            mods,
        });
        assert_eq!(
            fx[1],
            ArbitrationEffect::PickClick {
                px: [200.0, 200.0],
                hit,
                op: expected_op,
                cycle_index: 0,
            }
        );
    }
}

#[test]
fn marquee_select_promotes_above_4px_and_commits_on_release() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    let marquee_mods = KeyMods {
        shift: true,
        ..Default::default()
    };
    arb.handle(mouse_down(
        MouseBtn::Left,
        [50.0, 60.0],
        marquee_mods,
        false,
        None,
        None,
    ));
    assert_eq!(
        arb.handle(ArbitrationEvent::MouseMove {
            px: [50.0 + DRAG_THRESHOLD_PX + 0.5, 60.0],
        }),
        vec![ArbitrationEffect::UpdateMarquee {
            start_px: [50.0, 60.0],
            cur_px: [54.5, 60.0],
        }]
    );
    assert!(matches!(
        arb.state(),
        InteractionState::MarqueeSelect {
            start_px: [sx, sy],
            cur_px: [cx, cy],
            mods,
        } if (sx - 50.0).abs() < 1e-6
            && (sy - 60.0).abs() < 1e-6
            && (cx - 54.5).abs() < 1e-6
            && (cy - 60.0).abs() < 1e-6
            && mods == marquee_mods
    ));
    let commit_fx = arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Left,
        px: [180.0, 220.0],
        mods: marquee_mods,
    });
    assert!(matches!(
        commit_fx.as_slice(),
        [
            ArbitrationEffect::CommitMarquee {
                start_px: [sx, sy],
                end_px: [ex, ey],
                mods,
            },
            ArbitrationEffect::SetCapture(CaptureMode::None),
        ] if (sx - 50.0).abs() < 1e-6
            && (sy - 60.0).abs() < 1e-6
            && (ex - 180.0).abs() < 1e-6
            && (ey - 220.0).abs() < 1e-6
            && *mods == marquee_mods
    ));
    assert_eq!(arb.state(), InteractionState::Idle);
}

fn assert_wasd_allowed_with_standard_gates(arb: &InputArbitrator) {
    let shift_mod = KeyMods {
        shift: true,
        ..Default::default()
    };
    let ctrl_mod = KeyMods {
        ctrl: true,
        ..Default::default()
    };
    let alt_mod = KeyMods {
        alt: true,
        ..Default::default()
    };
    assert!(arb.allows_camera_wasd(false, KeyMods::default()));
    assert!(arb.allows_camera_wasd(false, shift_mod));
    assert!(!arb.allows_camera_wasd(true, KeyMods::default()));
    assert!(!arb.allows_camera_wasd(false, ctrl_mod));
    assert!(!arb.allows_camera_wasd(false, alt_mod));
}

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
