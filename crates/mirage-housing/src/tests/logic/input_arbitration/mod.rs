mod camera_and_wheel;
mod ghost_and_selection;
mod pointer_and_gizmo;
mod viewport_cursor;

use crate::editor::arbitration::{
    ArbitrationEffect, ArbitrationEvent, GhostState, GizmoHandle, InputArbitrator, KeyMods,
    MouseBtn,
};
use crate::housing_scene::ids::ObjectId;

pub(super) fn obj(id: u64) -> ObjectId {
    ObjectId::new(id).expect("non-zero test object id")
}

pub(super) fn mouse_down(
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

pub(super) fn sample_ghost() -> GhostState {
    GhostState {
        yaw_rad: 0.0,
        elev_y: 0.5,
        surface_snap: true,
    }
}

pub(super) fn assert_effects_valid(effects: &[ArbitrationEffect]) {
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

pub(super) fn assert_wasd_allowed_with_standard_gates(arb: &InputArbitrator) {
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
