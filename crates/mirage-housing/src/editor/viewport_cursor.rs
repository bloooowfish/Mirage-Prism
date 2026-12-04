//! Which mouse cursor the 3D viewport shows, so the pointer tells the user
//! what a click or drag will do there (pure; mapped to an OS cursor by the
//! window shell).

use super::arbitration::{InputArbitrator, InteractionState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewportCursor {
    /// Leave the cursor to the UI layer (arrow, or whatever egui asked for).
    #[default]
    Default,
    /// Over a gizmo handle: pressing will grab it.
    GizmoHover,
    /// Dragging a gizmo handle.
    GizmoDrag,
    /// Middle-drag pan.
    Pan,
    /// Placing a new item, or dragging a selection box.
    Aim,
}

impl InputArbitrator {
    /// `hit_ui` is whether a panel is under the pointer; `gizmo_hovered`
    /// whether a gizmo handle is. Panels keep their own cursor unless the
    /// viewport already owns the drag.
    pub fn viewport_cursor(&self, hit_ui: bool, gizmo_hovered: bool) -> ViewportCursor {
        if self.ui_owns_pointer(hit_ui) {
            return ViewportCursor::Default;
        }
        match self.state() {
            InteractionState::GizmoDrag { .. } => ViewportCursor::GizmoDrag,
            InteractionState::CameraPan { .. } => ViewportCursor::Pan,
            InteractionState::PlacementGhost(_) | InteractionState::MarqueeSelect { .. } => {
                ViewportCursor::Aim
            }
            InteractionState::Idle if gizmo_hovered => ViewportCursor::GizmoHover,
            _ => ViewportCursor::Default,
        }
    }
}
