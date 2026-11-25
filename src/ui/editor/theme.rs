use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, TextStyle, Vec2,
};

use super::icons::{IconKind, paint_icon};
use super::rgba_glass;

pub mod sp {
    pub const XS: f32 = 2.0;
    pub const S: f32 = 4.0;
    pub const M: f32 = 6.0;
    pub const L: f32 = 8.0;
    pub const XL: f32 = 12.0;
}

pub mod radius {
    pub const CTRL: u8 = 4;
    pub const CARD: u8 = 6;
    pub const SHELL: u8 = 10;
}

// Surfaces
pub(crate) const GLASS_HUD_BG: Color32 = rgba_glass(12, 15, 22, 190);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_PANEL_BG: Color32 = GLASS_HUD_BG;
pub(crate) const GLASS_OVERLAY_BG: Color32 = rgba_glass(11, 14, 21, 212);
pub(crate) const GLASS_SECTION_BG: Color32 = rgba_glass(255, 255, 255, 10);
pub(crate) const GLASS_INPUT_BG: Color32 = rgba_glass(8, 10, 16, 225);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_INPUT_HOVER_BG: Color32 = rgba_glass(12, 16, 26, 240);
pub(crate) const GLASS_INPUT_STROKE: Color32 = rgba_glass(255, 255, 255, 28);
pub(crate) const GLASS_BORDER: Color32 = rgba_glass(255, 255, 255, 20);
pub(crate) const GLASS_HAIRLINE: Color32 = rgba_glass(255, 255, 255, 16);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_ROW_HOVER: Color32 = rgba_glass(255, 255, 255, 14);

// Buttons & selection
pub(crate) const GLASS_BTN_BG: Color32 = rgba_glass(42, 50, 68, 220);
pub(crate) const GLASS_BTN_HOVER: Color32 = rgba_glass(58, 70, 94, 238);
pub(crate) const GLASS_BTN_ACTIVE: Color32 = rgba_glass(72, 88, 118, 245);
pub(crate) const GLASS_BTN_STROKE: Color32 = rgba_glass(255, 255, 255, 42);
pub(crate) const GLASS_BAR_BG: Color32 = rgba_glass(12, 15, 22, 206);
pub(crate) const GLASS_CARD_BG: Color32 = GLASS_SECTION_BG;
pub(crate) const GLASS_CARD_SELECTED: Color32 = rgba_glass(36, 68, 108, 215);
pub(crate) const GLASS_PLACEHOLDER: Color32 = rgba_glass(30, 36, 48, 145);

// Text 3-tier + Disabled
pub(crate) const GLASS_TEXT: Color32 = Color32::from_rgb(232, 237, 246);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_TEXT_DIM: Color32 = Color32::from_rgb(194, 202, 216);
pub(crate) const GLASS_MUTED: Color32 = Color32::from_rgb(154, 164, 184);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_DISABLED: Color32 = Color32::from_rgb(107, 115, 133);

// Status & Axis
pub(crate) const GLASS_ACCENT: Color32 = Color32::from_rgb(92, 178, 255);
pub(crate) const GLASS_AMBER: Color32 = Color32::from_rgb(245, 185, 76);
pub(crate) const GLASS_DANGER: Color32 = Color32::from_rgb(235, 92, 92);
pub(crate) const GLASS_OK: Color32 = Color32::from_rgb(108, 212, 138);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_WARN_TEXT: Color32 = Color32::from_rgb(240, 150, 110);
pub(crate) const GLASS_DANGER_BG: Color32 = rgba_glass(58, 22, 26, 228);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_DANGER_HOVER_BG: Color32 = rgba_glass(104, 38, 46, 238);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const GLASS_DANGER_ACTIVE_BG: Color32 = rgba_glass(124, 44, 54, 246);
pub(crate) const GLASS_DANGER_TEXT: Color32 = Color32::from_rgb(255, 198, 198);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const AXIS_X: Color32 = Color32::from_rgb(240, 108, 108);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const AXIS_Y: Color32 = Color32::from_rgb(108, 216, 138);
// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub(crate) const AXIS_Z: Color32 = Color32::from_rgb(104, 176, 248);

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn control_h(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.clamp(18.0, 24.0)
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn row_h(ui: &egui::Ui) -> f32 {
    (control_h(ui) + 2.0).round()
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn icon_btn_side(ui: &egui::Ui) -> f32 {
    control_h(ui)
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    Row,
    Card,
    Tile,
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub const fn thumb(kind: Thumb) -> f32 {
    match kind {
        Thumb::Row => 16.0,
        Thumb::Card => 24.0,
        Thumb::Tile => 44.0,
    }
}

pub fn shell_frame() -> Frame {
    Frame::new()
        .fill(GLASS_HUD_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::L as i8))
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn overlay_frame() -> Frame {
    Frame::new()
        .fill(GLASS_OVERLAY_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::L as i8))
}

pub fn section_frame() -> Frame {
    Frame::new()
        .fill(GLASS_SECTION_BG)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
}

pub fn selected_section_frame() -> Frame {
    Frame::new()
        .fill(GLASS_CARD_SELECTED)
        .stroke(Stroke::new(1.0, GLASS_ACCENT))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn inset_frame() -> Frame {
    Frame::new()
        .fill(GLASS_INPUT_BG)
        .stroke(Stroke::new(1.0, GLASS_INPUT_STROKE))
        .corner_radius(CornerRadius::same(radius::CTRL))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
}

pub fn banner_frame(accent: Color32) -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, accent))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::L as i8, sp::M as i8))
}

pub fn modal_frame() -> Frame {
    Frame::new()
        .fill(rgba_glass(14, 18, 26, 242))
        .stroke(Stroke::new(1.0, GLASS_ACCENT.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::XL as i8))
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn paint_focus_ring(painter: &egui::Painter, rect: Rect, cr: CornerRadius, resp: &Response) {
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, GLASS_ACCENT),
            StrokeKind::Outside,
        );
    }
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn attach_tip(resp: Response, enabled: bool, tip: &str) -> Response {
    if tip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn button_font(ui: &egui::Ui) -> FontId {
    ui.style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(super::DEFAULT_FONT_SIZE_PX))
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn toned_button_colors(
    tone: ButtonTone,
    selected: bool,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    if !enabled {
        let (bg, border) = if tone == ButtonTone::Ghost {
            (Color32::TRANSPARENT, Color32::TRANSPARENT)
        } else {
            (rgba_glass(26, 31, 43, 150), GLASS_HAIRLINE)
        };
        return (bg, border, GLASS_DISABLED);
    }
    match tone {
        ButtonTone::Primary => {
            let bg = if pressed {
                rgba_glass(54, 98, 156, 245)
            } else if hovered {
                rgba_glass(46, 86, 136, 235)
            } else {
                GLASS_CARD_SELECTED
            };
            (bg, GLASS_ACCENT, Color32::WHITE)
        }
        ButtonTone::Secondary => {
            let bg = if selected {
                GLASS_CARD_SELECTED
            } else if pressed {
                GLASS_BTN_ACTIVE
            } else if hovered {
                GLASS_BTN_HOVER
            } else {
                GLASS_BTN_BG
            };
            let border = if selected || hovered {
                GLASS_ACCENT
            } else {
                GLASS_BTN_STROKE
            };
            let fg = if selected || hovered || pressed {
                Color32::WHITE
            } else {
                GLASS_TEXT
            };
            (bg, border, fg)
        }
        ButtonTone::Ghost => {
            let bg = if selected {
                GLASS_CARD_SELECTED
            } else if pressed {
                GLASS_BTN_ACTIVE
            } else if hovered {
                GLASS_ROW_HOVER
            } else {
                Color32::TRANSPARENT
            };
            let border = if selected {
                GLASS_ACCENT
            } else if hovered {
                GLASS_BORDER
            } else {
                Color32::TRANSPARENT
            };
            let fg = if selected || hovered || pressed {
                GLASS_TEXT
            } else {
                GLASS_TEXT_DIM
            };
            (bg, border, fg)
        }
        ButtonTone::Danger => {
            let bg = if pressed {
                GLASS_DANGER_ACTIVE_BG
            } else if hovered {
                GLASS_DANGER_HOVER_BG
            } else {
                GLASS_DANGER_BG
            };
            let border = if hovered || pressed {
                GLASS_DANGER
            } else {
                GLASS_DANGER.gamma_multiply(0.65)
            };
            (bg, border, GLASS_DANGER_TEXT)
        }
    }
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn toned_button(
    ui: &mut egui::Ui,
    label: &str,
    tone: ButtonTone,
    selected: bool,
    enabled: bool,
) -> Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let font = button_font(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT);
    let h = control_h(ui);
    let w = (galley.size().x + sp::L * 2.0).ceil().max(h);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);

    let (bg, border, fg) = toned_button_colors(
        tone,
        selected,
        actual_enabled,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(rect, cr, Stroke::new(1.0, border), StrokeKind::Inside);
    }
    paint_focus_ring(painter, rect, cr, &resp);

    let inner = rect.shrink2(Vec2::new(sp::S, 1.0));
    let fg_galley = painter.layout_no_wrap(label.to_owned(), font, fg);
    let pos = Pos2::new(
        if fg_galley.size().x <= inner.width() {
            inner.center().x - fg_galley.size().x * 0.5
        } else {
            inner.left()
        },
        rect.center().y - fg_galley.size().y * 0.5,
    );
    painter.with_clip_rect(inner).galley(pos, fg_galley, fg);
    resp
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn icon_btn_colors(
    tone: ButtonTone,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    if !enabled {
        return match tone {
            ButtonTone::Ghost | ButtonTone::Danger => {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, GLASS_DISABLED)
            }
            ButtonTone::Primary | ButtonTone::Secondary => {
                (rgba_glass(26, 31, 43, 150), GLASS_HAIRLINE, GLASS_DISABLED)
            }
        };
    }
    match tone {
        ButtonTone::Danger => {
            if pressed {
                (GLASS_DANGER_ACTIVE_BG, GLASS_DANGER, GLASS_DANGER_TEXT)
            } else if hovered {
                (
                    GLASS_DANGER_BG,
                    GLASS_DANGER.gamma_multiply(0.75),
                    GLASS_DANGER,
                )
            } else {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, GLASS_MUTED)
            }
        }
        ButtonTone::Ghost => {
            if pressed {
                (GLASS_BTN_ACTIVE, GLASS_BORDER, Color32::WHITE)
            } else if hovered {
                (GLASS_ROW_HOVER, GLASS_BORDER, GLASS_TEXT)
            } else {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, GLASS_MUTED)
            }
        }
        ButtonTone::Secondary | ButtonTone::Primary => {
            toned_button_colors(tone, false, true, hovered, pressed)
        }
    }
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn icon_btn(
    ui: &mut egui::Ui,
    kind: IconKind,
    tone: ButtonTone,
    enabled: bool,
    tip: &str,
) -> Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let side = icon_btn_side(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), sense);
    let (bg, border, fg) = icon_btn_colors(
        tone,
        actual_enabled,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(rect, cr, Stroke::new(1.0, border), StrokeKind::Inside);
    }
    paint_focus_ring(painter, rect, cr, &resp);

    let icon_side = (side * 0.62).clamp(10.0, 18.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    paint_icon(painter, icon_rect, kind, fg);
    attach_tip(resp, actual_enabled, tip)
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn section_header(
    ui: &mut egui::Ui,
    icon: Option<IconKind>,
    title: &str,
    trailing: impl FnOnce(&mut egui::Ui),
) {
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::S;
                if let Some(kind) = icon {
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    paint_icon(ui.painter(), icon_rect, kind, GLASS_MUTED);
                }
                ui.label(RichText::new(title).small().strong().color(GLASS_MUTED));
            });
        },
        trailing,
    );
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn hairline(ui: &mut egui::Ui) {
    ui.add_space(sp::S);
    let avail_w = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0, GLASS_HAIRLINE),
    );
    ui.add_space(sp::S);
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn paint_left_accent_bar(painter: &egui::Painter, rect: Rect, color: Color32) {
    let bar = Rect::from_min_max(
        rect.min,
        Pos2::new((rect.min.x + 2.0).min(rect.max.x), rect.max.y),
    );
    painter.rect_filled(bar, CornerRadius::ZERO, color);
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
fn segment_corner_radius(idx: usize, len: usize) -> CornerRadius {
    let r = radius::CTRL;
    CornerRadius {
        nw: if idx == 0 { r } else { 0 },
        sw: if idx == 0 { r } else { 0 },
        ne: if idx + 1 == len { r } else { 0 },
        se: if idx + 1 == len { r } else { 0 },
    }
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str, &str)],
) -> bool {
    if items.is_empty() {
        return false;
    }
    let mut changed = false;
    let h = control_h(ui);
    let font = button_font(ui);
    let len = items.len();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (idx, &(val, label, tip)) in items.iter().enumerate() {
            let selected = *current == val;
            let measure = ui
                .painter()
                .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT);
            let w = (measure.size().x + sp::L * 2.0).ceil().max(h);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
            let (bg, border, fg) = if selected {
                (GLASS_CARD_SELECTED, GLASS_ACCENT, Color32::WHITE)
            } else if resp.is_pointer_button_down_on() {
                (GLASS_BTN_ACTIVE, GLASS_BTN_STROKE, Color32::WHITE)
            } else if resp.hovered() {
                (GLASS_BTN_HOVER, GLASS_BTN_STROKE, GLASS_TEXT)
            } else {
                (GLASS_INPUT_BG, GLASS_INPUT_STROKE, GLASS_TEXT_DIM)
            };
            let cr = segment_corner_radius(idx, len);
            let painter = ui.painter();
            painter.rect_filled(rect, cr, bg);
            painter.rect_stroke(rect, cr, Stroke::new(1.0, border), StrokeKind::Inside);
            paint_focus_ring(painter, rect, cr, &resp);

            let galley = painter.layout_no_wrap(label.to_owned(), font.clone(), fg);
            let pos = Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            );
            painter
                .with_clip_rect(rect.shrink2(Vec2::new(sp::XS, 1.0)))
                .galley(pos, galley, fg);

            let resp = attach_tip(resp, true, tip);
            if resp.clicked() && !selected {
                *current = val;
                changed = true;
            }
        }
    });
    changed
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn swatch_chip(
    ui: &mut egui::Ui,
    color: Color32,
    is_none: bool,
    selected: bool,
    side: f32,
) -> Response {
    let side = side.max(12.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    if is_none {
        painter.rect_filled(rect, cr, GLASS_INPUT_BG);
        let inset = (side * 0.22).max(2.5);
        painter.line_segment(
            [
                Pos2::new(rect.left() + inset, rect.bottom() - inset),
                Pos2::new(rect.right() - inset, rect.top() + inset),
            ],
            Stroke::new(1.5, GLASS_DANGER.gamma_multiply(0.85)),
        );
    } else {
        painter.rect_filled(rect, cr, color);
    }
    painter.rect_stroke(
        rect,
        cr,
        Stroke::new(1.0, GLASS_HAIRLINE),
        StrokeKind::Inside,
    );
    if selected {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(2.0, GLASS_ACCENT),
            StrokeKind::Outside,
        );
    } else if resp.hovered() || resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, GLASS_ACCENT.gamma_multiply(0.75)),
            StrokeKind::Outside,
        );
    }
    resp
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn labeled_row(
    ui: &mut egui::Ui,
    label: &str,
    label_w: f32,
    add_control: impl FnOnce(&mut egui::Ui, f32),
) {
    let row_h = control_h(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::M;
        ui.allocate_ui_with_layout(
            Vec2::new(label_w.max(24.0), row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(egui::Label::new(RichText::new(label).color(GLASS_TEXT_DIM)).truncate());
            },
        );
        let ctrl_w = ui.available_width().max(40.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ctrl_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_max_width(ctrl_w);
                add_control(ui, ctrl_w);
            },
        );
    });
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn empty_state(
    ui: &mut egui::Ui,
    icon: IconKind,
    msg: &str,
    action_label: Option<&str>,
) -> bool {
    let mut action_clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(sp::XL);
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        paint_icon(ui.painter(), icon_rect, icon, GLASS_MUTED);
        ui.add_space(sp::S);
        ui.label(RichText::new(msg).color(GLASS_MUTED));
        if let Some(label) = action_label {
            ui.add_space(sp::M);
            action_clicked = toned_button(ui, label, ButtonTone::Secondary, false, true).clicked();
        }
        ui.add_space(sp::XL);
    });
    action_clicked
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn hover_row_visible(ui: &egui::Ui, row_rect: Rect, selected: bool) -> bool {
    selected || ui.rect_contains_pointer(row_rect)
}

// Used in P2-P4 UI polish phases.
#[allow(dead_code)]
pub fn apply_recessed_input_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    let cr = CornerRadius::same(radius::CTRL);
    vis.extreme_bg_color = GLASS_INPUT_BG;
    vis.widgets.noninteractive.bg_fill = GLASS_INPUT_BG;
    vis.widgets.noninteractive.weak_bg_fill = GLASS_INPUT_BG;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
    vis.widgets.noninteractive.corner_radius = cr;

    vis.widgets.inactive.bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.weak_bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.inactive.corner_radius = cr;

    vis.widgets.hovered.bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.hovered.weak_bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = cr;

    vis.widgets.active.bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.weak_bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.bg_stroke = Stroke::new(1.2, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = cr;
}
