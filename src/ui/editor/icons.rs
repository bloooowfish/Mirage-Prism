use std::f32::consts::{FRAC_PI_2, TAU};

use egui::epaint::{Mesh, PathShape};
use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, TextStyle, Vec2,
};

use super::{
    DEFAULT_FONT_SIZE_PX, GLASS_ACCENT, GLASS_BORDER, GLASS_CARD_BG, GLASS_CARD_SELECTED,
    GLASS_MUTED, GLASS_TEXT,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconKind {
    Undo,
    Redo,
    ChevronUp,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    PanelRight,
    Close,
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Pin,
    PinActive,
    Sun,
    GridView,
    ListView,
    Ungroup,
    Check,
    NoDye,
    FontSize,
    HudHide,
    Star,
    StarOutline,
    Gear,
}

struct IconCanvas {
    origin: Pos2,
    side: f32,
    stroke: Stroke,
}

impl IconCanvas {
    fn new(rect: Rect, color: Color32) -> Self {
        let side = rect.width().min(rect.height()).max(6.0);
        let center = rect.center();
        let origin = Pos2::new(center.x - side * 0.5, center.y - side * 0.5);
        let width = (side * 0.115).clamp(1.25, 2.2);
        Self {
            origin,
            side,
            stroke: Stroke::new(width, color),
        }
    }

    fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x * self.side, self.origin.y + y * self.side)
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(self.pt(x0, y0), self.pt(x1, y1))
    }

    fn path(&self, painter: &egui::Painter, pts: &[(f32, f32)], closed: bool) {
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        painter.add(Shape::Path(PathShape {
            points,
            closed,
            fill: Color32::TRANSPARENT,
            stroke: self.stroke.into(),
        }));
    }
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, kind: IconKind, color: Color32) {
    let c = IconCanvas::new(rect, color);
    match kind {
        IconKind::Undo => paint_undo_redo(painter, &c, false),
        IconKind::Redo => paint_undo_redo(painter, &c, true),
        IconKind::ChevronUp => {
            c.path(painter, &[(0.22, 0.64), (0.50, 0.34), (0.78, 0.64)], false);
        }
        IconKind::ChevronDown => {
            c.path(painter, &[(0.22, 0.36), (0.50, 0.66), (0.78, 0.36)], false);
        }
        IconKind::ChevronLeft => {
            c.path(painter, &[(0.64, 0.22), (0.34, 0.50), (0.64, 0.78)], false);
        }
        IconKind::ChevronRight => {
            c.path(painter, &[(0.36, 0.22), (0.66, 0.50), (0.36, 0.78)], false);
        }
        IconKind::PanelRight => paint_panel_right(painter, &c, color),
        IconKind::Close => {
            painter.line_segment([c.pt(0.24, 0.24), c.pt(0.76, 0.76)], c.stroke);
            painter.line_segment([c.pt(0.76, 0.24), c.pt(0.24, 0.76)], c.stroke);
        }
        IconKind::Check => {
            c.path(painter, &[(0.18, 0.53), (0.41, 0.75), (0.83, 0.27)], false);
        }
        IconKind::Eye => paint_eye(painter, &c, color, false),
        IconKind::EyeOff => paint_eye(painter, &c, color, true),
        IconKind::Lock => paint_padlock(painter, &c, color, true),
        IconKind::Unlock => paint_padlock(painter, &c, color, false),
        IconKind::Pin => paint_pin(painter, &c, color, false),
        IconKind::PinActive => paint_pin(painter, &c, color, true),
        IconKind::Sun => paint_sun(painter, &c, color),
        IconKind::GridView => paint_grid_view(painter, &c),
        IconKind::ListView => paint_list_view(painter, &c, color),
        IconKind::Ungroup => paint_ungroup(painter, &c),
        IconKind::NoDye => paint_no_dye(painter, &c),
        IconKind::FontSize => paint_font_size(painter, &c),
        IconKind::HudHide => paint_hud_hide(painter, &c, color),
        IconKind::Star => paint_star(painter, &c, color, true),
        IconKind::StarOutline => paint_star(painter, &c, color, false),
        IconKind::Gear => paint_gear(painter, &c, color),
    }
}

fn paint_undo_redo(painter: &egui::Painter, c: &IconCanvas, mirror_x: bool) {
    let fx = |x: f32| if mirror_x { 1.0 - x } else { x };
    c.path(
        painter,
        &[(fx(0.38), 0.19), (fx(0.18), 0.37), (fx(0.38), 0.55)],
        false,
    );
    c.path(
        painter,
        &[
            (fx(0.22), 0.37),
            (fx(0.60), 0.37),
            (fx(0.75), 0.43),
            (fx(0.81), 0.56),
            (fx(0.75), 0.70),
            (fx(0.60), 0.76),
            (fx(0.32), 0.76),
        ],
        false,
    );
}

fn paint_eye(painter: &egui::Painter, c: &IconCanvas, color: Color32, slashed: bool) {
    c.path(
        painter,
        &[
            (0.10, 0.50),
            (0.28, 0.30),
            (0.50, 0.24),
            (0.72, 0.30),
            (0.90, 0.50),
            (0.72, 0.70),
            (0.50, 0.76),
            (0.28, 0.70),
        ],
        true,
    );
    let pupil_r = (c.side * 0.14).max(1.5);
    if slashed {
        painter.circle_stroke(c.pt(0.50, 0.50), pupil_r, c.stroke);
        painter.line_segment([c.pt(0.18, 0.82), c.pt(0.82, 0.18)], c.stroke);
    } else {
        painter.circle_filled(c.pt(0.50, 0.50), pupil_r, color);
    }
}

fn paint_padlock(painter: &egui::Painter, c: &IconCanvas, color: Color32, locked: bool) {
    let body = c.rect(0.20, 0.46, 0.80, 0.86);
    if locked {
        painter.rect_filled(body, CornerRadius::same(2), color.gamma_multiply(0.22));
    }
    painter.rect_stroke(
        body,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    if locked {
        c.path(
            painter,
            &[
                (0.33, 0.46),
                (0.33, 0.30),
                (0.41, 0.19),
                (0.50, 0.16),
                (0.59, 0.19),
                (0.67, 0.30),
                (0.67, 0.46),
            ],
            false,
        );
        painter.circle_filled(c.pt(0.50, 0.65), (c.side * 0.08).max(1.2), color);
    } else {
        c.path(
            painter,
            &[
                (0.33, 0.46),
                (0.33, 0.28),
                (0.42, 0.17),
                (0.55, 0.16),
                (0.66, 0.22),
            ],
            false,
        );
    }
}

fn paint_pin(painter: &egui::Painter, c: &IconCanvas, color: Color32, filled: bool) {
    let poly = vec![
        c.pt(0.31, 0.18),
        c.pt(0.69, 0.18),
        c.pt(0.62, 0.46),
        c.pt(0.76, 0.58),
        c.pt(0.24, 0.58),
        c.pt(0.38, 0.46),
    ];
    if filled {
        painter.add(Shape::Path(PathShape {
            points: poly.clone(),
            closed: true,
            fill: color.gamma_multiply(0.35),
            stroke: c.stroke.into(),
        }));
    } else {
        painter.add(Shape::Path(PathShape {
            points: poly,
            closed: true,
            fill: Color32::TRANSPARENT,
            stroke: c.stroke.into(),
        }));
    }
    painter.line_segment([c.pt(0.50, 0.58), c.pt(0.50, 0.88)], c.stroke);
}

fn paint_sun(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let center = c.pt(0.50, 0.50);
    let core_r = (c.side * 0.18).max(2.0);
    painter.circle_filled(center, core_r, color);
    let r_in = c.side * 0.29;
    let r_out = c.side * 0.43;
    for i in 0..8 {
        let ang = (i as f32) * (TAU / 8.0);
        let (sin_a, cos_a) = ang.sin_cos();
        let p0 = Pos2::new(center.x + cos_a * r_in, center.y + sin_a * r_in);
        let p1 = Pos2::new(center.x + cos_a * r_out, center.y + sin_a * r_out);
        painter.line_segment([p0, p1], c.stroke);
    }
}

fn paint_grid_view(painter: &egui::Painter, c: &IconCanvas) {
    let cells = [
        c.rect(0.15, 0.15, 0.44, 0.44),
        c.rect(0.56, 0.15, 0.85, 0.44),
        c.rect(0.15, 0.56, 0.44, 0.85),
        c.rect(0.56, 0.56, 0.85, 0.85),
    ];
    for r in cells {
        painter.rect_stroke(r, CornerRadius::same(1), c.stroke, egui::StrokeKind::Inside);
    }
}

fn paint_list_view(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let dot_r = (c.side * 0.065).max(1.1);
    for y in [0.25, 0.50, 0.75] {
        painter.circle_filled(c.pt(0.20, y), dot_r, color);
        painter.line_segment([c.pt(0.35, y), c.pt(0.86, y)], c.stroke);
    }
}

fn paint_ungroup(painter: &egui::Painter, c: &IconCanvas) {
    let outer = c.rect(0.16, 0.16, 0.84, 0.84);
    painter.rect_stroke(
        outer,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    painter.line_segment([c.pt(0.32, 0.50), c.pt(0.68, 0.50)], c.stroke);
}

fn paint_no_dye(painter: &egui::Painter, c: &IconCanvas) {
    let center = c.pt(0.50, 0.50);
    let r = c.side * 0.34;
    painter.circle_stroke(center, r, c.stroke);
    let d = r * 0.707;
    painter.line_segment(
        [
            Pos2::new(center.x - d, center.y + d),
            Pos2::new(center.x + d, center.y - d),
        ],
        c.stroke,
    );
}

fn paint_font_size(painter: &egui::Painter, c: &IconCanvas) {
    c.path(painter, &[(0.12, 0.80), (0.35, 0.20), (0.58, 0.80)], false);
    painter.line_segment([c.pt(0.20, 0.61), c.pt(0.50, 0.61)], c.stroke);
    c.path(painter, &[(0.62, 0.80), (0.76, 0.44), (0.90, 0.80)], false);
    painter.line_segment([c.pt(0.67, 0.68), c.pt(0.85, 0.68)], c.stroke);
}

fn paint_hud_hide(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    c.path(painter, &[(0.12, 0.30), (0.12, 0.14), (0.28, 0.14)], false);
    c.path(painter, &[(0.72, 0.14), (0.88, 0.14), (0.88, 0.30)], false);
    c.path(painter, &[(0.12, 0.70), (0.12, 0.86), (0.28, 0.86)], false);
    c.path(painter, &[(0.72, 0.86), (0.88, 0.86), (0.88, 0.70)], false);
    c.path(
        painter,
        &[
            (0.24, 0.50),
            (0.38, 0.36),
            (0.50, 0.33),
            (0.62, 0.36),
            (0.76, 0.50),
            (0.62, 0.64),
            (0.50, 0.67),
            (0.38, 0.64),
        ],
        true,
    );
    painter.circle_filled(c.pt(0.50, 0.50), (c.side * 0.10).max(1.3), color);
}

fn paint_star(painter: &egui::Painter, c: &IconCanvas, color: Color32, filled: bool) {
    let center = c.pt(0.50, 0.52);
    let r_out = c.side * 0.43;
    let r_in = c.side * 0.19;
    let mut ring = Vec::with_capacity(10);
    for k in 0..10 {
        let ang = -FRAC_PI_2 + (k as f32) * (TAU / 10.0);
        let r = if k % 2 == 0 { r_out } else { r_in };
        let (sin_a, cos_a) = ang.sin_cos();
        ring.push(Pos2::new(center.x + cos_a * r, center.y + sin_a * r));
    }
    if filled {
        let mut mesh = Mesh::default();
        mesh.colored_vertex(center, color);
        for &pt in &ring {
            mesh.colored_vertex(pt, color);
        }
        for k in 0..10u32 {
            mesh.add_triangle(0, 1 + k, 1 + ((k + 1) % 10));
        }
        painter.add(Shape::mesh(mesh));
        painter.add(Shape::Path(PathShape {
            points: ring,
            closed: true,
            fill: Color32::TRANSPARENT,
            stroke: Stroke::new((c.stroke.width * 0.65).clamp(0.9, 1.4), color).into(),
        }));
    } else {
        painter.add(Shape::Path(PathShape {
            points: ring,
            closed: true,
            fill: Color32::TRANSPARENT,
            stroke: c.stroke.into(),
        }));
    }
}

fn paint_gear(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let center = c.pt(0.50, 0.50);
    let r_mid = c.side * 0.25;
    let ring_w = (c.side * 0.145).clamp(1.4, 2.8);
    let tooth_w = (c.side * 0.165).clamp(1.6, 3.2);
    let tooth_stroke = Stroke::new(tooth_w, color);
    let r_in = c.side * 0.29;
    let r_out = c.side * 0.44;
    for i in 0..8 {
        let ang = (i as f32) * (TAU / 8.0);
        let (sin_a, cos_a) = ang.sin_cos();
        let p0 = Pos2::new(center.x + cos_a * r_in, center.y + sin_a * r_in);
        let p1 = Pos2::new(center.x + cos_a * r_out, center.y + sin_a * r_out);
        painter.line_segment([p0, p1], tooth_stroke);
    }
    painter.circle_stroke(center, r_mid, Stroke::new(ring_w, color));
}

fn paint_panel_right(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let outer = c.rect(0.14, 0.18, 0.86, 0.82);
    let right_pane = c.rect(0.60, 0.18, 0.86, 0.82);
    painter.rect_filled(
        right_pane,
        CornerRadius::same(1),
        color.gamma_multiply(0.28),
    );
    painter.rect_stroke(
        outer,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    painter.line_segment([c.pt(0.60, 0.18), c.pt(0.60, 0.82)], c.stroke);
}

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
        Color32::from_rgba_premultiplied(20, 24, 33, 150)
    } else if resp.is_pointer_button_down_on() {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(40, 48, 66, 230)
    } else {
        GLASS_CARD_BG
    };
    let border = if enabled && resp.hovered() {
        GLASS_ACCENT
    } else {
        GLASS_BORDER
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let icon_side = (size.x.min(size.y) * 0.62).clamp(10.0, 22.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    let fg = if enabled {
        color
    } else {
        color.gamma_multiply(0.38)
    };
    paint_icon(painter, icon_rect, kind, fg);

    attach_tooltip(resp, enabled, tooltip)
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
            CornerRadius::same(4),
            Color32::from_rgba_premultiplied(255, 255, 255, 22),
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

    attach_tooltip(resp, enabled, tooltip)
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
    let bg = if selected {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(40, 48, 66, 210)
    } else {
        Color32::TRANSPARENT
    };
    let border = if selected {
        GLASS_ACCENT
    } else if resp.hovered() {
        GLASS_BORDER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(4), bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
    let icon_side = (size.x.min(size.y) * 0.64).clamp(10.0, 20.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    let fg = if selected { GLASS_ACCENT } else { color };
    paint_icon(painter, icon_rect, kind, fg);

    attach_tooltip(resp, true, tooltip)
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

    let (bg, border, fg) = if selected {
        (GLASS_CARD_SELECTED, GLASS_ACCENT, GLASS_TEXT)
    } else if resp.hovered() {
        (
            Color32::from_rgba_premultiplied(40, 48, 66, 210),
            GLASS_BORDER,
            GLASS_TEXT,
        )
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, GLASS_TEXT)
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(4), bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
    let text_pos = Pos2::new(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, fg);

    let chevron_center = Pos2::new(rect.right() - pad_x - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, GLASS_MUTED);

    attach_tooltip(resp, true, tooltip)
}

pub fn dropdown_title_button(
    ui: &mut egui::Ui,
    text: &str,
    color: Color32,
    tooltip: &str,
) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font_id, color);
    let pad_x = 7.0;
    let chevron_side = (font_h * 0.72).clamp(9.0, 15.0);
    let gap = 5.0;
    let btn_h = (font_h + 8.0).round().max(22.0);
    let max_text_w = 210.0;
    let text_w = galley.size().x.min(max_text_w);
    let btn_w = (pad_x * 2.0 + text_w + gap + chevron_side).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());

    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(5),
            Color32::from_rgba_premultiplied(40, 48, 66, 215),
        );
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

    attach_tooltip(resp, true, tooltip)
}

pub fn dropdown_box_button(ui: &mut egui::Ui, text: &str, size: Vec2, tooltip: &str) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() {
        Color32::from_rgba_premultiplied(40, 48, 64, 230)
    } else {
        GLASS_CARD_BG
    };
    let border = if resp.hovered() {
        GLASS_ACCENT
    } else {
        GLASS_BORDER
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let pad_x = 7.0;
    let chevron_side = (font_h * 0.72).clamp(9.0, 15.0);
    let gap = 4.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(rect.left() + pad_x, rect.top() + 1.0),
        Pos2::new(
            (rect.right() - pad_x - chevron_side - gap).max(rect.left() + pad_x),
            rect.bottom() - 1.0,
        ),
    );
    let text_pos = Pos2::new(text_clip.left(), rect.center().y - galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(text_pos, galley, GLASS_TEXT);

    let chevron_center = Pos2::new(rect.right() - pad_x - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, GLASS_MUTED);

    attach_tooltip(resp, true, tooltip)
}

pub fn icon_text_button(
    ui: &mut egui::Ui,
    selected: bool,
    kind: IconKind,
    text: &str,
    icon_color: Color32,
    tooltip: &str,
) -> Response {
    draw_icon_text_button_impl(ui, selected, kind, text, icon_color, tooltip, false)
}

pub fn icon_text_full_width_button(
    ui: &mut egui::Ui,
    selected: bool,
    kind: IconKind,
    text: &str,
    icon_color: Color32,
    tooltip: &str,
) -> Response {
    draw_icon_text_button_impl(ui, selected, kind, text, icon_color, tooltip, true)
}

fn draw_icon_text_button_impl(
    ui: &mut egui::Ui,
    selected: bool,
    kind: IconKind,
    text: &str,
    icon_color: Color32,
    tooltip: &str,
    full_width: bool,
) -> Response {
    let font_id = button_font(ui);
    let font_h = font_id.size;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT);
    let pad_x = 7.0;
    let icon_side = (font_h * 0.92).clamp(11.0, 18.0);
    let gap = if full_width { 6.0 } else { 5.0 };
    let btn_h = (font_h + 8.0).round().max(22.0);
    let btn_w = if full_width {
        ui.available_width().max(80.0)
    } else {
        (pad_x * 2.0 + icon_side + gap + galley.size().x).ceil()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());

    let bg = if selected {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(40, 48, 66, 230)
    } else {
        GLASS_CARD_BG
    };
    let border = if selected || resp.hovered() {
        GLASS_ACCENT
    } else {
        GLASS_BORDER
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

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

    attach_tooltip(resp, true, tooltip)
}

pub fn paint_inline_icon_label(ui: &mut egui::Ui, kind: IconKind, text: &str, color: Color32) {
    let font_id = ui
        .style()
        .text_styles
        .get(&TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(DEFAULT_FONT_SIZE_PX));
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

fn button_font(ui: &egui::Ui) -> FontId {
    ui.style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(DEFAULT_FONT_SIZE_PX))
}

fn attach_tooltip(resp: Response, enabled: bool, tooltip: &str) -> Response {
    if tooltip.is_empty() {
        return resp;
    }
    if enabled {
        resp.on_hover_text(tooltip)
    } else {
        resp.on_disabled_hover_text(tooltip)
    }
}
