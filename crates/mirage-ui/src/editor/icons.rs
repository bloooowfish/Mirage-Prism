use std::f32::consts::{FRAC_PI_2, TAU};

use egui::epaint::{Mesh, PathShape};
use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, TextStyle, Vec2,
};

use crate::catalog::types::CatalogRole;

use super::theme;
use super::{
    DEFAULT_FONT_SIZE_PX, GLASS_ACCENT, GLASS_BTN_BG, GLASS_BTN_HOVER, GLASS_BTN_STROKE,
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
    Close,
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Pin,
    PinActive,
    Sun,
    Ungroup,
    Check,
    NoDye,
    HudHide,
    Star,
    StarOutline,
    Gear,
    Search,
    Outliner,
    Fixtures,
    Presets,
    Designs,
    WallSnap,
    RoleStructure,
    RoleWindowsDrapes,
    RoleLighting,
    RoleSeatingBeds,
    RoleTablesStorage,
    RoleNatureGreenery,
    RoleWallFabric,
    RoleFoodProps,
    RoleFunctionalNpc,
    RoleYardStructure,
    RoleYardWaterStone,
    RoleYardDecor,
    RoleYardUtility,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Trash,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Focus,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Duplicate,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    DropToFloor,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    RotateLeft,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    RotateRight,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    MoreHoriz,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Sort,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Export,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Import,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Reset,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Palette,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Sparkle,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Info,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Group,
    // Used in P2-P4 UI polish phases.
    #[allow(dead_code)]
    Warning,
}

pub const fn role_icon_kind(role: CatalogRole) -> IconKind {
    match role {
        CatalogRole::Structure => IconKind::RoleStructure,
        CatalogRole::WindowsDrapes => IconKind::RoleWindowsDrapes,
        CatalogRole::Lighting => IconKind::RoleLighting,
        CatalogRole::SeatingBeds => IconKind::RoleSeatingBeds,
        CatalogRole::TablesStorage => IconKind::RoleTablesStorage,
        CatalogRole::NatureGreenery => IconKind::RoleNatureGreenery,
        CatalogRole::WallFabric => IconKind::RoleWallFabric,
        CatalogRole::FoodProps => IconKind::RoleFoodProps,
        CatalogRole::FunctionalNpc => IconKind::RoleFunctionalNpc,
        CatalogRole::YardStructure => IconKind::RoleYardStructure,
        CatalogRole::YardFlora => IconKind::RoleNatureGreenery,
        CatalogRole::YardWaterStone => IconKind::RoleYardWaterStone,
        CatalogRole::YardLighting => IconKind::RoleLighting,
        CatalogRole::YardSeatingDining => IconKind::RoleSeatingBeds,
        CatalogRole::YardDecor => IconKind::RoleYardDecor,
        CatalogRole::YardUtility => IconKind::RoleYardUtility,
    }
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
        IconKind::Ungroup => paint_ungroup(painter, &c),
        IconKind::NoDye => paint_no_dye(painter, &c),
        IconKind::HudHide => paint_hud_hide(painter, &c, color),
        IconKind::Star => paint_star(painter, &c, color, true),
        IconKind::StarOutline => paint_star(painter, &c, color, false),
        IconKind::Gear => paint_gear(painter, &c, color),
        IconKind::Search => paint_search(painter, &c),
        IconKind::Outliner => paint_outliner(painter, &c, color),
        IconKind::Fixtures => paint_fixtures(painter, &c),
        IconKind::Presets => paint_presets(painter, &c, color),
        IconKind::Designs => paint_designs(painter, &c, color),
        IconKind::WallSnap => paint_wall_snap(painter, &c),
        IconKind::RoleStructure => paint_role_structure(painter, &c),
        IconKind::RoleWindowsDrapes => paint_role_windows(painter, &c),
        IconKind::RoleLighting => paint_role_lighting(painter, &c, color),
        IconKind::RoleSeatingBeds => paint_role_seating(painter, &c, color),
        IconKind::RoleTablesStorage => paint_role_tables(painter, &c, color),
        IconKind::RoleNatureGreenery => paint_role_nature(painter, &c, color),
        IconKind::RoleWallFabric => paint_role_wall_fabric(painter, &c),
        IconKind::RoleFoodProps => paint_role_food_props(painter, &c, color),
        IconKind::RoleFunctionalNpc => paint_role_functional_npc(painter, &c, color),
        IconKind::RoleYardStructure => paint_role_yard_structure(painter, &c, color),
        IconKind::RoleYardWaterStone => paint_role_yard_water_stone(painter, &c, color),
        IconKind::RoleYardDecor => paint_role_yard_decor(painter, &c, color),
        IconKind::RoleYardUtility => paint_role_yard_utility(painter, &c, color),
        IconKind::Trash => paint_trash(painter, &c),
        IconKind::Focus => paint_focus(painter, &c, color),
        IconKind::Duplicate => paint_duplicate(painter, &c, color),
        IconKind::DropToFloor => paint_drop_to_floor(painter, &c),
        IconKind::RotateLeft => paint_rotate(painter, &c, false),
        IconKind::RotateRight => paint_rotate(painter, &c, true),
        IconKind::MoreHoriz => paint_more_horiz(painter, &c, color),
        IconKind::Sort => paint_sort(painter, &c),
        IconKind::Export => paint_transfer_tray(painter, &c, true),
        IconKind::Import => paint_transfer_tray(painter, &c, false),
        IconKind::Reset => paint_reset(painter, &c),
        IconKind::Palette => paint_palette(painter, &c, color),
        IconKind::Sparkle => paint_sparkle(painter, &c, color),
        IconKind::Info => paint_info(painter, &c, color),
        IconKind::Group => paint_group(painter, &c, color),
        IconKind::Warning => paint_warning(painter, &c, color),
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

fn paint_search(painter: &egui::Painter, c: &IconCanvas) {
    painter.circle_stroke(c.pt(0.42, 0.42), c.side * 0.26, c.stroke);
    painter.line_segment([c.pt(0.61, 0.61), c.pt(0.85, 0.85)], c.stroke);
}

fn paint_outliner(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let r = (c.side * 0.065).max(1.2);
    painter.circle_filled(c.pt(0.18, 0.25), r, color);
    painter.line_segment([c.pt(0.34, 0.25), c.pt(0.84, 0.25)], c.stroke);
    painter.circle_filled(c.pt(0.26, 0.50), r, color);
    painter.line_segment([c.pt(0.42, 0.50), c.pt(0.84, 0.50)], c.stroke);
    painter.circle_filled(c.pt(0.18, 0.75), r, color);
    painter.line_segment([c.pt(0.34, 0.75), c.pt(0.84, 0.75)], c.stroke);
}

fn paint_fixtures(painter: &egui::Painter, c: &IconCanvas) {
    c.path(painter, &[(0.12, 0.46), (0.50, 0.16), (0.88, 0.46)], false);
    c.path(
        painter,
        &[(0.24, 0.46), (0.24, 0.84), (0.76, 0.84), (0.76, 0.46)],
        false,
    );
    c.path(
        painter,
        &[(0.42, 0.84), (0.42, 0.58), (0.58, 0.58), (0.58, 0.84)],
        false,
    );
}

fn paint_presets(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let poly = vec![
        c.pt(0.14, 0.24),
        c.pt(0.42, 0.24),
        c.pt(0.50, 0.34),
        c.pt(0.86, 0.34),
        c.pt(0.86, 0.80),
        c.pt(0.14, 0.80),
    ];
    painter.add(Shape::Path(PathShape {
        points: poly,
        closed: true,
        fill: color.gamma_multiply(0.14),
        stroke: c.stroke.into(),
    }));
}

fn paint_designs(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    // Layered overlapping blocks representing a reusable composite furniture design
    let back = c.rect(0.16, 0.16, 0.62, 0.62);
    painter.rect_filled(back, CornerRadius::same(2), color.gamma_multiply(0.14));
    painter.rect_stroke(
        back,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    let front = c.rect(0.38, 0.38, 0.84, 0.84);
    painter.rect_filled(front, CornerRadius::same(2), color.gamma_multiply(0.24));
    painter.rect_stroke(
        front,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    painter.circle_filled(c.pt(0.61, 0.61), (c.side * 0.06).max(1.1), color);
}

fn paint_role_structure(painter: &egui::Painter, c: &IconCanvas) {
    painter.line_segment([c.pt(0.14, 0.22), c.pt(0.86, 0.22)], c.stroke);
    painter.line_segment([c.pt(0.14, 0.82), c.pt(0.86, 0.82)], c.stroke);
    painter.line_segment([c.pt(0.26, 0.22), c.pt(0.26, 0.82)], c.stroke);
    painter.line_segment([c.pt(0.50, 0.22), c.pt(0.50, 0.82)], c.stroke);
    painter.line_segment([c.pt(0.74, 0.22), c.pt(0.74, 0.82)], c.stroke);
}

fn paint_role_windows(painter: &egui::Painter, c: &IconCanvas) {
    let frame = c.rect(0.18, 0.16, 0.82, 0.84);
    painter.rect_stroke(
        frame,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    painter.line_segment([c.pt(0.50, 0.16), c.pt(0.50, 0.84)], c.stroke);
    painter.line_segment([c.pt(0.18, 0.50), c.pt(0.82, 0.50)], c.stroke);
}

fn paint_role_lighting(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let shade = vec![
        c.pt(0.24, 0.52),
        c.pt(0.34, 0.24),
        c.pt(0.66, 0.24),
        c.pt(0.76, 0.52),
    ];
    painter.add(Shape::Path(PathShape {
        points: shade,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.50, 0.14), c.pt(0.50, 0.24)], c.stroke);
    painter.line_segment([c.pt(0.50, 0.52), c.pt(0.50, 0.82)], c.stroke);
    painter.line_segment([c.pt(0.32, 0.82), c.pt(0.68, 0.82)], c.stroke);
}

fn paint_role_seating(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let seat = c.rect(0.22, 0.52, 0.78, 0.72);
    painter.rect_filled(seat, CornerRadius::same(1), color.gamma_multiply(0.18));
    c.path(
        painter,
        &[(0.24, 0.52), (0.24, 0.24), (0.76, 0.24), (0.76, 0.52)],
        false,
    );
    c.path(
        painter,
        &[
            (0.14, 0.44),
            (0.22, 0.44),
            (0.22, 0.72),
            (0.78, 0.72),
            (0.78, 0.44),
            (0.86, 0.44),
        ],
        false,
    );
    painter.line_segment([c.pt(0.22, 0.52), c.pt(0.78, 0.52)], c.stroke);
    painter.line_segment([c.pt(0.24, 0.72), c.pt(0.24, 0.84)], c.stroke);
    painter.line_segment([c.pt(0.76, 0.72), c.pt(0.76, 0.84)], c.stroke);
}

fn paint_role_tables(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    painter.line_segment([c.pt(0.12, 0.30), c.pt(0.88, 0.30)], c.stroke);
    let apron = c.rect(0.18, 0.30, 0.82, 0.50);
    painter.rect_filled(apron, CornerRadius::same(1), color.gamma_multiply(0.16));
    painter.rect_stroke(
        apron,
        CornerRadius::same(1),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    painter.circle_filled(c.pt(0.50, 0.40), (c.side * 0.05).max(1.0), color);
    painter.line_segment([c.pt(0.22, 0.50), c.pt(0.22, 0.82)], c.stroke);
    painter.line_segment([c.pt(0.78, 0.50), c.pt(0.78, 0.82)], c.stroke);
}

fn paint_role_nature(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let leaf = vec![
        c.pt(0.22, 0.78),
        c.pt(0.22, 0.44),
        c.pt(0.44, 0.22),
        c.pt(0.80, 0.18),
        c.pt(0.78, 0.54),
        c.pt(0.56, 0.76),
    ];
    painter.add(Shape::Path(PathShape {
        points: leaf,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.16, 0.84), c.pt(0.64, 0.36)], c.stroke);
}

fn paint_role_wall_fabric(painter: &egui::Painter, c: &IconCanvas) {
    c.path(painter, &[(0.34, 0.28), (0.50, 0.14), (0.66, 0.28)], false);
    let frame = c.rect(0.18, 0.28, 0.82, 0.82);
    painter.rect_stroke(
        frame,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    c.path(
        painter,
        &[
            (0.26, 0.72),
            (0.43, 0.48),
            (0.57, 0.64),
            (0.68, 0.53),
            (0.76, 0.72),
        ],
        false,
    );
}

fn paint_role_food_props(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    painter.line_segment([c.pt(0.12, 0.76), c.pt(0.88, 0.76)], c.stroke);
    let dome = vec![
        c.pt(0.20, 0.76),
        c.pt(0.24, 0.50),
        c.pt(0.36, 0.36),
        c.pt(0.50, 0.32),
        c.pt(0.64, 0.36),
        c.pt(0.76, 0.50),
        c.pt(0.80, 0.76),
    ];
    painter.add(Shape::Path(PathShape {
        points: dome,
        closed: true,
        fill: color.gamma_multiply(0.16),
        stroke: c.stroke.into(),
    }));
    painter.circle_filled(c.pt(0.50, 0.24), (c.side * 0.065).max(1.2), color);
}

fn paint_role_functional_npc(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    painter.circle_stroke(c.pt(0.50, 0.30), c.side * 0.15, c.stroke);
    let body = vec![
        c.pt(0.20, 0.82),
        c.pt(0.24, 0.62),
        c.pt(0.38, 0.54),
        c.pt(0.62, 0.54),
        c.pt(0.76, 0.62),
        c.pt(0.80, 0.82),
    ];
    painter.add(Shape::Path(PathShape {
        points: body,
        closed: true,
        fill: color.gamma_multiply(0.16),
        stroke: c.stroke.into(),
    }));
}

fn paint_role_yard_structure(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let roof = vec![c.pt(0.14, 0.40), c.pt(0.50, 0.16), c.pt(0.86, 0.40)];
    painter.add(Shape::Path(PathShape {
        points: roof,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.28, 0.40), c.pt(0.28, 0.80)], c.stroke);
    painter.line_segment([c.pt(0.72, 0.40), c.pt(0.72, 0.80)], c.stroke);
    painter.line_segment([c.pt(0.16, 0.82), c.pt(0.84, 0.82)], c.stroke);
}

fn paint_role_yard_water_stone(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let drop = vec![
        c.pt(0.50, 0.14),
        c.pt(0.70, 0.46),
        c.pt(0.64, 0.62),
        c.pt(0.50, 0.68),
        c.pt(0.36, 0.62),
        c.pt(0.30, 0.46),
    ];
    painter.add(Shape::Path(PathShape {
        points: drop,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.16, 0.80), c.pt(0.84, 0.80)], c.stroke);
    painter.line_segment([c.pt(0.26, 0.88), c.pt(0.74, 0.88)], c.stroke);
}

fn paint_role_yard_decor(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let monument = vec![
        c.pt(0.50, 0.14),
        c.pt(0.68, 0.40),
        c.pt(0.50, 0.66),
        c.pt(0.32, 0.40),
    ];
    painter.add(Shape::Path(PathShape {
        points: monument,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
    let base = c.rect(0.22, 0.72, 0.78, 0.86);
    painter.rect_stroke(
        base,
        CornerRadius::same(1),
        c.stroke,
        egui::StrokeKind::Middle,
    );
}

fn paint_role_yard_utility(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let shard = vec![
        c.pt(0.50, 0.14),
        c.pt(0.66, 0.44),
        c.pt(0.50, 0.74),
        c.pt(0.34, 0.44),
    ];
    painter.add(Shape::Path(PathShape {
        points: shard,
        closed: true,
        fill: color.gamma_multiply(0.20),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.22, 0.84), c.pt(0.78, 0.84)], c.stroke);
    painter.circle_filled(c.pt(0.50, 0.44), (c.side * 0.06).max(1.1), color);
}

fn paint_trash(painter: &egui::Painter, c: &IconCanvas) {
    c.path(
        painter,
        &[(0.37, 0.23), (0.39, 0.14), (0.61, 0.14), (0.63, 0.23)],
        false,
    );
    painter.line_segment([c.pt(0.16, 0.23), c.pt(0.84, 0.23)], c.stroke);
    c.path(
        painter,
        &[(0.24, 0.23), (0.29, 0.85), (0.71, 0.85), (0.76, 0.23)],
        false,
    );
    painter.line_segment([c.pt(0.41, 0.36), c.pt(0.43, 0.72)], c.stroke);
    painter.line_segment([c.pt(0.59, 0.36), c.pt(0.57, 0.72)], c.stroke);
}

fn paint_focus(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    painter.circle_stroke(c.pt(0.50, 0.50), c.side * 0.26, c.stroke);
    painter.circle_filled(c.pt(0.50, 0.50), (c.side * 0.08).max(1.2), color);
    painter.line_segment([c.pt(0.50, 0.10), c.pt(0.50, 0.24)], c.stroke);
    painter.line_segment([c.pt(0.50, 0.76), c.pt(0.50, 0.90)], c.stroke);
    painter.line_segment([c.pt(0.10, 0.50), c.pt(0.24, 0.50)], c.stroke);
    painter.line_segment([c.pt(0.76, 0.50), c.pt(0.90, 0.50)], c.stroke);
}

fn paint_duplicate(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    c.path(
        painter,
        &[
            (0.32, 0.64),
            (0.16, 0.64),
            (0.16, 0.16),
            (0.64, 0.16),
            (0.64, 0.32),
        ],
        false,
    );
    let front = c.rect(0.36, 0.36, 0.84, 0.84);
    painter.rect_filled(front, CornerRadius::same(2), color.gamma_multiply(0.16));
    painter.rect_stroke(
        front,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
}

fn paint_drop_to_floor(painter: &egui::Painter, c: &IconCanvas) {
    painter.line_segment([c.pt(0.50, 0.14), c.pt(0.50, 0.64)], c.stroke);
    c.path(painter, &[(0.28, 0.44), (0.50, 0.66), (0.72, 0.44)], false);
    painter.line_segment([c.pt(0.16, 0.84), c.pt(0.84, 0.84)], c.stroke);
}

fn paint_wall_snap(painter: &egui::Painter, c: &IconCanvas) {
    painter.line_segment([c.pt(0.16, 0.50), c.pt(0.64, 0.50)], c.stroke);
    c.path(painter, &[(0.48, 0.34), (0.64, 0.50), (0.48, 0.66)], false);
    painter.line_segment([c.pt(0.78, 0.16), c.pt(0.78, 0.84)], c.stroke);
    for y in [0.24, 0.46, 0.68] {
        painter.line_segment([c.pt(0.78, y), c.pt(0.88, y + 0.08)], c.stroke);
    }
}

fn paint_rotate(painter: &egui::Painter, c: &IconCanvas, cw: bool) {
    let fx = |x: f32| if cw { 1.0 - x } else { x };
    let center = c.pt(0.50, 0.54);
    let r = c.side * 0.30;
    let mut pts = Vec::with_capacity(13);
    for i in 0..=12 {
        let t = i as f32 / 12.0;
        let ang = -FRAC_PI_2 - t * (TAU * 0.68);
        let (sin_a, cos_a) = ang.sin_cos();
        let x = 0.50 + (cos_a * r) / c.side;
        let y = 0.54 + (sin_a * r) / c.side;
        pts.push((fx(x), y));
    }
    c.path(painter, &pts, false);
    let tip_x = fx(0.50);
    let tip_y = center.y - r;
    let tip = Pos2::new(c.origin.x + tip_x * c.side, tip_y);
    let dir = if cw { -1.0 } else { 1.0 };
    painter.line_segment(
        [
            tip,
            Pos2::new(tip.x + dir * c.side * 0.16, tip.y - c.side * 0.12),
        ],
        c.stroke,
    );
    painter.line_segment(
        [
            tip,
            Pos2::new(tip.x + dir * c.side * 0.15, tip.y + c.side * 0.14),
        ],
        c.stroke,
    );
}

fn paint_more_horiz(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let r = (c.side * 0.085).max(1.3);
    for x in [0.22, 0.50, 0.78] {
        painter.circle_filled(c.pt(x, 0.50), r, color);
    }
}

fn paint_sort(painter: &egui::Painter, c: &IconCanvas) {
    painter.line_segment([c.pt(0.32, 0.78), c.pt(0.32, 0.22)], c.stroke);
    c.path(painter, &[(0.18, 0.36), (0.32, 0.22), (0.46, 0.36)], false);
    painter.line_segment([c.pt(0.68, 0.22), c.pt(0.68, 0.78)], c.stroke);
    c.path(painter, &[(0.54, 0.64), (0.68, 0.78), (0.82, 0.64)], false);
}

fn paint_transfer_tray(painter: &egui::Painter, c: &IconCanvas, upward: bool) {
    c.path(
        painter,
        &[(0.16, 0.60), (0.16, 0.84), (0.84, 0.84), (0.84, 0.60)],
        false,
    );
    painter.line_segment([c.pt(0.50, 0.16), c.pt(0.50, 0.64)], c.stroke);
    if upward {
        c.path(painter, &[(0.32, 0.34), (0.50, 0.16), (0.68, 0.34)], false);
    } else {
        c.path(painter, &[(0.32, 0.46), (0.50, 0.64), (0.68, 0.46)], false);
    }
}

fn paint_reset(painter: &egui::Painter, c: &IconCanvas) {
    let mut pts = Vec::with_capacity(14);
    for i in 0..=13 {
        let t = i as f32 / 13.0;
        let ang = -0.35 + t * (TAU * 0.78);
        let (sin_a, cos_a) = ang.sin_cos();
        pts.push((0.50 + cos_a * 0.32, 0.50 + sin_a * 0.32));
    }
    c.path(painter, &pts, false);
    c.path(painter, &[(0.64, 0.18), (0.80, 0.32), (0.62, 0.38)], false);
}

fn paint_palette(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let outline = vec![
        c.pt(0.50, 0.14),
        c.pt(0.78, 0.24),
        c.pt(0.88, 0.50),
        c.pt(0.76, 0.68),
        c.pt(0.60, 0.64),
        c.pt(0.56, 0.82),
        c.pt(0.32, 0.84),
        c.pt(0.14, 0.62),
        c.pt(0.18, 0.32),
    ];
    painter.add(Shape::Path(PathShape {
        points: outline,
        closed: true,
        fill: color.gamma_multiply(0.14),
        stroke: c.stroke.into(),
    }));
    let dot_r = (c.side * 0.065).max(1.1);
    for (x, y) in [(0.36, 0.38), (0.56, 0.32), (0.68, 0.48)] {
        painter.circle_filled(c.pt(x, y), dot_r, color);
    }
}

fn paint_sparkle(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let star = vec![
        c.pt(0.50, 0.12),
        c.pt(0.58, 0.42),
        c.pt(0.88, 0.50),
        c.pt(0.58, 0.58),
        c.pt(0.50, 0.88),
        c.pt(0.42, 0.58),
        c.pt(0.12, 0.50),
        c.pt(0.42, 0.42),
    ];
    painter.add(Shape::Path(PathShape {
        points: star,
        closed: true,
        fill: color.gamma_multiply(0.18),
        stroke: c.stroke.into(),
    }));
}

fn paint_info(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    painter.circle_stroke(c.pt(0.50, 0.50), c.side * 0.36, c.stroke);
    painter.circle_filled(c.pt(0.50, 0.32), (c.side * 0.065).max(1.2), color);
    painter.line_segment([c.pt(0.50, 0.47), c.pt(0.50, 0.72)], c.stroke);
}

fn paint_group(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let outer = c.rect(0.14, 0.14, 0.86, 0.86);
    painter.rect_stroke(
        outer,
        CornerRadius::same(2),
        c.stroke,
        egui::StrokeKind::Middle,
    );
    let a = c.rect(0.26, 0.26, 0.48, 0.48);
    let b = c.rect(0.52, 0.52, 0.74, 0.74);
    painter.rect_filled(a, CornerRadius::same(1), color.gamma_multiply(0.32));
    painter.rect_filled(b, CornerRadius::same(1), color.gamma_multiply(0.32));
    painter.rect_stroke(a, CornerRadius::same(1), c.stroke, egui::StrokeKind::Middle);
    painter.rect_stroke(b, CornerRadius::same(1), c.stroke, egui::StrokeKind::Middle);
}

fn paint_warning(painter: &egui::Painter, c: &IconCanvas, color: Color32) {
    let tri = vec![c.pt(0.50, 0.16), c.pt(0.86, 0.82), c.pt(0.14, 0.82)];
    painter.add(Shape::Path(PathShape {
        points: tri,
        closed: true,
        fill: color.gamma_multiply(0.16),
        stroke: c.stroke.into(),
    }));
    painter.line_segment([c.pt(0.50, 0.38), c.pt(0.50, 0.58)], c.stroke);
    painter.circle_filled(c.pt(0.50, 0.70), (c.side * 0.06).max(1.1), color);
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
        theme::GLASS_FILL_SUBTLE.gamma_multiply(0.6)
    } else if resp.is_pointer_button_down_on() {
        theme::GLASS_FILL_PRESSED
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        theme::GLASS_FILL_SUBTLE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);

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
            super::rgba_glass(255, 255, 255, 22),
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
    let bg = if selected && resp.hovered() {
        theme::GLASS_ACCENT_TINT_HOVER
    } else if selected {
        theme::GLASS_ACCENT_TINT
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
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

    let (bg, fg) = match (selected, resp.hovered()) {
        (true, true) => (theme::GLASS_ACCENT_TINT_HOVER, theme::GLASS_ACCENT_TEXT),
        (true, false) => (theme::GLASS_ACCENT_TINT, theme::GLASS_ACCENT_TEXT),
        (false, true) => (theme::GLASS_FILL_HOVER, GLASS_TEXT),
        (false, false) => (Color32::TRANSPARENT, GLASS_TEXT),
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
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
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::CTRL),
            theme::GLASS_FILL_HOVER,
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

    (attach_tooltip(resp, true, tooltip), lead_rect)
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
        if resp.hovered() {
            theme::GLASS_ACCENT_TINT_HOVER
        } else {
            theme::GLASS_ACCENT_TINT
        }
    } else if resp.is_pointer_button_down_on() {
        theme::GLASS_FILL_PRESSED
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        theme::GLASS_FILL_SUBTLE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);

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
