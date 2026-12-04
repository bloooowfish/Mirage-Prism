use std::f32::consts::{FRAC_PI_2, PI};

use super::{mouse_down, obj, sample_ghost};
use crate::editor::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CLICK_CYCLE_RADIUS_PX, CaptureMode, DRAG_THRESHOLD_PX,
    GhostState, InputArbitrator, InteractionState, KeyMods, MouseBtn, PickSelectOp, WorkspaceMode,
};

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

#[test]
fn click_cycle_restarts_after_the_camera_moves() {
    let click = |arb: &mut InputArbitrator| {
        arb.handle(mouse_down(
            MouseBtn::Left,
            [200.0, 150.0],
            KeyMods::default(),
            false,
            None,
            Some(obj(10)),
        ));
        arb.handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [200.0, 150.0],
            mods: KeyMods::default(),
        })
        .into_iter()
        .find_map(|fx| match fx {
            ArbitrationEffect::PickClick {
                op, cycle_index, ..
            } => Some((op, cycle_index)),
            _ => None,
        })
        .expect("pick click")
    };
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    assert_eq!(click(&mut arb), (PickSelectOp::Replace, 0));
    assert_eq!(click(&mut arb), (PickSelectOp::CycleNext, 1));

    // Middle-drag pan moves the camera: the same pixel is a fresh pick.
    arb.handle(mouse_down(
        MouseBtn::Middle,
        [200.0, 150.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    let pan = arb.handle(ArbitrationEvent::MouseMove { px: [260.0, 150.0] });
    assert!(
        pan.iter()
            .any(|fx| matches!(fx, ArbitrationEffect::CameraPan { .. })),
        "{pan:?}"
    );
    arb.handle(ArbitrationEvent::MouseUp {
        btn: MouseBtn::Middle,
        px: [260.0, 150.0],
        mods: KeyMods::default(),
    });
    assert_eq!(click(&mut arb), (PickSelectOp::Replace, 0));

    // Camera moves outside the arbitrator (WASD fly, focus) also restart it.
    assert_eq!(click(&mut arb), (PickSelectOp::CycleNext, 1));
    arb.note_camera_moved();
    assert_eq!(click(&mut arb), (PickSelectOp::Replace, 0));
}
