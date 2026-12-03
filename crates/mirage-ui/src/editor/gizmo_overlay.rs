use std::f32::consts::TAU;

use egui::{
    Align2, Color32, CornerRadius, FontId, LayerId, Painter, Pos2, Rect, Shape, Stroke, Vec2,
};
use glam::{Mat4, Vec3};

use mirage_housing::editor::gizmo::{
    GizmoBasis, ProjectedGizmo2D, ProjectedGizmoAxis2D, ProjectedGizmoPlane2D, ROTATE_RING_RADIUS,
    project_gizmo_2d, project_world_to_viewport,
};
use mirage_housing::editor::modes::{EditTool, GizmoHandle};

const AXIS_RGB: [[u8; 3]; 3] = [
    [0xF0, 0x52, 0x52], // X studio red
    [0x52, 0xD6, 0x6A], // Y studio green
    [0x4E, 0x96, 0xF8], // Z studio blue
];
const AXIS_LABELS: [&str; 3] = ["X", "Y", "Z"];
const RING_RGB: [u8; 3] = [0x48, 0xD6, 0x98];
const CENTER_RGB: [u8; 3] = [242, 246, 252];
const HOVER_RGB: [u8; 3] = [255, 244, 168];
const ACTIVE_RGB: [u8; 3] = [255, 218, 72];
const HALO_BASE_ALPHA: u8 = 165;

const ARROW_HEAD_LEN: f32 = 11.0;
const ARROW_HEAD_HALF_W: f32 = 4.5;
const LABEL_MIN_SCREEN_LEN: f32 = 18.0;
const PLANE_MIN_AREA: f32 = 24.0;
const CENTER_DOT_RADIUS: f32 = 5.5;
const HALO_EXTRA_WIDTH: f32 = 2.2;

/// Per-frame snapshot for rendering the Brio / ImGuizmo-style 2D vector transform gizmo.
#[derive(Clone, Copy, Debug)]
pub struct GizmoOverlayState {
    pub basis: GizmoBasis,
    pub vp: Mat4,
    pub camera_pos: Vec3,
    pub tool: EditTool,
    pub hovered: Option<GizmoHandle>,
    pub active: Option<GizmoHandle>,
    pub rotate_delta_rad: Option<f32>,
    pub pos_delta: Option<[f32; 3]>,
}

/// Renders the flat 2D screen-space vector gizmo on `LayerId::background()` (above 3D viewport,
/// behind all floating HUD cards).
pub(super) fn draw_gizmo_overlay(
    ctx: &egui::Context,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
) {
    if state.tool == EditTool::Select {
        return;
    }
    let size = [viewport_rect.width(), viewport_rect.height()];
    if size[0] <= 1.0 || size[1] <= 1.0 {
        return;
    }
    let Some(proj) = project_gizmo_2d(&state.basis, state.vp, size, state.camera_pos) else {
        return;
    };

    let painter = ctx
        .layer_painter(LayerId::background())
        .with_clip_rect(viewport_rect);

    match state.tool {
        EditTool::Select => {}
        EditTool::Move => draw_unified_gizmo(&painter, viewport_rect, state, &proj),
        EditTool::Rotate => draw_rotate_gizmo(&painter, viewport_rect, state, &proj),
    }

    if let Some(active) = state.active {
        draw_drag_readout_pill(
            &painter,
            viewport_rect,
            state,
            active,
            to_pos(viewport_rect, proj.origin_px),
        );
    }
}

fn to_pos(viewport_rect: Rect, p: [f32; 2]) -> Pos2 {
    Pos2::new(viewport_rect.min.x + p[0], viewport_rect.min.y + p[1])
}

fn is_dimmed(state: &GizmoOverlayState, handle: GizmoHandle) -> bool {
    state.active.is_some_and(|a| a != handle)
}

fn is_highlighted(state: &GizmoOverlayState, handle: GizmoHandle) -> bool {
    state.active == Some(handle) || (state.active.is_none() && state.hovered == Some(handle))
}

fn resolve_handle_color(
    base_rgb: [u8; 3],
    alpha: u8,
    handle: GizmoHandle,
    state: &GizmoOverlayState,
) -> Color32 {
    if state.active == Some(handle) {
        return Color32::from_rgba_unmultiplied(ACTIVE_RGB[0], ACTIVE_RGB[1], ACTIVE_RGB[2], alpha);
    }
    if state.active.is_some() {
        let dim_r = (u16::from(base_rgb[0]) * 55 / 100) as u8;
        let dim_g = (u16::from(base_rgb[1]) * 55 / 100) as u8;
        let dim_b = (u16::from(base_rgb[2]) * 55 / 100) as u8;
        let dim_a = (u16::from(alpha) * 35 / 100) as u8;
        return Color32::from_rgba_unmultiplied(dim_r, dim_g, dim_b, dim_a);
    }
    if state.hovered == Some(handle) {
        return Color32::from_rgba_unmultiplied(HOVER_RGB[0], HOVER_RGB[1], HOVER_RGB[2], alpha);
    }
    Color32::from_rgba_unmultiplied(base_rgb[0], base_rgb[1], base_rgb[2], alpha)
}

fn halo_color(dimmed: bool) -> Color32 {
    let alpha = if dimmed {
        (u16::from(HALO_BASE_ALPHA) * 35 / 100) as u8
    } else {
        HALO_BASE_ALPHA
    };
    Color32::from_rgba_unmultiplied(10, 14, 22, alpha)
}

fn draw_unified_gizmo(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    proj: &ProjectedGizmo2D,
) {
    draw_active_axis_guide(painter, viewport_rect, state, proj);
    let ring_focused = is_highlighted(state, GizmoHandle::RotateYaw);
    if ring_focused {
        draw_plane_quads(painter, viewport_rect, state, &proj.planes);
        draw_axes_and_center(painter, viewport_rect, state, proj);
        draw_yaw_ring(painter, viewport_rect, state, proj);
    } else {
        draw_yaw_ring(painter, viewport_rect, state, proj);
        draw_plane_quads(painter, viewport_rect, state, &proj.planes);
        draw_axes_and_center(painter, viewport_rect, state, proj);
    }
}

fn draw_rotate_gizmo(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    proj: &ProjectedGizmo2D,
) {
    draw_yaw_ring(painter, viewport_rect, state, proj);
    let origin = to_pos(viewport_rect, proj.origin_px);
    let dimmed = is_dimmed(state, GizmoHandle::RotateYaw);
    painter.circle_filled(
        origin,
        3.8,
        Color32::from_rgb(CENTER_RGB[0], CENTER_RGB[1], CENTER_RGB[2]),
    );
    painter.circle_stroke(origin, 3.8, Stroke::new(1.4, halo_color(dimmed)));
}

fn draw_active_axis_guide(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    proj: &ProjectedGizmo2D,
) {
    let Some(active_handle) = state.active else {
        return;
    };
    let Some(axis) = proj.axes.iter().find(|a| a.handle == active_handle) else {
        return;
    };
    let origin = to_pos(viewport_rect, axis.origin_px);
    let tip = to_pos(viewport_rect, axis.tip_px);
    let delta = tip - origin;
    let len = delta.length();
    if len <= 1.0 {
        return;
    }
    let dir = delta / len;
    let diag = viewport_rect.width().hypot(viewport_rect.height());
    let rgb = AXIS_RGB[axis.axis_idx];
    let color = Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 110);
    painter.line_segment(
        [origin - dir * diag, origin + dir * diag],
        Stroke::new(1.2, color),
    );
}

fn draw_plane_quads(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    planes: &[ProjectedGizmoPlane2D],
) {
    for plane in planes {
        if plane.signed_area.abs() < PLANE_MIN_AREA {
            continue;
        }
        let rgb = AXIS_RGB[plane.axis_idx];
        let highlighted = is_highlighted(state, plane.handle);
        let fill_alpha = if highlighted { 118 } else { 42 };
        let fill = resolve_handle_color(rgb, fill_alpha, plane.handle, state);
        let border = resolve_handle_color(
            rgb,
            if highlighted { 255 } else { 220 },
            plane.handle,
            state,
        );
        let pts: Vec<Pos2> = plane
            .corners_px
            .iter()
            .map(|&c| to_pos(viewport_rect, c))
            .collect();
        painter.add(Shape::convex_polygon(pts, fill, Stroke::new(1.2, border)));
    }
}

fn draw_axes_and_center(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    proj: &ProjectedGizmo2D,
) {
    let mut sorted: Vec<ProjectedGizmoAxis2D> = proj.axes.clone();
    sorted.sort_by(|a, b| b.dist_sq_to_cam.total_cmp(&a.dist_sq_to_cam));

    for axis in &sorted {
        draw_axis_arrow(painter, viewport_rect, state, axis);
    }

    // Center pivot dot (PlaneXZ free horizontal drag).
    let origin = to_pos(viewport_rect, proj.origin_px);
    let center_fill = resolve_handle_color(CENTER_RGB, 255, GizmoHandle::PlaneXZ, state);
    let dimmed = is_dimmed(state, GizmoHandle::PlaneXZ);
    let halo = halo_color(dimmed);
    painter.circle_filled(origin, CENTER_DOT_RADIUS + 1.1, halo);
    painter.circle_filled(origin, CENTER_DOT_RADIUS, center_fill);
    painter.circle_stroke(origin, CENTER_DOT_RADIUS, Stroke::new(1.2, halo));
}

fn draw_axis_arrow(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    axis: &ProjectedGizmoAxis2D,
) {
    let start = to_pos(viewport_rect, axis.shaft_start_px);
    let tip = to_pos(viewport_rect, axis.tip_px);
    let delta = tip - start;
    let screen_len = delta.length();
    if screen_len <= 1.0 {
        return;
    }
    let dir = delta / screen_len;
    let perp = Vec2::new(-dir.y, dir.x);
    let highlighted = is_highlighted(state, axis.handle);
    let dimmed = is_dimmed(state, axis.handle);
    let width = if highlighted { 3.0 } else { 2.2 };
    let color = resolve_handle_color(AXIS_RGB[axis.axis_idx], 255, axis.handle, state);
    let halo = halo_color(dimmed);

    let head_len = ARROW_HEAD_LEN.min(screen_len * 0.55);
    let half_w = ARROW_HEAD_HALF_W * (head_len / ARROW_HEAD_LEN);
    let base_center = tip - dir * head_len;

    // Shaft with dark halo beneath.
    painter.line_segment(
        [start, base_center],
        Stroke::new(width + HALO_EXTRA_WIDTH, halo),
    );
    painter.line_segment([start, base_center], Stroke::new(width, color));

    // Flat filled 2D triangle arrowhead.
    let left = base_center + perp * half_w;
    let right = base_center - perp * half_w;
    painter.add(Shape::convex_polygon(
        vec![tip, left, right],
        color,
        Stroke::new(1.1, halo),
    ));

    // Axis letter near tip (hidden when heavily foreshortened).
    if screen_len >= LABEL_MIN_SCREEN_LEN {
        let label_pos = tip + dir * 10.0;
        let font = FontId::proportional(11.5);
        let label = AXIS_LABELS[axis.axis_idx];
        painter.text(
            label_pos + Vec2::new(1.0, 1.0),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            halo,
        );
        painter.text(label_pos, Align2::CENTER_CENTER, label, font, color);
    }
}

fn draw_yaw_ring(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    proj: &ProjectedGizmo2D,
) {
    if let Some(delta) = state.rotate_delta_rad
        && delta.is_finite()
        && delta.abs() > 1e-4
    {
        draw_rotate_angle_wedge(painter, viewport_rect, state, delta);
    }

    let highlighted = is_highlighted(state, GizmoHandle::RotateYaw);
    let dimmed = is_dimmed(state, GizmoHandle::RotateYaw);
    let width = if highlighted { 2.6 } else { 1.8 };
    let ring_color = resolve_handle_color(RING_RGB, 255, GizmoHandle::RotateYaw, state);
    let halo = halo_color(dimmed);

    // Draw dark halo pass first so segment joins never cover the foreground stroke.
    let halo_stroke = Stroke::new(width + HALO_EXTRA_WIDTH, halo);
    for pair in proj.yaw_ring.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1]) {
            painter.line_segment(
                [to_pos(viewport_rect, a), to_pos(viewport_rect, b)],
                halo_stroke,
            );
        }
    }
    let fg_stroke = Stroke::new(width, ring_color);
    for pair in proj.yaw_ring.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1]) {
            painter.line_segment(
                [to_pos(viewport_rect, a), to_pos(viewport_rect, b)],
                fg_stroke,
            );
        }
    }

    // 45-degree compass tick notches.
    let tick_alpha = if highlighted { 235 } else { 165 };
    let tick_color =
        resolve_handle_color([228, 244, 248], tick_alpha, GizmoHandle::RotateYaw, state);
    let tick_stroke = Stroke::new(1.3, tick_color);
    for &(a, b) in &proj.yaw_ticks {
        painter.line_segment(
            [to_pos(viewport_rect, a), to_pos(viewport_rect, b)],
            tick_stroke,
        );
    }
}

fn draw_rotate_angle_wedge(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    delta_rad: f32,
) {
    let size = [viewport_rect.width(), viewport_rect.height()];
    let Some(origin_px) = project_world_to_viewport(state.vp, size, state.basis.origin) else {
        return;
    };
    let origin = to_pos(viewport_rect, origin_px);
    let ax = state.basis.axes[0].normalize_or(Vec3::X);
    let az = state.basis.axes[2].normalize_or(Vec3::Z);
    let radius = ROTATE_RING_RADIUS * state.basis.scale * 0.96;
    let clamped = delta_rad.clamp(-TAU, TAU);
    let steps = ((clamped.abs() / 0.08).ceil() as usize).clamp(4, 64);

    let dir_at = |ang: f32| -> Vec3 {
        let (s, c) = ang.sin_cos();
        ax * c - az * s
    };

    let mut arc_pts: Vec<Option<Pos2>> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let ang = clamped * (i as f32) / (steps as f32);
        let world_pt = state.basis.origin + dir_at(ang) * radius;
        arc_pts.push(
            project_world_to_viewport(state.vp, size, world_pt).map(|p| to_pos(viewport_rect, p)),
        );
    }

    let wedge_fill = Color32::from_rgba_unmultiplied(255, 214, 72, 72);
    let ray_stroke = Stroke::new(1.6, Color32::from_rgba_unmultiplied(255, 240, 152, 235));
    for pair in arc_pts.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1]) {
            painter.add(Shape::convex_polygon(
                vec![origin, a, b],
                wedge_fill,
                Stroke::NONE,
            ));
            painter.line_segment([a, b], ray_stroke);
        }
    }
    if let Some(first) = arc_pts.first().copied().flatten() {
        painter.line_segment([origin, first], ray_stroke);
    }
    if let Some(last) = arc_pts.last().copied().flatten() {
        painter.line_segment([origin, last], ray_stroke);
    }
}

fn draw_drag_readout_pill(
    painter: &Painter,
    viewport_rect: Rect,
    state: &GizmoOverlayState,
    active: GizmoHandle,
    origin: Pos2,
) {
    let delta = state.pos_delta.unwrap_or([0.0, 0.0, 0.0]);
    let (label, accent_rgb) = match active {
        GizmoHandle::AxisX => (format!("X {:+.2}", delta[0]), AXIS_RGB[0]),
        GizmoHandle::AxisY => (format!("Y {:+.2}", delta[1]), AXIS_RGB[1]),
        GizmoHandle::AxisZ => (format!("Z {:+.2}", delta[2]), AXIS_RGB[2]),
        GizmoHandle::PlaneXY => (
            format!("XY {:+.2}, {:+.2}", delta[0], delta[1]),
            AXIS_RGB[2],
        ),
        GizmoHandle::PlaneXZ => (
            format!("XZ {:+.2}, {:+.2}", delta[0], delta[2]),
            AXIS_RGB[1],
        ),
        GizmoHandle::PlaneYZ => (
            format!("YZ {:+.2}, {:+.2}", delta[1], delta[2]),
            AXIS_RGB[0],
        ),
        GizmoHandle::RotateYaw => {
            let deg = state.rotate_delta_rad.unwrap_or(0.0).to_degrees();
            (format!("{deg:+.1}°"), RING_RGB)
        }
    };

    let text_color = Color32::from_rgb(240, 244, 250);
    let accent = Color32::from_rgb(accent_rgb[0], accent_rgb[1], accent_rgb[2]);
    let galley = painter.layout_no_wrap(label, FontId::monospace(12.0), text_color);
    let pad = Vec2::new(7.0, 4.0);
    let pill_size = galley.size() + pad * 2.0;

    let safe = viewport_rect.shrink(8.0);
    let max_x = (safe.right() - pill_size.x).max(safe.left());
    let max_y = (safe.bottom() - pill_size.y).max(safe.top());
    let raw_x = origin.x + 18.0;
    let raw_y = origin.y - pill_size.y - 16.0;
    let pos = Pos2::new(
        raw_x.clamp(safe.left(), max_x),
        raw_y.clamp(safe.top(), max_y),
    );
    let pill_rect = Rect::from_min_size(pos, pill_size);

    painter.rect(
        pill_rect,
        CornerRadius::same(super::theme::radius::CARD),
        Color32::from_rgba_unmultiplied(12, 15, 22, 224),
        Stroke::new(1.1, accent),
        egui::StrokeKind::Inside,
    );
    painter.galley(pill_rect.min + pad, galley, text_color);
}
