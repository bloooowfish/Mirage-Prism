use std::f32::consts::TAU;

use glam::Vec3;

use crate::editor::gizmo::{
    AXIS_CONE_RADIUS, AXIS_SHAFT_END, AXIS_SHAFT_RADIUS, AXIS_SHAFT_START, AXIS_TIP,
    CENTER_SPHERE_RADIUS, GizmoBasis, PLANE_QUAD_MAX, PLANE_QUAD_MIN, ROTATE_RING_RADIUS,
};
use crate::renderer::editor_overlay::primitives::PrimitiveBatcher;
use crate::window::arbitration::{EditTool, GizmoHandle};

const COLOR_AXIS_X: [u8; 4] = [235, 76, 76, 255];
const COLOR_AXIS_Y: [u8; 4] = [82, 214, 102, 255];
const COLOR_AXIS_Z: [u8; 4] = [78, 146, 248, 255];
const COLOR_CENTER: [u8; 4] = [232, 236, 244, 255];
const COLOR_ROTATE_RING: [u8; 4] = [72, 214, 152, 255];
const COLOR_HOVER: [u8; 4] = [255, 244, 168, 255];
const COLOR_ACTIVE: [u8; 4] = [255, 220, 64, 255];

const SHAFT_SEGMENTS: usize = 12;
const CONE_SEGMENTS: usize = 14;
const TORUS_RING_SEGMENTS: usize = 48;
const TORUS_TUBE_SEGMENTS: usize = 10;

pub(crate) struct GizmoDrawInput<'a> {
    pub(crate) basis: &'a GizmoBasis,
    pub(crate) tool: EditTool,
    pub(crate) camera_pos: Vec3,
    pub(crate) hovered: Option<GizmoHandle>,
    pub(crate) active: Option<GizmoHandle>,
    pub(crate) rotate_delta_rad: Option<f32>,
}

pub(crate) fn emit_gizmo(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    if !input.basis.scale.is_finite() || input.basis.scale <= 1e-4 {
        return;
    }
    match input.tool {
        EditTool::Select => {}
        EditTool::Move => emit_unified_gizmo(batcher, input),
        EditTool::Rotate => emit_rotate_gizmo(batcher, input),
    }
}

fn handle_color(
    base: [u8; 4],
    handle: GizmoHandle,
    hovered: Option<GizmoHandle>,
    active: Option<GizmoHandle>,
) -> [u8; 4] {
    if active == Some(handle) {
        return [COLOR_ACTIVE[0], COLOR_ACTIVE[1], COLOR_ACTIVE[2], base[3]];
    }
    if active.is_some() {
        return [
            (u16::from(base[0]) * 45 / 100) as u8,
            (u16::from(base[1]) * 45 / 100) as u8,
            (u16::from(base[2]) * 45 / 100) as u8,
            (u16::from(base[3]) * 35 / 100) as u8,
        ];
    }
    if hovered == Some(handle) {
        return [COLOR_HOVER[0], COLOR_HOVER[1], COLOR_HOVER[2], base[3]];
    }
    base
}

fn axis_tangent_frame(axis: Vec3) -> (Vec3, Vec3) {
    let ref_up = if axis.y.abs() > 0.92 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let u = axis.cross(ref_up).normalize_or(Vec3::X);
    let v = axis.cross(u).normalize_or(Vec3::Z);
    (u, v)
}

fn emit_unified_gizmo(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    emit_active_axis_guide(batcher, input);
    let ring_focused = input.active == Some(GizmoHandle::RotateYaw)
        || input.hovered == Some(GizmoHandle::RotateYaw);
    emit_plane_quads(batcher, input);
    if ring_focused {
        emit_axes_and_center(batcher, input);
        emit_yaw_ring(batcher, input, false);
    } else {
        emit_yaw_ring(batcher, input, false);
        emit_axes_and_center(batcher, input);
    }
}

fn emit_active_axis_guide(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    let Some((axis_idx, base_rgb)) = (match input.active {
        Some(GizmoHandle::AxisX) => Some((0, COLOR_AXIS_X)),
        Some(GizmoHandle::AxisY) => Some((1, COLOR_AXIS_Y)),
        Some(GizmoHandle::AxisZ) => Some((2, COLOR_AXIS_Z)),
        _ => None,
    }) else {
        return;
    };
    let basis = input.basis;
    let axis = basis.axes[axis_idx].normalize_or(Vec3::X);
    let extent = 5.0 * basis.scale;
    let guide_color = [base_rgb[0], base_rgb[1], base_rgb[2], 150];
    batcher.push_line(
        basis.origin - axis * extent,
        basis.origin + axis * extent,
        guide_color,
    );
}

fn emit_plane_quads(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    let basis = input.basis;
    let s = basis.scale;
    let signs = basis.quadrant_signs(input.camera_pos);

    let planes = [
        (
            GizmoHandle::PlaneXY,
            basis.axes[0] * signs[0],
            basis.axes[1] * signs[1],
            COLOR_AXIS_Z,
        ),
        (
            GizmoHandle::PlaneXZ,
            basis.axes[0] * signs[0],
            basis.axes[2] * signs[2],
            COLOR_AXIS_Y,
        ),
        (
            GizmoHandle::PlaneYZ,
            basis.axes[1] * signs[1],
            basis.axes[2] * signs[2],
            COLOR_AXIS_X,
        ),
    ];
    for (handle, u, v, base_rgb) in planes {
        let lo = PLANE_QUAD_MIN * s;
        let hi = PLANE_QUAD_MAX * s;
        let p0 = basis.origin + u * lo + v * lo;
        let p1 = basis.origin + u * hi + v * lo;
        let p2 = basis.origin + u * hi + v * hi;
        let p3 = basis.origin + u * lo + v * hi;

        let fill_alpha = if input.active == Some(handle) || input.hovered == Some(handle) {
            145
        } else {
            68
        };
        let fill = handle_color(
            [base_rgb[0], base_rgb[1], base_rgb[2], fill_alpha],
            handle,
            input.hovered,
            input.active,
        );
        let border = handle_color(
            [base_rgb[0], base_rgb[1], base_rgb[2], 225],
            handle,
            input.hovered,
            input.active,
        );
        batcher.push_quad_unlit(p0, p1, p2, p3, fill);
        batcher.push_line(p0, p1, border);
        batcher.push_line(p1, p2, border);
        batcher.push_line(p2, p3, border);
        batcher.push_line(p3, p0, border);
    }
}

fn emit_axes_and_center(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    let basis = input.basis;
    let s = basis.scale;

    // Painter-sort the center sphere and 3 axes back-to-front so closer shafts overlap farther ones cleanly.
    let mut parts: [(f32, u8); 4] = [
        (basis.origin.distance_squared(input.camera_pos), 3),
        (
            (basis.origin + basis.axes[0] * (0.55 * s)).distance_squared(input.camera_pos),
            0,
        ),
        (
            (basis.origin + basis.axes[1] * (0.55 * s)).distance_squared(input.camera_pos),
            1,
        ),
        (
            (basis.origin + basis.axes[2] * (0.55 * s)).distance_squared(input.camera_pos),
            2,
        ),
    ];
    parts.sort_by(|a, b| b.0.total_cmp(&a.0));

    for (_, part_id) in parts {
        match part_id {
            0 => emit_axis_arrow(batcher, basis, 0, GizmoHandle::AxisX, COLOR_AXIS_X, input),
            1 => emit_axis_arrow(batcher, basis, 1, GizmoHandle::AxisY, COLOR_AXIS_Y, input),
            2 => emit_axis_arrow(batcher, basis, 2, GizmoHandle::AxisZ, COLOR_AXIS_Z, input),
            _ => {
                let center_color = handle_color(
                    COLOR_CENTER,
                    GizmoHandle::PlaneXZ,
                    input.hovered,
                    input.active,
                );
                emit_shaded_sphere(
                    batcher,
                    basis.origin,
                    CENTER_SPHERE_RADIUS * s * 0.78,
                    center_color,
                );
            }
        }
    }
}

fn emit_axis_arrow(
    batcher: &mut PrimitiveBatcher,
    basis: &GizmoBasis,
    axis_idx: usize,
    handle: GizmoHandle,
    base_color: [u8; 4],
    input: &GizmoDrawInput<'_>,
) {
    let s = basis.scale;
    let axis = basis.axes[axis_idx].normalize_or(Vec3::X);
    let color = handle_color(base_color, handle, input.hovered, input.active);
    let highlighted = input.hovered == Some(handle) || input.active == Some(handle);
    let shaft_r = AXIS_SHAFT_RADIUS * s * if highlighted { 0.62 } else { 0.44 };
    let cone_r = AXIS_CONE_RADIUS * s * if highlighted { 1.05 } else { 0.88 };
    let p_start = basis.origin + axis * (AXIS_SHAFT_START * s);
    let p_end = basis.origin + axis * (AXIS_SHAFT_END * s);
    let p_tip = basis.origin + axis * (AXIS_TIP * s);
    let (u, v) = axis_tangent_frame(axis);

    // Cylinder shaft
    for i in 0..SHAFT_SEGMENTS {
        let a0 = TAU * (i as f32) / (SHAFT_SEGMENTS as f32);
        let a1 = TAU * ((i + 1) as f32) / (SHAFT_SEGMENTS as f32);
        let n0 = u * a0.cos() + v * a0.sin();
        let n1 = u * a1.cos() + v * a1.sin();
        let b0 = p_start + n0 * shaft_r;
        let b1 = p_start + n1 * shaft_r;
        let t0 = p_end + n0 * shaft_r;
        let t1 = p_end + n1 * shaft_r;
        batcher.push_tri_shaded([b0, b1, t1], [n0, n1, n1], color);
        batcher.push_tri_shaded([b0, t1, t0], [n0, n1, n0], color);
    }

    // Cone arrowhead + base cap
    let cone_len = (AXIS_TIP - AXIS_SHAFT_END) * s;
    let slope_up = (cone_r / cone_len.max(1e-4)).clamp(0.0, 2.0);
    for i in 0..CONE_SEGMENTS {
        let a0 = TAU * (i as f32) / (CONE_SEGMENTS as f32);
        let a1 = TAU * ((i + 1) as f32) / (CONE_SEGMENTS as f32);
        let r0 = u * a0.cos() + v * a0.sin();
        let r1 = u * a1.cos() + v * a1.sin();
        let c0 = p_end + r0 * cone_r;
        let c1 = p_end + r1 * cone_r;
        let n0 = (r0 + axis * slope_up).normalize_or(r0);
        let n1 = (r1 + axis * slope_up).normalize_or(r1);
        let nt = ((n0 + n1) * 0.5).normalize_or(axis);
        batcher.push_tri_shaded([c0, c1, p_tip], [n0, n1, nt], color);
        batcher.push_tri_shaded([p_end, c1, c0], [-axis, -axis, -axis], color);
    }
}

fn emit_shaded_sphere(batcher: &mut PrimitiveBatcher, center: Vec3, radius: f32, color: [u8; 4]) {
    const LAT: usize = 6;
    const LON: usize = 12;
    for i in 0..LAT {
        let phi0 = std::f32::consts::PI * (i as f32) / (LAT as f32);
        let phi1 = std::f32::consts::PI * ((i + 1) as f32) / (LAT as f32);
        let (sp0, cp0) = phi0.sin_cos();
        let (sp1, cp1) = phi1.sin_cos();
        for j in 0..LON {
            let th0 = TAU * (j as f32) / (LON as f32);
            let th1 = TAU * ((j + 1) as f32) / (LON as f32);
            let (st0, ct0) = th0.sin_cos();
            let (st1, ct1) = th1.sin_cos();
            let n00 = Vec3::new(sp0 * ct0, cp0, sp0 * st0);
            let n10 = Vec3::new(sp1 * ct0, cp1, sp1 * st0);
            let n11 = Vec3::new(sp1 * ct1, cp1, sp1 * st1);
            let n01 = Vec3::new(sp0 * ct1, cp0, sp0 * st1);
            if i > 0 {
                batcher.push_tri_shaded(
                    [
                        center + n00 * radius,
                        center + n10 * radius,
                        center + n01 * radius,
                    ],
                    [n00, n10, n01],
                    color,
                );
            }
            if i + 1 < LAT {
                batcher.push_tri_shaded(
                    [
                        center + n10 * radius,
                        center + n11 * radius,
                        center + n01 * radius,
                    ],
                    [n10, n11, n01],
                    color,
                );
            }
        }
    }
}

fn emit_rotate_gizmo(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>) {
    emit_yaw_ring(batcher, input, true);
    emit_shaded_sphere(
        batcher,
        input.basis.origin,
        CENTER_SPHERE_RADIUS * input.basis.scale * 0.55,
        COLOR_CENTER,
    );
}

fn emit_yaw_ring(batcher: &mut PrimitiveBatcher, input: &GizmoDrawInput<'_>, standalone: bool) {
    let basis = input.basis;
    let s = basis.scale;
    let major_r = ROTATE_RING_RADIUS * s;
    let highlighted = input.hovered == Some(GizmoHandle::RotateYaw)
        || input.active == Some(GizmoHandle::RotateYaw);
    let tube_r = match (standalone, highlighted) {
        (true, true) => 0.040 * s,
        (true, false) => 0.028 * s,
        (false, true) => 0.034 * s,
        (false, false) => 0.022 * s,
    };
    let ring_color = handle_color(
        COLOR_ROTATE_RING,
        GizmoHandle::RotateYaw,
        input.hovered,
        input.active,
    );

    let ax = basis.axes[0].normalize_or(Vec3::X);
    let ay = basis.axes[1].normalize_or(Vec3::Y);
    let az = basis.axes[2].normalize_or(Vec3::Z);

    // Angle-delta fan wedge (drawn before torus so the ring stays crisp on the rim).
    if let Some(delta) = input.rotate_delta_rad
        && delta.is_finite()
        && delta.abs() > 1e-4
    {
        emit_rotate_angle_wedge(batcher, basis.origin, [ax, ay, az], major_r * 0.96, delta);
    }

    // Yaw torus ring in the local XZ plane around +Y.
    for i in 0..TORUS_RING_SEGMENTS {
        let u0 = TAU * (i as f32) / (TORUS_RING_SEGMENTS as f32);
        let u1 = TAU * ((i + 1) as f32) / (TORUS_RING_SEGMENTS as f32);
        let rad0 = ax * u0.cos() + az * u0.sin();
        let rad1 = ax * u1.cos() + az * u1.sin();
        let c0 = basis.origin + rad0 * major_r;
        let c1 = basis.origin + rad1 * major_r;

        for j in 0..TORUS_TUBE_SEGMENTS {
            let v0 = TAU * (j as f32) / (TORUS_TUBE_SEGMENTS as f32);
            let v1 = TAU * ((j + 1) as f32) / (TORUS_TUBE_SEGMENTS as f32);
            let (sv0, cv0) = v0.sin_cos();
            let (sv1, cv1) = v1.sin_cos();

            let n00 = (rad0 * cv0 + ay * sv0).normalize_or(ay);
            let n10 = (rad1 * cv0 + ay * sv0).normalize_or(ay);
            let n11 = (rad1 * cv1 + ay * sv1).normalize_or(ay);
            let n01 = (rad0 * cv1 + ay * sv1).normalize_or(ay);

            let p00 = c0 + n00 * tube_r;
            let p10 = c1 + n10 * tube_r;
            let p11 = c1 + n11 * tube_r;
            let p01 = c0 + n01 * tube_r;

            batcher.push_tri_shaded([p00, p10, p11], [n00, n10, n11], ring_color);
            batcher.push_tri_shaded([p00, p11, p01], [n00, n11, n01], ring_color);
        }
    }

    // Crisp 45-degree compass ticks on the ring interior for visual snap feedback.
    let tick_base = [228, 244, 248, if highlighted { 220 } else { 130 }];
    let tick_color = handle_color(
        tick_base,
        GizmoHandle::RotateYaw,
        input.hovered,
        input.active,
    );
    for k in 0..8 {
        let ang = TAU * (k as f32) / 8.0;
        let dir = ax * ang.cos() + az * ang.sin();
        let inner = if k % 2 == 0 { 0.85 } else { 0.90 };
        batcher.push_line(
            basis.origin + dir * (major_r * inner),
            basis.origin + dir * (major_r * 0.96),
            tick_color,
        );
    }
}

fn emit_rotate_angle_wedge(
    batcher: &mut PrimitiveBatcher,
    origin: Vec3,
    axes: [Vec3; 3],
    radius: f32,
    delta_rad: f32,
) {
    let clamped = delta_rad.clamp(-TAU, TAU);
    let steps = ((clamped.abs() / 0.08).ceil() as usize).clamp(4, 64);
    let wedge_fill = [255, 214, 72, 108];
    let ray_color = [255, 242, 168, 245];

    // Right-handed +Y yaw rotates +X toward -Z (`Quat::from_rotation_y(a) * +X = cos(a)*X - sin(a)*Z`).
    let dir_at = |ang: f32| -> Vec3 {
        let (s, c) = ang.sin_cos();
        axes[0] * c - axes[2] * s
    };

    let mut prev = origin + dir_at(0.0) * radius;
    batcher.push_line(origin, prev, ray_color);
    for i in 1..=steps {
        let ang = clamped * (i as f32) / (steps as f32);
        let curr = origin + dir_at(ang) * radius;
        batcher.push_tri_unlit(origin, prev, curr, wedge_fill);
        batcher.push_line(prev, curr, ray_color);
        prev = curr;
    }
    batcher.push_line(origin, prev, ray_color);
}
