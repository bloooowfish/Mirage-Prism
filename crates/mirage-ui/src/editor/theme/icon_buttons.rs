use egui::{
    Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextStyle, Vec2,
};

use super::super::icons::{IconKind, paint_icon};
use super::super::rgba_glass;
use super::tokens::{
    GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_ACCENT_TINT_HOVER, GLASS_BTN_BG,
    GLASS_BTN_HOVER, GLASS_BTN_STROKE, GLASS_FILL_HOVER, GLASS_FILL_PRESSED, GLASS_FILL_SUBTLE,
    GLASS_MUTED, GLASS_TEXT, radius,
};
use super::widgets::{attach_tip, button_font, text_style_font};

pub fn icon_button(
    ui: &mut egui::Ui,
    kind: IconKind,
    size: Vec2,
    color: Color32,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let bg = if !enabled {
        GLASS_FILL_SUBTLE.gamma_multiply(0.6)
    } else if resp.is_pointer_button_down_on() {
        GLASS_FILL_PRESSED
    } else if resp.hovered() {
        GLASS_FILL_HOVER
    } else {
        GLASS_FILL_SUBTLE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::CTRL), bg);

    let icon_side = (size.x.min(size.y) * 0.62).clamp(10.0, 22.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    let fg = if enabled {
        color
    } else {
        color.gamma_multiply(0.38)
    };
    paint_icon(painter, icon_rect, kind, fg);

    attach_tip(resp, enabled, tooltip)
}

pub fn frameless_icon_button(
    ui: &mut egui::Ui,
    kind: IconKind,
    size: Vec2,
    color: Color32,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    if enabled && resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(radius::CTRL),
            rgba_glass(255, 255, 255, 22),
        );
    }
    let icon_side = (size.x.min(size.y) * 0.66).clamp(10.0, 20.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    let fg = if enabled {
        color
    } else {
        color.gamma_multiply(0.35)
    };
    paint_icon(painter, icon_rect, kind, fg);

    attach_tip(resp, enabled, tooltip)
}

pub fn selectable_icon_button(
    ui: &mut egui::Ui,
    selected: bool,
    kind: IconKind,
    size: Vec2,
    color: Color32,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected && resp.hovered() {
        GLASS_ACCENT_TINT_HOVER
    } else if selected {
        GLASS_ACCENT_TINT
    } else if resp.hovered() {
        GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(radius::CTRL), bg);
    }
    let icon_side = (size.x.min(size.y) * 0.64).clamp(10.0, 20.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    let fg = if selected { GLASS_ACCENT } else { color };
    paint_icon(painter, icon_rect, kind, fg);

    attach_tip(resp, true, tooltip)
}

pub fn dropdown_label_button(
    ui: &mut egui::Ui,
    selected: bool,
    text: &str,
    tooltip: &str,
) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT);
    let pad_x = 7.0;
    let chevron_side = (font_h * 0.72).clamp(9.0, 15.0);
    let gap = 4.0;
    let btn_h = (font_h + 8.0).round().max(22.0);
    let btn_w = (pad_x * 2.0 + galley.size().x + gap + chevron_side).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());

    let (bg, fg) = match (selected, resp.hovered()) {
        (true, true) => (GLASS_ACCENT_TINT_HOVER, GLASS_ACCENT_TEXT),
        (true, false) => (GLASS_ACCENT_TINT, GLASS_ACCENT_TEXT),
        (false, true) => (GLASS_FILL_HOVER, GLASS_TEXT),
        (false, false) => (Color32::TRANSPARENT, GLASS_TEXT),
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(radius::CTRL), bg);
    }
    let text_pos = Pos2::new(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, fg);

    let chevron_center = Pos2::new(rect.right() - pad_x - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, GLASS_MUTED);

    attach_tip(resp, true, tooltip)
}

pub fn dropdown_title_button(
    ui: &mut egui::Ui,
    text: &str,
    color: Color32,
    max_text_w: f32,
    tooltip: &str,
) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font_id, color);
    let pad_x = 7.0;
    let chevron_side = (font_h * 0.72).clamp(9.0, 15.0);
    let gap = 5.0;
    let btn_h = (font_h + 8.0).round().max(22.0);
    let text_w = galley.size().x.min(max_text_w.max(48.0));
    let btn_w = (pad_x * 2.0 + text_w + gap + chevron_side).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());

    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(radius::CTRL), GLASS_FILL_HOVER);
    }
    let text_clip = Rect::from_min_max(
        Pos2::new(rect.left() + pad_x, rect.top()),
        Pos2::new(rect.right() - pad_x - chevron_side - gap, rect.bottom()),
    );
    let text_pos = Pos2::new(text_clip.left(), rect.center().y - galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(text_pos, galley, color);

    let chevron_center = Pos2::new(rect.right() - pad_x - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, color);

    attach_tip(resp, true, tooltip)
}

pub fn dropdown_box_button(ui: &mut egui::Ui, text: &str, size: Vec2, tooltip: &str) -> Response {
    dropdown_box_button_with_lead(ui, text, size, tooltip, 0.0).0
}

/// Combo-box style field. When `lead_side > 0`, reserves a square slot of that side before the
/// text and returns its rect so the caller can paint the current value's icon into it.
pub fn dropdown_box_button_with_lead(
    ui: &mut egui::Ui,
    text: &str,
    size: Vec2,
    tooltip: &str,
    lead_side: f32,
) -> (Response, Option<Rect>) {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT);
    let ink = galley.mesh_bounds;
    let height = size.y.max(ink.height().ceil() + 2.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size.x, height), Sense::click());
    let bg = if resp.hovered() {
        GLASS_BTN_HOVER
    } else {
        GLASS_BTN_BG
    };
    let border = if resp.hovered() {
        GLASS_ACCENT
    } else {
        GLASS_BTN_STROKE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::CTRL), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius::CTRL),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let pad_x = 7.0;
    let chevron_side = (font_h * 0.72).clamp(9.0, 15.0);
    let gap = 4.0;
    let lead_rect = (lead_side > 0.0).then(|| {
        let side = lead_side.min(rect.height() - 4.0).max(8.0);
        Rect::from_center_size(
            Pos2::new(rect.left() + 3.0 + side * 0.5, rect.center().y),
            Vec2::splat(side),
        )
    });
    let text_left = lead_rect.map_or(rect.left() + pad_x, |r| r.right() + 6.0);
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 1.0),
        Pos2::new(
            (rect.right() - pad_x - chevron_side - gap).max(text_left),
            rect.bottom() - 1.0,
        ),
    );
    let mut text_y = rect.center().y - galley.size().y * 0.5;
    if ink.is_positive() {
        // Fallback fonts can paint descenders below the nominal line box.
        let top = text_clip.top() - ink.top();
        text_y = text_y.clamp(top, (text_clip.bottom() - ink.bottom()).max(top));
    }
    let text_pos = Pos2::new(text_clip.left(), text_y);
    painter
        .with_clip_rect(text_clip)
        .galley(text_pos, galley, GLASS_TEXT);

    let chevron_center = Pos2::new(rect.right() - pad_x - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, GLASS_MUTED);

    (attach_tip(resp, true, tooltip), lead_rect)
}

pub fn icon_text_full_width_button(
    ui: &mut egui::Ui,
    selected: bool,
    kind: IconKind,
    text: &str,
    icon_color: Color32,
    tooltip: &str,
) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT);
    let pad_x = 7.0;
    let icon_side = (font_h * 0.92).clamp(11.0, 18.0);
    let gap = 6.0;
    let btn_h = (font_h + 8.0).round().max(22.0);
    let btn_w = ui.available_width().max(80.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());

    let bg = if selected {
        if resp.hovered() {
            GLASS_ACCENT_TINT_HOVER
        } else {
            GLASS_ACCENT_TINT
        }
    } else if resp.is_pointer_button_down_on() {
        GLASS_FILL_PRESSED
    } else if resp.hovered() {
        GLASS_FILL_HOVER
    } else {
        GLASS_FILL_SUBTLE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::CTRL), bg);

    let icon_center = Pos2::new(rect.left() + pad_x + icon_side * 0.5, rect.center().y);
    let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_side));
    paint_icon(painter, icon_rect, kind, icon_color);

    let text_left = rect.left() + pad_x + icon_side + gap;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 1.0),
        Pos2::new((rect.right() - pad_x).max(text_left), rect.bottom() - 1.0),
    );
    let text_pos = Pos2::new(text_left, rect.center().y - galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(text_pos, galley, GLASS_TEXT);

    attach_tip(resp, true, tooltip)
}

pub fn paint_inline_icon_label(ui: &mut egui::Ui, kind: IconKind, text: &str, color: Color32) {
    let font_id = text_style_font(ui, TextStyle::Body);
    let font_h = font_id.size;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font_id, color);
    let icon_side = (font_h * 0.90).clamp(11.0, 18.0);
    let gap = 4.0;
    let total = Vec2::new(
        (icon_side + gap + galley.size().x).ceil(),
        galley.size().y.max(icon_side),
    );
    let (rect, _) = ui.allocate_exact_size(total, Sense::hover());
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + icon_side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    let painter = ui.painter();
    paint_icon(painter, icon_rect, kind, color);
    painter.galley(
        Pos2::new(
            rect.left() + icon_side + gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
}
