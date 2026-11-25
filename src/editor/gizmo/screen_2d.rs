use std::f32::consts::TAU;

use glam::{Mat4, Vec3};

use super::{
    AXIS_SHAFT_END, AXIS_SHAFT_START, AXIS_TIP, GizmoBasis, PLANE_QUAD_MAX, PLANE_QUAD_MIN,
    ROTATE_RING_RADIUS,
};
use crate::window::arbitration::{EditTool, GizmoHandle};

const YAW_RING_SEGMENTS: usize = 48;
const YAW_TICK_COUNT: usize = 8;
const YAW_TICK_INNER: f32 = 0.86;
const YAW_TICK_OUTER: f32 = 0.97;

const CENTER_HIT_RADIUS_PX: f32 = 9.5;
const AXIS_HIT_RADIUS_PX: f32 = 8.0;
const PLANE_EDGE_HIT_PX: f32 = 2.0;
const PLANE_MIN_AREA_PX2: f32 = 24.0;
const RING_HIT_RADIUS_PX: f32 = 8.0;

/// Projected 2D screen-space geometry for a single gizmo translation axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedGizmoAxis2D {
    pub origin_px: [f32; 2],
    pub shaft_start_px: [f32; 2],
    pub shaft_end_px: [f32; 2],
    pub tip_px: [f32; 2],
    pub handle: GizmoHandle,
    pub axis_idx: usize,
    pub dist_sq_to_cam: f32,
}

/// Projected 2D screen-space quad for a camera-facing translation plane handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedGizmoPlane2D {
    pub corners_px: [[f32; 2]; 4],
    pub signed_area: f32,
    pub handle: GizmoHandle,
    pub axis_idx: usize,
}

/// Full 2D screen-space projection of the unified transform gizmo for vector rendering and picking.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedGizmo2D {
    pub origin_px: [f32; 2],
    pub axes: Vec<ProjectedGizmoAxis2D>,
    pub planes: Vec<ProjectedGizmoPlane2D>,
    pub yaw_ring: Vec<Option<[f32; 2]>>,
    pub yaw_ticks: Vec<([f32; 2], [f32; 2])>,
}

/// Projects a world-space point into 2D viewport coordinates (`[0..w, 0..h]`, `+Y` down).
///
/// Returns `None` when the point is behind the camera (`clip.w <= 1e-4`), or any coordinate is non-finite.
pub fn project_world_to_viewport(
    vp: Mat4,
    viewport_size: [f32; 2],
    world: Vec3,
) -> Option<[f32; 2]> {
    let [w, h] = viewport_size;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || !world.is_finite() {
        return None;
    }
    let clip = vp * world.extend(1.0);
    if !clip.w.is_finite() || clip.w <= 1e-4 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !ndc.x.is_finite() || !ndc.y.is_finite() {
        return None;
    }
    let px_x = (ndc.x * 0.5 + 0.5) * w;
    let px_y = (0.5 - ndc.y * 0.5) * h;
    (px_x.is_finite() && px_y.is_finite()).then_some([px_x, px_y])
}

/// Projects all gizmo handles (origin, 3 axes, 3 camera-facing plane quads, 49-point yaw ring,
/// and 8 compass ticks) into viewport coordinates of size `viewport_size`.
pub fn project_gizmo_2d(
    basis: &GizmoBasis,
    vp: Mat4,
    viewport_size: [f32; 2],
    camera_pos: Vec3,
) -> Option<ProjectedGizmo2D> {
    if !basis.scale.is_finite() || basis.scale <= 1e-4 {
        return None;
    }
    let origin_px = project_world_to_viewport(vp, viewport_size, basis.origin)?;
    let s = basis.scale;

    let axis_specs = [
        (0usize, GizmoHandle::AxisX, Vec3::X),
        (1usize, GizmoHandle::AxisY, Vec3::Y),
        (2usize, GizmoHandle::AxisZ, Vec3::Z),
    ];
    let mut axes = Vec::with_capacity(3);
    for (axis_idx, handle, fallback) in axis_specs {
        let dir = basis.axes[axis_idx].normalize_or(fallback);
        let p_start = basis.origin + dir * (AXIS_SHAFT_START * s);
        let p_end = basis.origin + dir * (AXIS_SHAFT_END * s);
        let p_tip = basis.origin + dir * (AXIS_TIP * s);
        if let (Some(shaft_start_px), Some(shaft_end_px), Some(tip_px)) = (
            project_world_to_viewport(vp, viewport_size, p_start),
            project_world_to_viewport(vp, viewport_size, p_end),
            project_world_to_viewport(vp, viewport_size, p_tip),
        ) {
            let mid = basis.origin + dir * (0.55 * s);
            axes.push(ProjectedGizmoAxis2D {
                origin_px,
                shaft_start_px,
                shaft_end_px,
                tip_px,
                handle,
                axis_idx,
                dist_sq_to_cam: mid.distance_squared(camera_pos),
            });
        }
    }

    let signs = basis.quadrant_signs(camera_pos);
    let plane_specs = [
        (
            GizmoHandle::PlaneXY,
            basis.axes[0] * signs[0],
            basis.axes[1] * signs[1],
            2usize,
        ),
        (
            GizmoHandle::PlaneXZ,
            basis.axes[0] * signs[0],
            basis.axes[2] * signs[2],
            1usize,
        ),
        (
            GizmoHandle::PlaneYZ,
            basis.axes[1] * signs[1],
            basis.axes[2] * signs[2],
            0usize,
        ),
    ];
    let lo = PLANE_QUAD_MIN * s;
    let hi = PLANE_QUAD_MAX * s;
    let mut planes = Vec::with_capacity(3);
    for (handle, u, v, axis_idx) in plane_specs {
        let w0 = basis.origin + u * lo + v * lo;
        let w1 = basis.origin + u * hi + v * lo;
        let w2 = basis.origin + u * hi + v * hi;
        let w3 = basis.origin + u * lo + v * hi;
        if let (Some(c0), Some(c1), Some(c2), Some(c3)) = (
            project_world_to_viewport(vp, viewport_size, w0),
            project_world_to_viewport(vp, viewport_size, w1),
            project_world_to_viewport(vp, viewport_size, w2),
            project_world_to_viewport(vp, viewport_size, w3),
        ) {
            let corners_px = [c0, c1, c2, c3];
            planes.push(ProjectedGizmoPlane2D {
                corners_px,
                signed_area: quad_signed_area(&corners_px),
                handle,
                axis_idx,
            });
        }
    }

    let ax = basis.axes[0].normalize_or(Vec3::X);
    let az = basis.axes[2].normalize_or(Vec3::Z);
    let ring_r = ROTATE_RING_RADIUS * s;
    let mut yaw_ring = Vec::with_capacity(YAW_RING_SEGMENTS + 1);
    for i in 0..=YAW_RING_SEGMENTS {
        let ang = TAU * (i as f32) / (YAW_RING_SEGMENTS as f32);
        let (sa, ca) = ang.sin_cos();
        let pt = basis.origin + (ax * ca + az * sa) * ring_r;
        yaw_ring.push(project_world_to_viewport(vp, viewport_size, pt));
    }

    let mut yaw_ticks = Vec::with_capacity(YAW_TICK_COUNT);
    for k in 0..YAW_TICK_COUNT {
        let ang = TAU * (k as f32) / (YAW_TICK_COUNT as f32);
        let (sa, ca) = ang.sin_cos();
        let dir = ax * ca + az * sa;
        let inner = basis.origin + dir * (ring_r * YAW_TICK_INNER);
        let outer = basis.origin + dir * (ring_r * YAW_TICK_OUTER);
        if let (Some(p0), Some(p1)) = (
            project_world_to_viewport(vp, viewport_size, inner),
            project_world_to_viewport(vp, viewport_size, outer),
        ) {
            yaw_ticks.push((p0, p1));
        }
    }

    Some(ProjectedGizmo2D {
        origin_px,
        axes,
        planes,
        yaw_ring,
        yaw_ticks,
    })
}

/// 2D screen-space pixel-distance gizmo hit test matching the vector overlay 1:1.
///
/// `hit_scale` converts logical pixel tolerances into `cursor_px`'s coordinate space
/// (pass `last_ui_ppp.max(1.0)` when `cursor_px` and `viewport_size` are in physical pixels).
pub fn hit_test_gizmo_2d(
    cursor_px: [f32; 2],
    basis: &GizmoBasis,
    vp: Mat4,
    viewport_size: [f32; 2],
    camera_pos: Vec3,
    tool: EditTool,
    hit_scale: f32,
) -> Option<GizmoHandle> {
    if tool == EditTool::Select || !cursor_px[0].is_finite() || !cursor_px[1].is_finite() {
        return None;
    }
    let scale = if hit_scale.is_finite() {
        hit_scale.max(0.5)
    } else {
        1.0
    };
    let proj = project_gizmo_2d(basis, vp, viewport_size, camera_pos)?;

    match tool {
        EditTool::Select => None,
        EditTool::Rotate => hit_test_yaw_ring_2d(cursor_px, &proj.yaw_ring, scale),
        EditTool::Move => hit_test_move_2d(cursor_px, &proj, scale),
    }
}

fn hit_test_move_2d(
    cursor_px: [f32; 2],
    proj: &ProjectedGizmo2D,
    scale: f32,
) -> Option<GizmoHandle> {
    // 1. Center pivot -> horizontal PlaneXZ drag.
    if dist_2d(cursor_px, proj.origin_px) <= CENTER_HIT_RADIUS_PX * scale {
        return Some(GizmoHandle::PlaneXZ);
    }

    // 2. Axis shafts & tips.
    let axis_thresh = AXIS_HIT_RADIUS_PX * scale;
    let mut best_axis: Option<(GizmoHandle, f32, f32)> = None;
    for axis in &proj.axes {
        let d = point_to_segment_dist(cursor_px, axis.shaft_start_px, axis.tip_px);
        if d <= axis_thresh {
            let better = best_axis.is_none_or(|(_, prev_d, prev_cam)| {
                d < prev_d - 1e-3 || ((d - prev_d).abs() <= 1e-3 && axis.dist_sq_to_cam < prev_cam)
            });
            if better {
                best_axis = Some((axis.handle, d, axis.dist_sq_to_cam));
            }
        }
    }
    if let Some((handle, _, _)) = best_axis {
        return Some(handle);
    }

    // 3. Camera-facing plane quads (skip degenerate edge-on quads).
    let min_area = PLANE_MIN_AREA_PX2 * scale * scale;
    let edge_tol = PLANE_EDGE_HIT_PX * scale;
    let mut best_plane: Option<(GizmoHandle, f32)> = None;
    for plane in &proj.planes {
        if plane.signed_area.abs() < min_area {
            continue;
        }
        let inside = point_in_convex_quad(cursor_px, &plane.corners_px);
        let edge_d = if inside {
            0.0
        } else {
            point_to_quad_edges_dist(cursor_px, &plane.corners_px)
        };
        if inside || edge_d <= edge_tol {
            let score = if inside { 0.0 } else { edge_d };
            if best_plane.is_none_or(|(_, prev)| score < prev) {
                best_plane = Some((plane.handle, score));
            }
        }
    }
    if let Some((handle, _)) = best_plane {
        return Some(handle);
    }

    // 4. Yaw rotation ring.
    hit_test_yaw_ring_2d(cursor_px, &proj.yaw_ring, scale)
}

fn hit_test_yaw_ring_2d(
    cursor_px: [f32; 2],
    ring: &[Option<[f32; 2]>],
    scale: f32,
) -> Option<GizmoHandle> {
    let thresh = RING_HIT_RADIUS_PX * scale;
    for pair in ring.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1])
            && point_to_segment_dist(cursor_px, a, b) <= thresh
        {
            return Some(GizmoHandle::RotateYaw);
        }
    }
    None
}

fn dist_2d(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn point_to_segment_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab_x = b[0] - a[0];
    let ab_y = b[1] - a[1];
    let len_sq = ab_x * ab_x + ab_y * ab_y;
    if len_sq <= 1e-8 {
        return dist_2d(p, a);
    }
    let t = (((p[0] - a[0]) * ab_x + (p[1] - a[1]) * ab_y) / len_sq).clamp(0.0, 1.0);
    let proj_x = a[0] + ab_x * t;
    let proj_y = a[1] + ab_y * t;
    (p[0] - proj_x).hypot(p[1] - proj_y)
}

fn quad_signed_area(c: &[[f32; 2]; 4]) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..4 {
        let a = c[i];
        let b = c[(i + 1) % 4];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn point_in_convex_quad(p: [f32; 2], c: &[[f32; 2]; 4]) -> bool {
    let mut has_pos = false;
    let mut has_neg = false;
    for i in 0..4 {
        let a = c[i];
        let b = c[(i + 1) % 4];
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cross > 1e-4 {
            has_pos = true;
        } else if cross < -1e-4 {
            has_neg = true;
        }
        if has_pos && has_neg {
            return false;
        }
    }
    has_pos || has_neg
}

fn point_to_quad_edges_dist(p: [f32; 2], c: &[[f32; 2]; 4]) -> f32 {
    let mut min_d = f32::INFINITY;
    for i in 0..4 {
        min_d = min_d.min(point_to_segment_dist(p, c[i], c[(i + 1) % 4]));
    }
    min_d
}
