use super::{mouse_down, sample_ghost};
use crate::editor::arbitration::{
    ArbitrationEvent, GizmoHandle, InputArbitrator, KeyMods, MouseBtn,
};
use crate::editor::modes::WorkspaceMode;
use crate::editor::viewport_cursor::ViewportCursor;

fn release(arb: &mut InputArbitrator, btn: MouseBtn) {
    arb.handle(ArbitrationEvent::MouseUp {
        btn,
        px: [400.0, 300.0],
        mods: KeyMods::default(),
    });
}

#[test]
fn cursor_shows_grab_over_gizmo_and_while_dragging_it() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    assert_eq!(arb.viewport_cursor(false, false), ViewportCursor::Default);
    assert_eq!(arb.viewport_cursor(false, true), ViewportCursor::GizmoHover);
    // A panel over the handle keeps the panel's cursor.
    assert_eq!(arb.viewport_cursor(true, true), ViewportCursor::Default);

    let down = mouse_down(
        MouseBtn::Left,
        [400.0, 300.0],
        KeyMods::default(),
        false,
        Some(GizmoHandle::AxisX),
        None,
    );
    arb.handle(down);
    assert_eq!(arb.viewport_cursor(false, true), ViewportCursor::GizmoDrag);
    // Dragging across a panel still shows the drag cursor.
    assert_eq!(arb.viewport_cursor(true, false), ViewportCursor::GizmoDrag);
    release(&mut arb, MouseBtn::Left);
    assert_eq!(arb.viewport_cursor(false, false), ViewportCursor::Default);
}

#[test]
fn cursor_shows_pan_and_aim_states() {
    let mut arb = InputArbitrator::new(WorkspaceMode::Edit);
    arb.handle(mouse_down(
        MouseBtn::Middle,
        [10.0, 10.0],
        KeyMods::default(),
        false,
        None,
        None,
    ));
    assert_eq!(arb.viewport_cursor(false, false), ViewportCursor::Pan);
    release(&mut arb, MouseBtn::Middle);

    arb.handle(ArbitrationEvent::ArmGhost(sample_ghost()));
    assert_eq!(arb.viewport_cursor(false, false), ViewportCursor::Aim);
    assert_eq!(arb.viewport_cursor(true, false), ViewportCursor::Default);
}
