mod drag_solve;
mod screen_2d;

use std::f32::consts::PI;

use glam::{Quat, Vec3};

pub use self::drag_solve::{
    GizmoDragInput, GizmoDragSolution, axis_dir_for_handle, plane_normal_for_handle,
    solve_gizmo_drag_entries,
};
pub use self::screen_2d::{
    ProjectedGizmo2D, ProjectedGizmoAxis2D, ProjectedGizmoPlane2D, hit_test_gizmo_2d,
    project_gizmo_2d, project_world_to_viewport,
};

use crate::editor::modes::{EditTool, GizmoHandle};
use crate::editor::picking::PickRay;

/// Constant screen-size multiplier applied to `dist * tan(fov_y / 2)`.
pub const GIZMO_SCALE_FACTOR: f32 = 0.22;
pub const GIZMO_SCALE_MIN: f32 = 0.15;
pub const GIZMO_SCALE_MAX: f32 = 25.0;

/// Unscaled gizmo geometry proportions (multiplied by `GizmoBasis::scale`).
pub const CENTER_SPHERE_RADIUS: f32 = 0.095;
pub const AXIS_SHAFT_START: f32 = 0.11;
pub const AXIS_SHAFT_END: f32 = 0.84;
pub const AXIS_SHAFT_RADIUS: f32 = 0.048;
pub const AXIS_CONE_RADIUS: f32 = 0.092;
pub const AXIS_TIP: f32 = 1.08;
pub const PLANE_QUAD_MIN: f32 = 0.19;
pub const PLANE_QUAD_MAX: f32 = 0.44;
pub const ROTATE_RING_RADIUS: f32 = 0.78;
pub const ROTATE_TUBE_RADIUS: f32 = 0.085;

const PRIORITY_CLOSE_FACTOR: f32 = 0.25;
const PLANE_GRAZING_EPS: f32 = 1e-4;
const AXIS_PARALLEL_EPS: f32 = 1e-4;

/// Local/world orthonormal basis and constant screen-size scale for the 3D transform gizmo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoBasis {
    pub origin: Vec3,
    pub axes: [Vec3; 3],
    pub scale: f32,
}

impl GizmoBasis {
    /// Constructs a gizmo basis at `origin` with optional right-handed `+Y` local yaw and
    /// constant screen-size scaling `dist * (fov_y_rad * 0.5).tan() * 0.22` clamped to `[0.15, 25.0]`.
    pub fn new(origin: Vec3, local_yaw: Option<f32>, camera_pos: Vec3, fov_y_rad: f32) -> Self {
        let axes = match local_yaw {
            Some(yaw) if yaw.is_finite() => {
                let rot = Quat::from_rotation_y(yaw);
                [
                    (rot * Vec3::X).normalize(),
                    Vec3::Y,
                    (rot * Vec3::Z).normalize(),
                ]
            }
            _ => [Vec3::X, Vec3::Y, Vec3::Z],
        };

        let dist = (camera_pos - origin).length();
        let half_fov = fov_y_rad.clamp(0.05, 3.0) * 0.5;
        let raw_scale = dist * half_fov.tan() * GIZMO_SCALE_FACTOR;
        let scale = if raw_scale.is_finite() {
            raw_scale.clamp(GIZMO_SCALE_MIN, GIZMO_SCALE_MAX)
        } else {
            GIZMO_SCALE_MIN
        };

        Self {
            origin,
            axes,
            scale,
        }
    }

    /// Returns per-axis quadrant signs (`+1.0` or `-1.0`) facing `camera_pos`.
    pub fn quadrant_signs(&self, camera_pos: Vec3) -> [f32; 3] {
        let to_cam = camera_pos - self.origin;
        [
            if to_cam.dot(self.axes[0]) < 0.0 {
                -1.0
            } else {
                1.0
            },
            if to_cam.dot(self.axes[1]) < 0.0 {
                -1.0
            } else {
                1.0
            },
            if to_cam.dot(self.axes[2]) < 0.0 {
                -1.0
            } else {
                1.0
            },
        ]
    }
}

/// Result of an analytic CPU raycast against the active 3D gizmo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoHit {
    pub handle: GizmoHandle,
    pub t: f32,
}

/// Analytic raycast against the active gizmo using positive-quadrant plane handles.
///
/// For `EditTool::Move` (Unified Gizmo), tests the center sphere (`GizmoHandle::PlaneXZ`),
/// 3 axis arrows (`AxisX/Y/Z`), 3 plane quads (`PlaneXY/XZ/YZ`), and horizontal yaw rotation
/// ring (`RotateYaw`) simultaneously with tie-break priority
/// `center > axis > plane > rotate_ring` when hits are within `0.25 * scale`, and closest `t`
/// otherwise.
pub fn hit_test_gizmo(ray: &PickRay, basis: &GizmoBasis, tool: EditTool) -> Option<GizmoHit> {
    hit_test_gizmo_oriented(ray, basis, tool, None)
}

/// Variant of [`hit_test_gizmo`] that orients the 3 move plane quads toward `camera_pos` when `Some`.
pub fn hit_test_gizmo_oriented(
    ray: &PickRay,
    basis: &GizmoBasis,
    tool: EditTool,
    camera_pos: Option<Vec3>,
) -> Option<GizmoHit> {
    if !basis.scale.is_finite() || basis.scale <= 0.0 || !ray.origin.is_finite() {
        return None;
    }
    let dir = ray.dir.normalize_or_zero();
    if dir.length_squared() < 1e-12 || !dir.is_finite() {
        return None;
    }
    let unit_ray = PickRay {
        origin: ray.origin,
        dir,
    };
    match tool {
        EditTool::Select => None,
        EditTool::Move => hit_test_unified_gizmo(&unit_ray, basis, camera_pos),
        EditTool::Rotate => hit_test_rotate_gizmo(&unit_ray, basis),
    }
}

/// Signed distance along `axis_dir` from `origin` to the closest point on the axis to `ray`.
///
/// Returns `None` when the ray is nearly parallel to `axis_dir` or closest behind the ray origin.
pub fn solve_axis_drag(ray: &PickRay, origin: Vec3, axis_dir: Vec3) -> Option<f32> {
    let u = axis_dir.normalize_or_zero();
    let d = ray.dir.normalize_or_zero();
    if u.length_squared() < 1e-12 || d.length_squared() < 1e-12 {
        return None;
    }

    let w0 = origin - ray.origin;
    let b = u.dot(d);
    let denom = 1.0 - b * b;
    if !denom.is_finite() || denom < AXIS_PARALLEL_EPS {
        return None;
    }

    let d_dot = u.dot(w0);
    let e_dot = d.dot(w0);
    let t_ray = (e_dot - b * d_dot) / denom;
    if !t_ray.is_finite() || t_ray < 0.0 {
        return None;
    }

    let s = (b * e_dot - d_dot) / denom;
    s.is_finite().then_some(s)
}

/// Ray-plane intersection with a `|dot| > 1e-4` grazing-angle guard.
pub fn solve_plane_drag(ray: &PickRay, plane_origin: Vec3, plane_normal: Vec3) -> Option<Vec3> {
    let n = plane_normal.normalize_or_zero();
    if n.length_squared() < 1e-12 {
        return None;
    }
    let denom = ray.dir.dot(n);
    if !denom.is_finite() || denom.abs() <= PLANE_GRAZING_EPS {
        return None;
    }
    let t = (plane_origin - ray.origin).dot(n) / denom;
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let hit = ray.point_at(t);
    hit.is_finite().then_some(hit)
}

/// Signed delta yaw (radians in `(-PI, PI]`) around `+Y` from `start_vec_xz` to the ray's
/// horizontal intersection on the `y = origin.y` plane.
///
/// Follows the right-handed `+Y` convention (`Quat::from_rotation_y(delta) * start == current`).
pub fn solve_yaw_drag(ray: &PickRay, origin: Vec3, start_vec_xz: Vec3) -> Option<f32> {
    let start_flat = Vec3::new(start_vec_xz.x, 0.0, start_vec_xz.z);
    let start_len_sq = start_flat.length_squared();
    if !start_len_sq.is_finite() || start_len_sq < 1e-8 {
        return None;
    }
    let start_dir = start_flat / start_len_sq.sqrt();

    let hit_pos = solve_plane_drag(ray, origin, Vec3::Y)?;
    let cur_flat = Vec3::new(hit_pos.x - origin.x, 0.0, hit_pos.z - origin.z);
    let cur_len_sq = cur_flat.length_squared();
    if !cur_len_sq.is_finite() || cur_len_sq < 1e-8 {
        return None;
    }
    let cur_dir = cur_flat / cur_len_sq.sqrt();

    let sin_y = start_dir.cross(cur_dir).y;
    let cos_y = start_dir.dot(cur_dir);
    let mut delta = sin_y.atan2(cos_y);
    if !delta.is_finite() {
        return None;
    }
    if delta <= -PI {
        delta = PI;
    }
    Some(delta)
}

fn hit_test_unified_gizmo(
    ray: &PickRay,
    basis: &GizmoBasis,
    camera_pos: Option<Vec3>,
) -> Option<GizmoHit> {
    let s = basis.scale;
    let center_t = ray_sphere(ray, basis.origin, CENTER_SPHERE_RADIUS * s);

    let axis_handles = [
        (GizmoHandle::AxisX, basis.axes[0]),
        (GizmoHandle::AxisY, basis.axes[1]),
        (GizmoHandle::AxisZ, basis.axes[2]),
    ];
    let mut best_axis: Option<GizmoHit> = None;
    for (handle, axis) in axis_handles {
        let cyl_t = ray_cylinder(
            ray,
            basis.origin,
            axis,
            AXIS_SHAFT_START * s,
            AXIS_SHAFT_END * s,
            AXIS_SHAFT_RADIUS * s,
        );
        let cone_t = ray_cone(
            ray,
            basis.origin,
            axis,
            AXIS_SHAFT_END * s,
            AXIS_TIP * s,
            AXIS_CONE_RADIUS * s,
        );
        let hit_t = match (cyl_t, cone_t) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(t) = hit_t
            && best_axis.is_none_or(|prev| t < prev.t)
        {
            best_axis = Some(GizmoHit { handle, t });
        }
    }

    let signs = camera_pos.map_or([1.0, 1.0, 1.0], |cam| basis.quadrant_signs(cam));
    let plane_specs = [
        (
            GizmoHandle::PlaneXY,
            basis.axes[0] * signs[0],
            basis.axes[1] * signs[1],
        ),
        (
            GizmoHandle::PlaneXZ,
            basis.axes[0] * signs[0],
            basis.axes[2] * signs[2],
        ),
        (
            GizmoHandle::PlaneYZ,
            basis.axes[1] * signs[1],
            basis.axes[2] * signs[2],
        ),
    ];
    let mut best_plane: Option<GizmoHit> = None;
    for (handle, u, v) in plane_specs {
        if let Some(t) = ray_quad(
            ray,
            basis.origin,
            u,
            v,
            PLANE_QUAD_MIN * s,
            PLANE_QUAD_MAX * s,
        ) && best_plane.is_none_or(|prev| t < prev.t)
        {
            best_plane = Some(GizmoHit { handle, t });
        }
    }

    let rotate_hit = hit_test_rotate_gizmo(ray, basis);
    let center_hit = center_t.map(|t| GizmoHit {
        handle: GizmoHandle::PlaneXZ,
        t,
    });
    select_prioritized_hit(
        center_hit,
        best_axis,
        best_plane,
        rotate_hit,
        PRIORITY_CLOSE_FACTOR * s,
    )
}

fn select_prioritized_hit(
    center: Option<GizmoHit>,
    axis: Option<GizmoHit>,
    plane: Option<GizmoHit>,
    rotate: Option<GizmoHit>,
    close_eps: f32,
) -> Option<GizmoHit> {
    let move_candidates = [center, axis, plane];
    let mut min_t = f32::INFINITY;
    for candidate in move_candidates.into_iter().flatten() {
        min_t = min_t.min(candidate.t);
    }
    if min_t.is_finite() {
        for candidate in move_candidates.into_iter().flatten() {
            if candidate.t <= min_t + close_eps {
                return Some(candidate);
            }
        }
        return move_candidates
            .into_iter()
            .flatten()
            .min_by(|a, b| a.t.total_cmp(&b.t));
    }
    rotate
}

fn hit_test_rotate_gizmo(ray: &PickRay, basis: &GizmoBasis) -> Option<GizmoHit> {
    let major_r = ROTATE_RING_RADIUS * basis.scale;
    let tube_r = ROTATE_TUBE_RADIUS * basis.scale;
    let normal = basis.axes[1].normalize_or_zero();
    if normal.length_squared() < 1e-12 {
        return None;
    }

    let (t_enter, t_exit) = ray_sphere_interval(ray, basis.origin, major_r + tube_r)?;
    let hit_eps = (tube_r * 1e-3).max(1e-5);
    let mut t = t_enter;

    // Exact 1-Lipschitz torus SDF sphere tracing handles overhead through 0-degree edge-on views.
    for _ in 0..96 {
        let q = ray.point_at(t) - basis.origin;
        let y = q.dot(normal);
        let rho = (q - normal * y).length();
        let sdf = (rho - major_r).hypot(y) - tube_r;
        if sdf <= hit_eps {
            return Some(GizmoHit {
                handle: GizmoHandle::RotateYaw,
                t,
            });
        }
        t += sdf;
        if t > t_exit {
            break;
        }
    }
    None
}

fn ray_sphere(ray: &PickRay, center: Vec3, radius: f32) -> Option<f32> {
    ray_sphere_interval(ray, center, radius).map(|(t_enter, _)| t_enter)
}

fn ray_sphere_interval(ray: &PickRay, center: Vec3, radius: f32) -> Option<(f32, f32)> {
    let oc = ray.origin - center;
    let b = oc.dot(ray.dir);
    let c = oc.length_squared() - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 || !disc.is_finite() {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let t0 = -b - sqrt_d;
    let t1 = -b + sqrt_d;
    if t1 < 0.0 {
        return None;
    }
    Some((t0.max(0.0), t1))
}

fn ray_cylinder(
    ray: &PickRay,
    origin: Vec3,
    axis: Vec3,
    start: f32,
    end: f32,
    radius: f32,
) -> Option<f32> {
    let oc = ray.origin - origin;
    let d_par = ray.dir.dot(axis);
    let d_perp = ray.dir - axis * d_par;
    let o_par = oc.dot(axis);
    let o_perp = oc - axis * o_par;
    let r2 = radius * radius;

    if (start..=end).contains(&o_par) && o_perp.length_squared() <= r2 {
        return Some(0.0);
    }

    let mut best_t = f32::INFINITY;
    let a = d_perp.length_squared();
    let b = o_perp.dot(d_perp);
    let c = o_perp.length_squared() - r2;
    if a > 1e-10 {
        let disc = b * b - a * c;
        if disc >= 0.0 {
            let sqrt_d = disc.sqrt();
            for t in [(-b - sqrt_d) / a, (-b + sqrt_d) / a] {
                if t >= 0.0 && (start..=end).contains(&(o_par + t * d_par)) {
                    best_t = best_t.min(t);
                }
            }
        }
    }

    if d_par.abs() > 1e-8 {
        for cap_s in [start, end] {
            let t = (cap_s - o_par) / d_par;
            if t >= 0.0 && (o_perp + d_perp * t).length_squared() <= r2 {
                best_t = best_t.min(t);
            }
        }
    }

    best_t.is_finite().then_some(best_t)
}

fn solve_cone_side(a: f32, b: f32, c: f32, o_z: f32, d_z: f32, height: f32) -> f32 {
    let mut best_t = f32::INFINITY;
    if a.abs() > 1e-10 {
        let disc = b * b - a * c;
        if disc >= 0.0 {
            let sqrt_d = disc.sqrt();
            for t in [(-b - sqrt_d) / a, (-b + sqrt_d) / a] {
                if t >= 0.0 && (0.0..=height).contains(&(o_z + t * d_z)) {
                    best_t = best_t.min(t);
                }
            }
        }
    } else if b.abs() > 1e-10 {
        let t = -c / (2.0 * b);
        if t >= 0.0 && (0.0..=height).contains(&(o_z + t * d_z)) {
            best_t = best_t.min(t);
        }
    }
    best_t
}

fn ray_cone(
    ray: &PickRay,
    origin: Vec3,
    axis: Vec3,
    base: f32,
    tip: f32,
    base_radius: f32,
) -> Option<f32> {
    let height = tip - base;
    if height <= 1e-6 || base_radius <= 0.0 {
        return None;
    }
    let apex = origin + axis * tip;
    let axis_down = -axis;
    let oc = ray.origin - apex;
    let d_z = ray.dir.dot(axis_down);
    let d_p = ray.dir - axis_down * d_z;
    let o_z = oc.dot(axis_down);
    let o_p = oc - axis_down * o_z;
    let k = base_radius / height;
    let k2 = k * k;

    if (0.0..=height).contains(&o_z) && o_p.length_squared() <= k2 * o_z * o_z {
        return Some(0.0);
    }

    let a = d_p.length_squared() - k2 * d_z * d_z;
    let b = o_p.dot(d_p) - k2 * o_z * d_z;
    let c = o_p.length_squared() - k2 * o_z * o_z;
    let mut best_t = solve_cone_side(a, b, c, o_z, d_z, height);

    if d_z.abs() > 1e-8 {
        let t = (height - o_z) / d_z;
        if t >= 0.0 && (o_p + d_p * t).length_squared() <= base_radius * base_radius {
            best_t = best_t.min(t);
        }
    }

    best_t.is_finite().then_some(best_t)
}

fn ray_quad(ray: &PickRay, origin: Vec3, u: Vec3, v: Vec3, min_c: f32, max_c: f32) -> Option<f32> {
    let normal = u.cross(v).normalize_or_zero();
    if normal.length_squared() < 1e-12 {
        return None;
    }
    let denom = ray.dir.dot(normal);
    if denom.abs() <= 1e-5 {
        return None;
    }
    let t = (origin - ray.origin).dot(normal) / denom;
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let rel = ray.point_at(t) - origin;
    let cu = rel.dot(u);
    let cv = rel.dot(v);
    if (min_c..=max_c).contains(&cu) && (min_c..=max_c).contains(&cv) {
        Some(t)
    } else {
        None
    }
}
