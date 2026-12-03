use egui::{CornerRadius, Pos2, Rect, Sense, Vec2};

use super::hover_gate::ScrollHoverGate;
use super::tokens::{GLASS_BTN_ACTIVE, GLASS_BTN_BG, GLASS_BTN_HOVER, GLASS_INPUT_BG};

pub const SCROLL_BAR_W: f32 = 6.0;
pub const SCROLL_BAR_INNER_GAP: f32 = 4.0;
pub const SCROLL_BAR_TOTAL_W: f32 = SCROLL_BAR_W + SCROLL_BAR_INNER_GAP;
pub const SCROLL_HANDLE_MIN_H: f32 = 20.0;

pub fn solid_scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        handle_min_length: 12.0,
        ..egui::style::ScrollStyle::solid()
    }
}

/// Computes the vertical scrollbar handle rect strictly clamped inside `track_rect`.
///
/// Unlike `egui::ScrollArea`'s built-in handle inflation around center, this never
/// protrudes past `track_rect.top()` or `track_rect.bottom()` on long lists.
pub fn compute_vscroll_handle_rect(
    track_rect: Rect,
    inner_h: f32,
    content_h: f32,
    offset_y: f32,
) -> Rect {
    let track_h = track_rect.height().max(0.0);
    let max_offset = (content_h - inner_h).max(0.0);
    let frac_visible = if content_h > 0.0 {
        (inner_h / content_h).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let handle_h = (track_h * frac_visible).clamp(SCROLL_HANDLE_MIN_H.min(track_h), track_h);
    let travel = (track_h - handle_h).max(0.0);
    let scroll_frac = if max_offset > 0.0 {
        (offset_y / max_offset).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let handle_top = track_rect.top() + travel * scroll_frac;
    Rect::from_min_max(
        Pos2::new(track_rect.left(), handle_top),
        Pos2::new(track_rect.right(), handle_top + handle_h),
    )
}

/// Unified vertical scroll container reserving a dedicated non-floating scrollbar gutter and
/// painting a clamped, rounded scrollbar that never gets sliced at the top/bottom ends.
pub struct VScroll {
    id_salt: egui::Id,
    max_height: f32,
    auto_shrink: [bool; 2],
    hover_gate: bool,
    vertical_scroll_offset: Option<f32>,
}

impl VScroll {
    pub fn new(id_salt: impl std::hash::Hash) -> Self {
        Self {
            id_salt: egui::Id::new(id_salt),
            max_height: f32::INFINITY,
            auto_shrink: [true, true],
            hover_gate: false,
            vertical_scroll_offset: None,
        }
    }

    pub fn max_height(mut self, max_height: f32) -> Self {
        self.max_height = max_height;
        self
    }

    pub fn auto_shrink(mut self, auto_shrink: [bool; 2]) -> Self {
        self.auto_shrink = auto_shrink;
        self
    }

    pub fn hover_gate(mut self, enabled: bool) -> Self {
        self.hover_gate = enabled;
        self
    }

    pub fn vertical_scroll_offset(mut self, offset: Option<f32>) -> Self {
        self.vertical_scroll_offset = offset;
        self
    }

    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        self.show_with(ui, |area, child| area.show(child, add_contents))
    }

    pub fn show_rows<R>(
        self,
        ui: &mut egui::Ui,
        row_height_sans_spacing: f32,
        total_rows: usize,
        add_contents: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        self.show_with(ui, |area, child| {
            area.show_rows(child, row_height_sans_spacing, total_rows, add_contents)
        })
    }

    fn show_with<R>(
        self,
        ui: &mut egui::Ui,
        run_area: impl FnOnce(egui::ScrollArea, &mut egui::Ui) -> egui::scroll_area::ScrollAreaOutput<R>,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let gate_id = ui.make_persistent_id(self.id_salt);
        let bar_flag_id = gate_id.with("mp_vscroll_has_bar");
        let had_bar = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(bar_flag_id))
            .unwrap_or(false);

        let start = ui.cursor().min;
        let avail = ui.available_size();
        let hover_gate = self.hover_gate.then(|| {
            let gate_h = if self.max_height.is_finite() {
                self.max_height.min(avail.y)
            } else {
                avail.y
            }
            .max(0.0);
            ScrollHoverGate::begin(
                ui,
                gate_id,
                Rect::from_min_size(start, Vec2::new(avail.x, gate_h)),
            )
        });

        let content_max_w = if had_bar {
            (avail.x - SCROLL_BAR_TOTAL_W).max(40.0)
        } else {
            avail.x
        };
        let mut content_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    start,
                    Vec2::new(content_max_w, avail.y),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );

        let mut area = egui::ScrollArea::vertical()
            .id_salt(self.id_salt)
            .max_height(self.max_height)
            .auto_shrink(self.auto_shrink)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if let Some(offset_y) = self.vertical_scroll_offset {
            area = area.vertical_scroll_offset(offset_y);
        }
        let mut output = run_area(area, &mut content_ui);

        let inner = content_ui.min_rect();
        output.inner_rect = inner;
        let content_h = output.content_size.y;
        let needs_bar = content_h > inner.height() + 0.5;
        ui.ctx().data_mut(|d| d.insert_temp(bar_flag_id, needs_bar));
        if needs_bar != had_bar {
            ui.ctx().request_repaint();
        }

        if needs_bar {
            let bar_right = if self.auto_shrink[0] {
                inner.right() + SCROLL_BAR_TOTAL_W
            } else {
                (inner.right() + SCROLL_BAR_TOTAL_W).min(start.x + avail.x)
            };
            let bar_left = (bar_right - SCROLL_BAR_W).max(inner.left());
            let inset_y = if inner.height() > SCROLL_HANDLE_MIN_H + 4.0 {
                1.0
            } else {
                0.0
            };
            let track_rect = Rect::from_min_max(
                Pos2::new(bar_left, inner.top() + inset_y),
                Pos2::new(bar_right, inner.bottom() - inset_y),
            );
            let outer_rect = Rect::from_min_max(inner.min, Pos2::new(bar_right, inner.bottom()));
            paint_and_interact_vscroll_bar(
                ui,
                gate_id,
                &mut output,
                &VScrollBarGeom {
                    outer_rect,
                    inner_rect: inner,
                    track_rect,
                    content_h,
                },
            );
            ui.advance_cursor_after_rect(outer_rect);
        } else {
            ui.ctx()
                .data_mut(|d| d.remove::<f32>(gate_id.with("mp_vbar_grab")));
            ui.advance_cursor_after_rect(inner);
        }

        if let Some(gate) = hover_gate {
            gate.finish(ui, output.state.offset, output.state.velocity());
        }
        output
    }
}

struct VScrollBarGeom {
    outer_rect: Rect,
    inner_rect: Rect,
    track_rect: Rect,
    content_h: f32,
}

fn paint_and_interact_vscroll_bar<R>(
    ui: &mut egui::Ui,
    gate_id: egui::Id,
    output: &mut egui::scroll_area::ScrollAreaOutput<R>,
    geom: &VScrollBarGeom,
) {
    let inner_h = geom.inner_rect.height();
    let max_offset = (geom.content_h - inner_h).max(0.0);
    let mut handle_rect = compute_vscroll_handle_rect(
        geom.track_rect,
        inner_h,
        geom.content_h,
        output.state.offset.y,
    );

    let hit_rect = geom
        .track_rect
        .with_min_x((geom.track_rect.left() - 2.0).max(geom.inner_rect.right()));
    let resp = ui.interact(hit_rect, gate_id.with("mp_vbar"), Sense::click_and_drag());
    let grab_id = gate_id.with("mp_vbar_grab");
    let mut offset_changed = false;

    if let Some(pointer_pos) = resp.interact_pointer_pos() {
        let grab_offset = ui
            .ctx()
            .data(|d| d.get_temp::<f32>(grab_id))
            .unwrap_or_else(|| {
                let g = if handle_rect.contains(pointer_pos) {
                    pointer_pos.y - handle_rect.top()
                } else {
                    handle_rect.height() * 0.5
                };
                ui.ctx().data_mut(|d| d.insert_temp(grab_id, g));
                g
            });
        let travel = (geom.track_rect.height() - handle_rect.height()).max(0.0);
        let new_top = (pointer_pos.y - grab_offset).clamp(
            geom.track_rect.top(),
            geom.track_rect.bottom() - handle_rect.height(),
        );
        let frac = if travel > 0.0 {
            ((new_top - geom.track_rect.top()) / travel).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let next_y = (frac * max_offset).clamp(0.0, max_offset);
        if (next_y - output.state.offset.y).abs() > 1e-4 {
            output.state.offset.y = next_y;
            offset_changed = true;
        }
    } else {
        ui.ctx().data_mut(|d| d.remove::<f32>(grab_id));
    }

    let pointer_on_gutter = ui
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|p| geom.outer_rect.contains(p) && !geom.inner_rect.contains(p));
    if pointer_on_gutter && max_offset > 0.0 {
        let wheel_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
        if wheel_y.abs() > 0.0 {
            let next_y = (output.state.offset.y - wheel_y).clamp(0.0, max_offset);
            if (next_y - output.state.offset.y).abs() > 1e-4 {
                output.state.offset.y = next_y;
                offset_changed = true;
                ui.ctx().input_mut(|i| i.smooth_scroll_delta.y = 0.0);
            }
        }
    }

    if offset_changed {
        output.state.store(ui.ctx(), output.id);
        ui.ctx().request_repaint();
        handle_rect = compute_vscroll_handle_rect(
            geom.track_rect,
            inner_h,
            geom.content_h,
            output.state.offset.y,
        );
    }

    let cr = CornerRadius::same(3);
    let painter = ui.painter();
    painter.rect_filled(geom.track_rect, cr, GLASS_INPUT_BG.gamma_multiply(0.55));
    let handle_col = if resp.is_pointer_button_down_on() || resp.dragged() {
        GLASS_BTN_ACTIVE
    } else if resp.hovered() {
        GLASS_BTN_HOVER
    } else {
        GLASS_BTN_BG
    };
    painter.rect_filled(handle_rect, cr, handle_col);
}
