use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind,
    TextStyle, Vec2,
};

use super::super::icons::{IconKind, paint_icon};
use super::tokens::{
    GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_ACCENT_TINT_HOVER, GLASS_DANGER,
    GLASS_DANGER_TEXT, GLASS_DANGER_TINT, GLASS_DANGER_TINT_HOVER, GLASS_DANGER_TINT_PRESSED,
    GLASS_DISABLED, GLASS_FILL_HOVER, GLASS_FILL_PRESSED, GLASS_FILL_SUBTLE, GLASS_HAIRLINE,
    GLASS_INPUT_BG, GLASS_MUTED, GLASS_PRIMARY_BG, GLASS_PRIMARY_HOVER, GLASS_PRIMARY_PRESSED,
    GLASS_TEXT, GLASS_TEXT_DIM, control_h, icon_btn_side, radius, sp,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub(crate) fn paint_focus_ring(
    painter: &egui::Painter,
    rect: Rect,
    cr: CornerRadius,
    resp: &Response,
) {
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, GLASS_ACCENT),
            StrokeKind::Outside,
        );
    }
}

pub(crate) fn attach_tip(resp: Response, enabled: bool, tip: &str) -> Response {
    if tip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

pub(crate) fn attach_tip_lazy<F: FnOnce() -> String>(
    resp: Response,
    enabled: bool,
    tip_fn: F,
) -> Response {
    if enabled {
        resp.on_hover_ui(|ui| {
            let tip = tip_fn();
            if !tip.is_empty() {
                ui.label(tip);
            }
        })
    } else {
        resp.on_disabled_hover_ui(|ui| {
            let tip = tip_fn();
            if !tip.is_empty() {
                ui.label(tip);
            }
        })
    }
}

pub(crate) fn text_style_font(ui: &egui::Ui, style: TextStyle) -> FontId {
    ui.style()
        .text_styles
        .get(&style)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(super::super::DEFAULT_FONT_SIZE_PX))
}

pub(crate) fn button_font(ui: &egui::Ui) -> FontId {
    text_style_font(ui, TextStyle::Button)
}

pub(crate) fn measure_max_label_width(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let font = text_style_font(ui, TextStyle::Body);
    let painter = ui.painter();
    labels
        .iter()
        .map(|label| {
            painter
                .layout_no_wrap((*label).to_owned(), font.clone(), GLASS_TEXT)
                .size()
                .x
        })
        .fold(0.0f32, f32::max)
}

pub(crate) fn measure_toned_btn_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = button_font(ui);
    let w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, GLASS_TEXT)
        .size()
        .x;
    let h = control_h(ui);
    (w + sp::L * 2.0).ceil().max(h)
}

pub(crate) fn format_u32_ascii(mut n: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

pub(crate) fn format_u8_ascii(mut n: u8, buf: &mut [u8; 3]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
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
    toned_button_with_width(ui, label, tone, selected, enabled, None)
}

pub fn toned_button_full_width(
    ui: &mut egui::Ui,
    label: &str,
    tone: ButtonTone,
    selected: bool,
    enabled: bool,
) -> Response {
    toned_button_with_width(
        ui,
        label,
        tone,
        selected,
        enabled,
        Some(ui.available_width()),
    )
}

fn toned_button_with_width(
    ui: &mut egui::Ui,
    label: &str,
    tone: ButtonTone,
    selected: bool,
    enabled: bool,
    forced_width: Option<f32>,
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
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let h = control_h(ui);
    let natural_w = (galley.size().x + sp::L * 2.0).ceil().max(h);
    let w = forced_width.map_or(natural_w, |fw| fw.max(natural_w));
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
    let pos = Pos2::new(
        if galley.size().x <= inner.width() {
            inner.center().x - galley.size().x * 0.5
        } else {
            inner.left()
        },
        rect.center().y - galley.size().y * 0.5,
    );
    painter.with_clip_rect(inner).galley(pos, galley, fg);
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

pub fn icon_btn_lazy_tip(
    ui: &mut egui::Ui,
    kind: IconKind,
    tone: ButtonTone,
    enabled: bool,
    tip_fn: impl FnOnce() -> String,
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
    attach_tip_lazy(resp, actual_enabled, tip_fn)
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

struct SegmentedMetrics<'a> {
    font: &'a FontId,
    seg_h: f32,
    track_h: f32,
}

fn draw_segmented_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str, &str)],
    widths: &[f32],
    row: &[usize],
    metrics: &SegmentedMetrics<'_>,
) -> bool {
    let mut changed = false;
    let track_w = row.iter().map(|&idx| widths[idx]).sum::<f32>() + SEGMENT_INSET * 2.0;
    let (track, _) = ui.allocate_exact_size(Vec2::new(track_w, metrics.track_h), Sense::hover());
    ui.painter().rect_filled(
        track,
        CornerRadius::same(radius::CTRL + 1),
        GLASS_FILL_SUBTLE,
    );

    let mut x = track.left() + SEGMENT_INSET;
    for &idx in row {
        let (val, label, tip) = items[idx];
        let w = widths[idx];
        let rect = Rect::from_min_size(
            Pos2::new(x, track.top() + SEGMENT_INSET),
            Vec2::new(w, metrics.seg_h),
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

        let galley = painter.layout_no_wrap(label.to_owned(), metrics.font.clone(), fg);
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

/// Borderless segmented control: one subtle track; the selected segment is an accent-tinted
/// pill inside it. Wraps onto additional tracks when a single row exceeds available width.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str, &str)],
) -> bool {
    if items.is_empty() {
        return false;
    }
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

    let max_w = ui.available_width().max(1.0);
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut current_row: Vec<usize> = Vec::new();
    let mut row_w = 0.0_f32;
    for (idx, &w) in widths.iter().enumerate() {
        if !current_row.is_empty() && row_w + w + SEGMENT_INSET * 2.0 > max_w + 0.5 {
            rows.push(current_row);
            current_row = Vec::new();
            row_w = 0.0;
        }
        current_row.push(idx);
        row_w += w;
    }
    if !current_row.is_empty() {
        rows.push(current_row);
    }

    let metrics = SegmentedMetrics {
        font: &font,
        seg_h,
        track_h: h,
    };
    if rows.len() == 1 {
        return draw_segmented_row(ui, current, items, &widths, &rows[0], &metrics);
    }
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = sp::XS;
        for row in &rows {
            if draw_segmented_row(ui, current, items, &widths, row, &metrics) {
                changed = true;
            }
        }
    });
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
