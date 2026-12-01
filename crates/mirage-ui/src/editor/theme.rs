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
pub const GLASS_HUD_BG: Color32 = rgba_glass(12, 15, 22, 190);
#[cfg(test)]
pub(crate) const GLASS_PANEL_BG: Color32 = GLASS_HUD_BG;
pub(crate) const GLASS_OVERLAY_BG: Color32 = rgba_glass(11, 14, 21, 212);
pub(crate) const GLASS_POPUP_BG: Color32 = rgba_glass(14, 17, 25, 246);
pub(crate) const GLASS_SECTION_BG: Color32 = rgba_glass(255, 255, 255, 10);
pub(crate) const GLASS_INPUT_BG: Color32 = rgba_glass(8, 10, 16, 225);
pub(crate) const GLASS_INPUT_HOVER_BG: Color32 = rgba_glass(12, 16, 26, 240);
pub(crate) const GLASS_INPUT_STROKE: Color32 = rgba_glass(255, 255, 255, 28);
pub(crate) const GLASS_BORDER: Color32 = rgba_glass(255, 255, 255, 20);
pub(crate) const GLASS_HAIRLINE: Color32 = rgba_glass(255, 255, 255, 16);
pub(crate) const GLASS_ROW_HOVER: Color32 = rgba_glass(255, 255, 255, 14);

// Buttons & selection
pub(crate) const GLASS_BTN_BG: Color32 = rgba_glass(42, 50, 68, 220);
pub(crate) const GLASS_BTN_HOVER: Color32 = rgba_glass(58, 70, 94, 238);
pub(crate) const GLASS_BTN_ACTIVE: Color32 = rgba_glass(72, 88, 118, 245);
pub(crate) const GLASS_BTN_STROKE: Color32 = rgba_glass(255, 255, 255, 42);
pub(crate) const GLASS_BAR_BG: Color32 = rgba_glass(12, 15, 22, 206);
pub(crate) const GLASS_PLACEHOLDER: Color32 = rgba_glass(30, 36, 48, 145);

// Borderless button language: buttons are expressed by fill, never by an outline.
// Outlines are reserved for inputs (text fields, combo boxes) and the focus ring.
pub(crate) const GLASS_FILL_SUBTLE: Color32 = rgba_glass(255, 255, 255, 13);
pub(crate) const GLASS_FILL_HOVER: Color32 = rgba_glass(255, 255, 255, 26);
pub(crate) const GLASS_FILL_PRESSED: Color32 = rgba_glass(255, 255, 255, 36);
pub(crate) const GLASS_ACCENT_TINT: Color32 = rgba_glass(92, 178, 255, 46);
pub(crate) const GLASS_ACCENT_TINT_HOVER: Color32 = rgba_glass(92, 178, 255, 64);
pub(crate) const GLASS_ACCENT_TEXT: Color32 = Color32::from_rgb(170, 214, 255);
pub(crate) const GLASS_PRIMARY_BG: Color32 = rgba_glass(44, 104, 172, 235);
pub(crate) const GLASS_PRIMARY_HOVER: Color32 = rgba_glass(56, 122, 196, 242);
pub(crate) const GLASS_PRIMARY_PRESSED: Color32 = rgba_glass(66, 136, 214, 248);
pub(crate) const GLASS_DANGER_TINT: Color32 = rgba_glass(235, 92, 92, 30);
pub(crate) const GLASS_DANGER_TINT_HOVER: Color32 = rgba_glass(235, 92, 92, 52);
pub(crate) const GLASS_DANGER_TINT_PRESSED: Color32 = rgba_glass(235, 92, 92, 70);

// Text 3-tier + Disabled
pub const GLASS_TEXT: Color32 = Color32::from_rgb(232, 237, 246);
pub(crate) const GLASS_TEXT_DIM: Color32 = Color32::from_rgb(194, 202, 216);
pub const GLASS_MUTED: Color32 = Color32::from_rgb(154, 164, 184);
pub(crate) const GLASS_DISABLED: Color32 = Color32::from_rgb(107, 115, 133);

// Status & Axis
pub(crate) const GLASS_ACCENT: Color32 = Color32::from_rgb(92, 178, 255);
pub(crate) const GLASS_AMBER: Color32 = Color32::from_rgb(245, 185, 76);
pub(crate) const GLASS_DANGER: Color32 = Color32::from_rgb(235, 92, 92);
pub const GLASS_OK: Color32 = Color32::from_rgb(108, 212, 138);
pub(crate) const GLASS_WARN_TEXT: Color32 = Color32::from_rgb(240, 150, 110);
pub(crate) const GLASS_DANGER_BG: Color32 = rgba_glass(58, 22, 26, 228);
pub const GLASS_DANGER_TEXT: Color32 = Color32::from_rgb(255, 198, 198);
pub(crate) const AXIS_X: Color32 = Color32::from_rgb(240, 108, 108);
pub(crate) const AXIS_Y: Color32 = Color32::from_rgb(108, 216, 138);
pub(crate) const AXIS_Z: Color32 = Color32::from_rgb(104, 176, 248);

pub fn control_h(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.clamp(18.0, 24.0)
}

pub fn row_h(ui: &egui::Ui) -> f32 {
    (control_h(ui) + 2.0).round()
}

pub fn icon_btn_side(ui: &egui::Ui) -> f32 {
    control_h(ui)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    Row,
    Card,
    Tile,
}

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
        .fill(GLASS_ACCENT_TINT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(radius::CARD))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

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

fn attach_tip(resp: Response, enabled: bool, tip: &str) -> Response {
    if tip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

fn button_font(ui: &egui::Ui) -> FontId {
    ui.style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(super::DEFAULT_FONT_SIZE_PX))
}

fn toned_button_colors(
    tone: ButtonTone,
    selected: bool,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    // Borderless: the second tuple slot (border) is always transparent; fill carries state.
    let none = Color32::TRANSPARENT;
    if !enabled {
        let bg = if tone == ButtonTone::Ghost {
            none
        } else {
            GLASS_FILL_SUBTLE.gamma_multiply(0.6)
        };
        return (bg, none, GLASS_DISABLED);
    }
    match tone {
        ButtonTone::Primary => {
            let bg = if pressed {
                GLASS_PRIMARY_PRESSED
            } else if hovered {
                GLASS_PRIMARY_HOVER
            } else {
                GLASS_PRIMARY_BG
            };
            (bg, none, Color32::WHITE)
        }
        ButtonTone::Secondary | ButtonTone::Ghost if selected => {
            let bg = if hovered || pressed {
                GLASS_ACCENT_TINT_HOVER
            } else {
                GLASS_ACCENT_TINT
            };
            (bg, none, GLASS_ACCENT_TEXT)
        }
        ButtonTone::Secondary => {
            let bg = if pressed {
                GLASS_FILL_PRESSED
            } else if hovered {
                GLASS_FILL_HOVER
            } else {
                GLASS_FILL_SUBTLE
            };
            let fg = if hovered || pressed {
                Color32::WHITE
            } else {
                GLASS_TEXT
            };
            (bg, none, fg)
        }
        ButtonTone::Ghost => {
            let bg = if pressed {
                GLASS_FILL_PRESSED
            } else if hovered {
                GLASS_FILL_HOVER
            } else {
                none
            };
            let fg = if hovered || pressed {
                GLASS_TEXT
            } else {
                GLASS_TEXT_DIM
            };
            (bg, none, fg)
        }
        ButtonTone::Danger => {
            let bg = if pressed {
                GLASS_DANGER_TINT_PRESSED
            } else if hovered {
                GLASS_DANGER_TINT_HOVER
            } else {
                GLASS_DANGER_TINT
            };
            (bg, none, GLASS_DANGER_TEXT)
        }
    }
}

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

fn icon_btn_colors(
    tone: ButtonTone,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    let none = Color32::TRANSPARENT;
    if !enabled {
        return match tone {
            ButtonTone::Ghost | ButtonTone::Danger => (none, none, GLASS_DISABLED),
            ButtonTone::Primary | ButtonTone::Secondary => {
                (GLASS_FILL_SUBTLE.gamma_multiply(0.6), none, GLASS_DISABLED)
            }
        };
    }
    match tone {
        ButtonTone::Danger => {
            if pressed {
                (GLASS_DANGER_TINT_PRESSED, none, GLASS_DANGER_TEXT)
            } else if hovered {
                (GLASS_DANGER_TINT_HOVER, none, GLASS_DANGER)
            } else {
                (none, none, GLASS_MUTED)
            }
        }
        ButtonTone::Ghost => {
            if pressed {
                (GLASS_FILL_PRESSED, none, Color32::WHITE)
            } else if hovered {
                (GLASS_FILL_HOVER, none, GLASS_TEXT)
            } else {
                (none, none, GLASS_MUTED)
            }
        }
        ButtonTone::Secondary | ButtonTone::Primary => {
            toned_button_colors(tone, false, true, hovered, pressed)
        }
    }
}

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

pub fn paint_left_accent_bar(painter: &egui::Painter, rect: Rect, color: Color32) {
    let bar_w = 2.5_f32.min(rect.width());
    let inset_x = 1.5_f32.min((rect.width() - bar_w).max(0.0));
    let inset_y = f32::from(radius::CARD).min((rect.height() - 4.0).max(0.0) * 0.5);
    let bar = Rect::from_min_max(
        Pos2::new(rect.min.x + inset_x, rect.min.y + inset_y),
        Pos2::new(rect.min.x + inset_x + bar_w, rect.max.y - inset_y),
    );
    painter.rect_filled(bar, CornerRadius::same(2), color);
}

/// Inner inset between the segmented track and its segments.
const SEGMENT_INSET: f32 = 2.0;

/// Borderless segmented control: one subtle track; the selected segment is an accent-tinted
/// pill inside it. No per-segment outlines.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str, &str)],
) -> bool {
    if items.is_empty() {
        return false;
    }
    let mut changed = false;
    let font = button_font(ui);
    let mut widths = Vec::with_capacity(items.len());
    let mut max_text_h = 0.0_f32;
    for (_, label, _) in items {
        let size = ui
            .painter()
            .layout_no_wrap((*label).to_owned(), font.clone(), GLASS_TEXT)
            .size();
        max_text_h = max_text_h.max(size.y);
        widths.push(size.x);
    }
    let seg_h = (control_h(ui) - SEGMENT_INSET * 2.0).max(max_text_h.ceil() + 4.0);
    let h = seg_h + SEGMENT_INSET * 2.0;
    for w in &mut widths {
        *w = (*w + sp::L * 2.0).ceil().max(seg_h);
    }
    let track_w = widths.iter().sum::<f32>() + SEGMENT_INSET * 2.0;
    let (track, _) = ui.allocate_exact_size(Vec2::new(track_w, h), Sense::hover());
    ui.painter().rect_filled(
        track,
        CornerRadius::same(radius::CTRL + 1),
        GLASS_FILL_SUBTLE,
    );

    let mut x = track.left() + SEGMENT_INSET;
    for (idx, (&(val, label, tip), &w)) in items.iter().zip(&widths).enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(x, track.top() + SEGMENT_INSET),
            Vec2::new(w, seg_h),
        );
        x += w;
        let id = ui.auto_id_with(("mp_segment", idx));
        let resp = ui.interact(rect, id, Sense::click());
        let selected = *current == val;
        let (bg, fg) = if selected {
            (GLASS_ACCENT_TINT, GLASS_ACCENT_TEXT)
        } else if resp.is_pointer_button_down_on() {
            (GLASS_FILL_PRESSED, Color32::WHITE)
        } else if resp.hovered() {
            (GLASS_FILL_HOVER, GLASS_TEXT)
        } else {
            (Color32::TRANSPARENT, GLASS_TEXT_DIM)
        };
        let cr = CornerRadius::same(radius::CTRL - 1);
        let painter = ui.painter();
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, cr, bg);
        }
        paint_focus_ring(painter, rect, cr, &resp);

        let galley = painter.layout_no_wrap(label.to_owned(), font.clone(), fg);
        let pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        painter
            .with_clip_rect(rect.shrink2(Vec2::new(sp::XS, 0.0)))
            .galley(pos, galley, fg);

        let resp = attach_tip(resp, true, tip);
        if resp.clicked() && !selected {
            *current = val;
            changed = true;
        }
    }
    changed
}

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

#[cfg(test)]
pub fn hover_row_visible(ui: &egui::Ui, row_rect: Rect, selected: bool) -> bool {
    selected || ui.rect_contains_pointer(row_rect)
}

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
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_BTN_STROKE);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = cr;

    vis.widgets.active.bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.weak_bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.bg_stroke = Stroke::new(1.2, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = cr;

    for w in [
        &mut vis.widgets.noninteractive,
        &mut vis.widgets.inactive,
        &mut vis.widgets.hovered,
        &mut vis.widgets.active,
        &mut vis.widgets.open,
    ] {
        w.expansion = 0.0;
    }
}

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
