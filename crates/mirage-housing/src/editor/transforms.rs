use std::collections::HashSet;
use std::f32::consts::PI;

use glam::{Quat, Vec2, Vec3};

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

/// Grid snap for the placement preview: X/Z land on the grid, Y keeps the
/// hit surface (table top, shelf) or the chosen placement height, which a
/// full XYZ snap would round into or above the surface.
pub fn snap_ghost_position(pos: [f32; 3], step: Option<f32>) -> [f32; 3] {
    let snapped = snap_position(pos, step);
    [snapped[0], pos[1], snapped[2]]
}

/// Grid-snaps a drag of `raw` metres along the unit `axis`. The step is
/// measured so the reference point `origin` (the gizmo pivot) lands on the
/// grid along that axis; the result is the snapped offset, which callers
/// apply identically to every dragged object. Coordinates on the other axes
/// and the spacing between objects are left untouched.
pub fn snap_axis_offset(origin: Vec3, axis: Vec3, raw: f32, step: Option<f32>) -> f32 {
    let Some(s) = step.filter(|s| s.is_finite() && *s > 1e-6) else {
        return raw;
    };
    // World/cardinal axes align the gizmo origin onto the world grid; oblique
    // rotated local axes step in clean grid_step increments from the drag start.
    if axis.abs().max_element() >= 1.0 - 1e-4 {
        let base = origin.dot(axis);
        snap_scalar(base + raw, s) - base
    } else {
        snap_scalar(raw, s)
    }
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
            // Explicit deltas (typed in the inspector) are applied exactly;
            // grid snapping belongs to interactive drags only.
            let moved = Vec3::from_array(o.transform.pos) + rot * d;
            let mut next = o.transform;
            next.pos = moved.to_array();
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

/// Computes preview transforms for a multi-object transform drag or nudge using the active
/// coordinate space (`World` or object-`Local`) and rotation pivot (`SelectionCenter`, etc.).
pub fn compute_multi_transform_preview(
    initial: &[(ObjectId, Transform3D)],
    pivot: RotationPivot,
    space: CoordSpace,
    delta_pos: [f32; 3],
    delta_yaw_deg: f32,
) -> Vec<(ObjectId, Transform3D)> {
    let delta_rad = delta_yaw_deg.to_radians();
    let (sin_d, cos_d) = delta_rad.sin_cos();
    let pivot_xz = if pivot == RotationPivot::SelectionCenter && !initial.is_empty() {
        let mut sx = 0.0f32;
        let mut sz = 0.0f32;
        for (_, tf) in initial {
            sx += tf.pos[0];
            sz += tf.pos[2];
        }
        let n = initial.len() as f32;
        Some([sx / n, sz / n])
    } else {
        None
    };

    let d = Vec3::from_array(delta_pos);
    initial
        .iter()
        .map(|&(id, orig)| {
            let mut next = orig;
            let yaw_for_space = match space {
                CoordSpace::World => 0.0,
                CoordSpace::Local => orig.rotation_rad,
            };
            let rot = Quat::from_rotation_y(yaw_for_space);
            let shifted = Vec3::from_array(orig.pos) + rot * d;
            next.pos = shifted.to_array();
            if delta_rad.abs() > 1e-6 {
                next.rotation_rad = normalize_yaw(orig.rotation_rad + delta_rad);
                if let Some([px, pz]) = pivot_xz {
                    let dx = next.pos[0] - px;
                    let dz = next.pos[2] - pz;
                    next.pos[0] = px + dx * cos_d + dz * sin_d;
                    next.pos[2] = pz - dx * sin_d + dz * cos_d;
                }
            }
            (id, next)
        })
        .collect()
}

pub fn set_objects_axis(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    axis: Axis,
    value: f32,
) -> Vec<(ObjectId, Transform3D)> {
    if !value.is_finite() {
        return Vec::new();
    }
    collect_targets(doc, scope, ids)
        .into_iter()
        .map(|o| {
            let mut next = o.transform;
            set_axis_coord(&mut next.pos, axis, value);
            (o.id, next)
        })
        .collect()
}

pub fn set_objects_yaw(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    yaw_rad: f32,
) -> Vec<(ObjectId, Transform3D)> {
    if !yaw_rad.is_finite() {
        return Vec::new();
    }
    let normalized = normalize_yaw(yaw_rad);
    collect_targets(doc, scope, ids)
        .into_iter()
        .map(|o| {
            let mut next = o.transform;
            next.rotation_rad = normalized;
            (o.id, next)
        })
        .collect()
}

pub fn compute_multi_absolute_axis_preview(
    initial: &[(ObjectId, Transform3D)],
    axis: Axis,
    value: f32,
) -> Vec<(ObjectId, Transform3D)> {
    if !value.is_finite() {
        return initial.to_vec();
    }
    initial
        .iter()
        .map(|&(id, mut tf)| {
            set_axis_coord(&mut tf.pos, axis, value);
            (id, tf)
        })
        .collect()
}

pub fn compute_multi_absolute_yaw_preview(
    initial: &[(ObjectId, Transform3D)],
    yaw_rad: f32,
) -> Vec<(ObjectId, Transform3D)> {
    if !yaw_rad.is_finite() {
        return initial.to_vec();
    }
    let normalized = normalize_yaw(yaw_rad);
    initial
        .iter()
        .map(|&(id, mut tf)| {
            tf.rotation_rad = normalized;
            (id, tf)
        })
        .collect()
}

pub fn shared_axis_value(transforms: &[Transform3D], axis: Axis) -> (Option<f32>, f32) {
    let Some(first_tf) = transforms.first() else {
        return (None, 0.0);
    };
    let first = axis_coord(first_tf.pos, axis);
    let mut sum = 0.0f32;
    let mut same = true;
    for tf in transforms {
        let v = axis_coord(tf.pos, axis);
        sum += v;
        if (v - first).abs() > 1e-3 {
            same = false;
        }
    }
    let mean = sum / transforms.len() as f32;
    if same {
        (Some(first), first)
    } else {
        (None, mean)
    }
}

pub fn shared_yaw_deg(transforms: &[Transform3D]) -> (Option<f32>, f32) {
    let Some(first_tf) = transforms.first() else {
        return (None, 0.0);
    };
    let first_deg = normalize_yaw(first_tf.rotation_rad).to_degrees();
    let same = transforms.iter().all(|tf| {
        let deg = normalize_yaw(tf.rotation_rad).to_degrees();
        let diff = (deg - first_deg).rem_euclid(360.0);
        diff.min(360.0 - diff) <= 0.05
    });
    if same {
        (Some(first_deg), first_deg)
    } else {
        (None, first_deg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_no_assets_compute_multi_transform_preview_applies_space_and_pivot() {
        let obj1 = ObjectId(std::num::NonZeroU64::new(1).unwrap());
        let obj2 = ObjectId(std::num::NonZeroU64::new(2).unwrap());
        let initial = [
            (
                obj1,
                Transform3D {
                    pos: [2.0, 0.0, 0.0],
                    rotation_rad: PI * 0.5,
                },
            ),
            (
                obj2,
                Transform3D {
                    pos: [-2.0, 1.0, 0.0],
                    rotation_rad: 0.0,
                },
            ),
        ];

        // World translation + 90-deg CCW rotation around selection center (0, 0).
        let preview_world = compute_multi_transform_preview(
            &initial,
            RotationPivot::SelectionCenter,
            CoordSpace::World,
            [1.0, 0.5, 0.0],
            90.0,
        );
        assert_eq!(preview_world.len(), 2);
        // After +[1, 0.5, 0]: (3, 0.5, 0) and (-1, 1.5, 0); centroid before rot was (0, 0).
        // Around (0, 0) with sin_d=1, cos_d=0:
        //   next_x = dx*cos + dz*sin = 0, next_z = -dx*sin + dz*cos = -3 and +1
        assert!((preview_world[0].1.pos[0] - 0.0).abs() < 1e-4);
        assert!((preview_world[0].1.pos[1] - 0.5).abs() < 1e-4);
        assert!((preview_world[0].1.pos[2] - (-3.0)).abs() < 1e-4);
        assert!((preview_world[1].1.pos[0] - 0.0).abs() < 1e-4);
        assert!((preview_world[1].1.pos[2] - 1.0).abs() < 1e-4);

        // Local translation for obj1 (yaw = +90 deg) rotates +Z=(0,0,1) to +X=(1,0,0).
        let preview_local = compute_multi_transform_preview(
            &initial,
            RotationPivot::IndividualOrigins,
            CoordSpace::Local,
            [0.0, 0.0, 1.0],
            0.0,
        );
        assert!((preview_local[0].1.pos[0] - 3.0).abs() < 1e-4);
        assert!(preview_local[0].1.pos[2].abs() < 1e-4);
        assert!((preview_local[1].1.pos[0] - (-2.0)).abs() < 1e-4);
        assert!((preview_local[1].1.pos[2] - 1.0).abs() < 1e-4);
    }
}
