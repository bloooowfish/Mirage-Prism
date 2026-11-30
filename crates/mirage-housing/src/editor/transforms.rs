use std::collections::HashSet;
use std::f32::consts::PI;

use glam::{Vec2, Vec3};

use crate::editor::document::{PlacedObject, PresetDocument, Transform3D, normalize_yaw};
use crate::housing_scene::ids::{ObjectId, ZoneScope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoordSpace {
    #[default]
    World,
    Local,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RotationPivot {
    #[default]
    SelectionCenter,
    PrimaryObject,
    IndividualOrigins,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignMode {
    Min,
    Center,
    Max,
    Primary,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapSettings {
    pub grid_step: Option<f32>,
    pub angle_step_deg: Option<f32>,
    pub free_float: bool,
}

/// Remembers the user's most recent non-zero grid and angle snap intervals across shortcut toggles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapToggleMemory {
    last_grid_step: f32,
    last_angle_step_deg: f32,
}

impl Default for SnapToggleMemory {
    fn default() -> Self {
        Self {
            last_grid_step: 0.25,
            last_angle_step_deg: 15.0,
        }
    }
}

impl SnapToggleMemory {
    pub fn remember(&mut self, snap: SnapSettings) {
        if let Some(step) = snap.grid_step.filter(|s| s.is_finite() && *s > 1e-6) {
            self.last_grid_step = step;
        }
        if let Some(deg) = snap.angle_step_deg.filter(|d| d.is_finite() && *d > 1e-4) {
            self.last_angle_step_deg = deg;
        }
    }

    pub fn toggle_grid(&mut self, snap: &mut SnapSettings) {
        if let Some(step) = snap.grid_step.filter(|s| s.is_finite() && *s > 1e-6) {
            self.last_grid_step = step;
            snap.grid_step = None;
        } else {
            snap.grid_step = Some(self.last_grid_step);
        }
    }

    pub fn toggle_angle(&mut self, snap: &mut SnapSettings) {
        if let Some(deg) = snap.angle_step_deg.filter(|d| d.is_finite() && *d > 1e-4) {
            self.last_angle_step_deg = deg;
            snap.angle_step_deg = None;
        } else {
            snap.angle_step_deg = Some(self.last_angle_step_deg);
        }
    }
}

pub fn snap_scalar(v: f32, step: f32) -> f32 {
    if !v.is_finite() || !step.is_finite() || step <= 1e-6 {
        return v;
    }
    (v / step).round() * step
}

pub fn snap_position(pos: [f32; 3], step: Option<f32>) -> [f32; 3] {
    let Some(s) = step.filter(|s| s.is_finite() && *s > 1e-6) else {
        return pos;
    };
    [
        snap_scalar(pos[0], s),
        snap_scalar(pos[1], s),
        snap_scalar(pos[2], s),
    ]
}

pub fn snap_yaw(rad: f32, angle_step_deg: Option<f32>) -> f32 {
    let Some(deg) = angle_step_deg.filter(|d| d.is_finite() && *d > 1e-4) else {
        return normalize_yaw(rad);
    };
    let step_rad = deg.to_radians();
    normalize_yaw(snap_scalar(rad, step_rad))
}

fn axis_coord(pos: [f32; 3], axis: Axis) -> f32 {
    match axis {
        Axis::X => pos[0],
        Axis::Y => pos[1],
        Axis::Z => pos[2],
    }
}

fn set_axis_coord(pos: &mut [f32; 3], axis: Axis, v: f32) {
    match axis {
        Axis::X => pos[0] = v,
        Axis::Y => pos[1] = v,
        Axis::Z => pos[2] = v,
    }
}

fn collect_targets<'a>(
    doc: &'a PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
) -> Vec<&'a PlacedObject> {
    let set: HashSet<ObjectId> = ids.iter().copied().collect();
    doc.scope_objects(scope)
        .iter()
        .filter(|o| set.contains(&o.id) && !o.locked)
        .collect()
}

pub fn selection_centroid(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
) -> Option<[f32; 3]> {
    let targets = collect_targets(doc, scope, ids);
    if targets.is_empty() {
        return None;
    }
    let mut sum = Vec3::ZERO;
    for o in &targets {
        sum += Vec3::from_array(o.transform.pos);
    }
    Some((sum / targets.len() as f32).to_array())
}

pub fn translate_objects(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    delta_world: [f32; 3],
    space: CoordSpace,
    primary_id: Option<ObjectId>,
    snap: SnapSettings,
) -> Vec<(ObjectId, Transform3D)> {
    let targets = collect_targets(doc, scope, ids);
    if targets.is_empty() {
        return Vec::new();
    }
    let primary_yaw = primary_id
        .and_then(|pid| targets.iter().find(|o| o.id == pid))
        .map(|o| o.transform.rotation_rad)
        .unwrap_or(0.0);

    let d = Vec3::from_array(delta_world);
    targets
        .into_iter()
        .map(|o| {
            let yaw = match space {
                CoordSpace::World => 0.0,
                CoordSpace::Local => {
                    if primary_id.is_some() {
                        primary_yaw
                    } else {
                        o.transform.rotation_rad
                    }
                }
            };
            let rot = glam::Quat::from_rotation_y(yaw);
            let moved = Vec3::from_array(o.transform.pos) + rot * d;
            let mut next = o.transform;
            next.pos = snap_position(moved.to_array(), snap.grid_step);
            (o.id, next)
        })
        .collect()
}

pub fn rotate_objects(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    delta_rad: f32,
    pivot_mode: RotationPivot,
    primary_id: Option<ObjectId>,
    snap: SnapSettings,
) -> Vec<(ObjectId, Transform3D)> {
    let targets = collect_targets(doc, scope, ids);
    if targets.is_empty() {
        return Vec::new();
    }
    let pivot_xz = match pivot_mode {
        RotationPivot::SelectionCenter => {
            let mut sum = Vec2::ZERO;
            for o in &targets {
                sum += Vec2::new(o.transform.pos[0], o.transform.pos[2]);
            }
            Some(sum / targets.len() as f32)
        }
        RotationPivot::PrimaryObject => primary_id
            .and_then(|pid| targets.iter().find(|o| o.id == pid))
            .map(|o| Vec2::new(o.transform.pos[0], o.transform.pos[2])),
        RotationPivot::IndividualOrigins => None,
    };

    let (sin_d, cos_d) = delta_rad.sin_cos();
    targets
        .into_iter()
        .map(|o| {
            let mut next = o.transform;
            next.rotation_rad = snap_yaw(next.rotation_rad + delta_rad, snap.angle_step_deg);
            if let Some(piv) = pivot_xz {
                let dx = o.transform.pos[0] - piv.x;
                let dz = o.transform.pos[2] - piv.y;
                // Right-handed +Y rotation: x' = x*cos + z*sin, z' = -x*sin + z*cos
                next.pos[0] = piv.x + dx * cos_d + dz * sin_d;
                next.pos[2] = piv.y - dx * sin_d + dz * cos_d;
                next.pos = snap_position(next.pos, snap.grid_step);
            }
            (o.id, next)
        })
        .collect()
}

pub fn align_objects(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    axis: Axis,
    mode: AlignMode,
    primary_id: Option<ObjectId>,
) -> Vec<(ObjectId, Transform3D)> {
    let targets = collect_targets(doc, scope, ids);
    if targets.len() < 2 {
        return Vec::new();
    }
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for o in &targets {
        let v = axis_coord(o.transform.pos, axis);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let target_val = match mode {
        AlignMode::Min => min_v,
        AlignMode::Max => max_v,
        AlignMode::Center => 0.5 * (min_v + max_v),
        AlignMode::Primary => primary_id
            .and_then(|pid| targets.iter().find(|o| o.id == pid))
            .map(|o| axis_coord(o.transform.pos, axis))
            .unwrap_or(0.5 * (min_v + max_v)),
    };
    targets
        .into_iter()
        .map(|o| {
            let mut next = o.transform;
            set_axis_coord(&mut next.pos, axis, target_val);
            (o.id, next)
        })
        .collect()
}

pub fn distribute_objects(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    axis: Axis,
) -> Vec<(ObjectId, Transform3D)> {
    let mut targets = collect_targets(doc, scope, ids);
    if targets.len() < 3 {
        return Vec::new();
    }
    targets.sort_by(|a, b| {
        axis_coord(a.transform.pos, axis)
            .total_cmp(&axis_coord(b.transform.pos, axis))
            .then_with(|| a.id.cmp(&b.id))
    });
    let first = axis_coord(targets[0].transform.pos, axis);
    let last = axis_coord(targets[targets.len() - 1].transform.pos, axis);
    let span = last - first;
    let count = targets.len() - 1;
    targets
        .into_iter()
        .enumerate()
        .map(|(idx, o)| {
            let mut next = o.transform;
            let val = first + span * (idx as f32 / count as f32);
            set_axis_coord(&mut next.pos, axis, val);
            (o.id, next)
        })
        .collect()
}

/// Mirrors objects across the X=pivot or Z=pivot plane (Y-axis mirror unsupported since yaw only rotates around +Y).
pub fn mirror_objects(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    axis: Axis,
    mirror_rotation: bool,
) -> Vec<(ObjectId, Transform3D)> {
    let targets = collect_targets(doc, scope, ids);
    if targets.is_empty() {
        return Vec::new();
    }
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for o in &targets {
        let v = axis_coord(o.transform.pos, axis);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let pivot = 0.5 * (min_v + max_v);
    targets
        .into_iter()
        .map(|o| {
            let mut next = o.transform;
            let cur = axis_coord(next.pos, axis);
            set_axis_coord(&mut next.pos, axis, 2.0 * pivot - cur);
            if mirror_rotation {
                next.rotation_rad = match axis {
                    Axis::X => normalize_yaw(-next.rotation_rad),
                    Axis::Z => normalize_yaw(PI - next.rotation_rad),
                    Axis::Y => next.rotation_rad,
                };
            }
            (o.id, next)
        })
        .collect()
}

pub const WALL_AUTO_ATTACH_MAX_DIST: f32 = 0.45;

/// Casts horizontal wall probe rays around `pos` (in both object-local cardinals and world
/// cardinals) and, when a near-vertical wall (`|normal.y| < 0.25`) is within `max_dist`,
/// returns the flush wall-aligned transform facing away from the wall.
pub fn compute_nearby_wall_snap(
    pos: Vec3,
    current_yaw: f32,
    max_dist: f32,
    mut probe_hit: impl FnMut(Vec3, Vec3) -> Option<(Vec3, Vec3, f32)>,
) -> Option<Transform3D> {
    if !pos.is_finite() || !current_yaw.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let (sin_y, cos_y) = current_yaw.sin_cos();
    let local_fwd = Vec3::new(sin_y, 0.0, cos_y);
    let local_right = Vec3::new(cos_y, 0.0, -sin_y);
    let dirs = [
        -local_fwd,
        local_fwd,
        local_right,
        -local_right,
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Z,
        Vec3::NEG_Z,
    ];
    let origin = Vec3::new(pos.x, pos.y + 0.15, pos.z);
    // If already flush on a front-facing wall directly behind the item, leave it untouched.
    if let Some((_, normal, dist)) = probe_hit(origin, -local_fwd)
        && normal.is_finite()
        && dist <= 0.025
        && normal.y.abs() < 0.25
    {
        let n_xz = Vec2::new(normal.x, normal.z).normalize_or_zero();
        if n_xz.dot(Vec2::new(local_fwd.x, local_fwd.z)) > 0.985 {
            return None;
        }
    }

    let mut best: Option<(f32, Vec3, Vec2)> = None;

    for dir in dirs {
        let Some((hit_point, normal, dist)) = probe_hit(origin, dir) else {
            continue;
        };
        if !hit_point.is_finite()
            || !normal.is_finite()
            || dist > max_dist
            || normal.y.abs() >= 0.25
        {
            continue;
        }
        let n_xz = Vec2::new(normal.x, normal.z).normalize_or_zero();
        if n_xz.length_squared() < 1e-6 {
            continue;
        }
        // Only snap to front-facing surfaces whose normal points back toward the ray origin.
        if n_xz.dot(Vec2::new(-dir.x, -dir.z)) <= 0.1 {
            continue;
        }
        if best.is_none_or(|(best_dist, _, _)| dist < best_dist) {
            best = Some((dist, hit_point, n_xz));
        }
    }

    let (_, hit_point, n_xz) = best?;
    let snapped_pos = [
        hit_point.x + n_xz.x * 0.005,
        pos.y,
        hit_point.z + n_xz.y * 0.005,
    ];
    let snapped_yaw = normalize_yaw(n_xz.x.atan2(n_xz.y));
    let moved = Vec2::new(snapped_pos[0] - pos.x, snapped_pos[2] - pos.z).length() > 0.004;
    let dyaw = (snapped_yaw - normalize_yaw(current_yaw) + PI).rem_euclid(2.0 * PI) - PI;
    let rotated = dyaw.abs() > 0.01;
    (moved || rotated).then_some(Transform3D {
        pos: snapped_pos,
        rotation_rad: snapped_yaw,
    })
}
