use egui::{Pos2, Rect, Vec2};

const SCROLL_HOVER_UNLOCK_DIST_PX: f32 = 3.0;
const SCROLL_HOVER_GRACE_SECS: f64 = 0.12;
const ACTIVE_SCROLL_HOVER_ALLOWED_KEY: &str = "mp_active_scroll_hover_allowed";

#[derive(Clone, Copy, Debug, Default)]
struct ScrollHoverGateState {
    last_offset: Vec2,
    has_offset: bool,
    suppressed_at: Option<Pos2>,
    had_velocity: bool,
    has_scrolled: bool,
    last_scroll_time: f64,
}

/// Scoped hover gate for scrollable lists so wheel scrolling, inertial scroll, or scrollbar
/// dragging does not flash hover-reveal buttons as rows pass underneath a stationary pointer.
pub struct ScrollHoverGate {
    gate_id: egui::Id,
    state: ScrollHoverGateState,
    prev_active: Option<bool>,
}

impl ScrollHoverGate {
    pub fn begin(ui: &egui::Ui, scroll_id: egui::Id, viewport_rect: Rect) -> Self {
        let gate_id = scroll_id.with("mp_scroll_hover_gate");
        let mut state = ui
            .ctx()
            .data(|d| d.get_temp::<ScrollHoverGateState>(gate_id))
            .unwrap_or_default();

        let (now, pointer_pos, scroll_input, pointer_clicked) = ui.input(|i| {
            (
                i.time,
                i.pointer.hover_pos(),
                i.raw_scroll_delta.length_sq() > 0.0 || i.smooth_scroll_delta.length_sq() > 0.01,
                i.pointer.any_pressed(),
            )
        });
        let any_drag = ui.ctx().dragged_id().is_some();
        let pointer_in_viewport = pointer_pos.is_some_and(|p| viewport_rect.contains(p));
        let kinetic_active =
            state.had_velocity && state.has_scrolled && (now - state.last_scroll_time) < 0.1;
        let actively_scrolling =
            (scroll_input && pointer_in_viewport) || any_drag || kinetic_active;

        if actively_scrolling {
            state.has_scrolled = true;
            state.last_scroll_time = now;
            state.suppressed_at =
                pointer_pos.or(Some(Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY)));
        } else if let Some(locked_pos) = state.suppressed_at {
            let in_grace =
                state.has_scrolled && (now - state.last_scroll_time) < SCROLL_HOVER_GRACE_SECS;
            let should_unlock = !pointer_in_viewport
                || pointer_clicked
                || (!in_grace
                    && pointer_pos
                        .is_some_and(|p| p.distance(locked_pos) >= SCROLL_HOVER_UNLOCK_DIST_PX));
            if should_unlock {
                state.suppressed_at = None;
            }
        }

        let allow_hover = state.suppressed_at.is_none();
        let active_key = egui::Id::new(ACTIVE_SCROLL_HOVER_ALLOWED_KEY);
        let prev_active = ui.ctx().data(|d| d.get_temp::<bool>(active_key));
        ui.ctx()
            .data_mut(|d| d.insert_temp(active_key, allow_hover));

        Self {
            gate_id,
            state,
            prev_active,
        }
    }

    pub fn finish(mut self, ui: &egui::Ui, offset: Vec2, velocity: Vec2) {
        let active_key = egui::Id::new(ACTIVE_SCROLL_HOVER_ALLOWED_KEY);
        ui.ctx().data_mut(|d| {
            if let Some(prev) = self.prev_active {
                d.insert_temp(active_key, prev);
            } else {
                d.remove::<bool>(active_key);
            }
        });

        let offset_changed =
            self.state.has_offset && (offset - self.state.last_offset).length_sq() > 0.04;
        let has_velocity = velocity.length_sq() > 0.25;
        self.state.last_offset = offset;
        self.state.has_offset = true;
        self.state.had_velocity = has_velocity;
        if offset_changed || has_velocity {
            self.state.has_scrolled = true;
            self.state.last_scroll_time = ui.input(|i| i.time);
            let pointer_pos = ui.input(|i| i.pointer.hover_pos());
            self.state.suppressed_at =
                pointer_pos.or(Some(Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY)));
        }

        let gate_id = self.gate_id;
        let state = self.state;
        ui.ctx().data_mut(|d| d.insert_temp(gate_id, state));
    }
}

pub fn scroll_hover_allowed(ui: &egui::Ui) -> bool {
    ui.ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::new(ACTIVE_SCROLL_HOVER_ALLOWED_KEY)))
        .unwrap_or(true)
}

/// Returns true only when scroll hover is active, `row_rect` is sufficiently unclipped inside
/// the viewport clip rect (avoiding half-cut edge rows), and the pointer is over `row_rect`.
pub fn row_hovered_in_scroll(ui: &egui::Ui, row_rect: Rect) -> bool {
    if !scroll_hover_allowed(ui) {
        return false;
    }
    let clip = ui.clip_rect();
    let visible = clip.intersect(row_rect);
    if !visible.is_positive() {
        return false;
    }
    let min_visible_h = (row_rect.height() * 0.65).min(18.0);
    if clip.height() >= row_rect.height() && visible.height() < min_visible_h {
        return false;
    }
    ui.rect_contains_pointer(row_rect)
}
