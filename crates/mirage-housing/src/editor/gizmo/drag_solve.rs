use glam::Vec3;

use crate::editor::document::{Transform3D, normalize_yaw};
use crate::editor::modes::GizmoHandle;
use crate::editor::picking::PickRay;
use crate::editor::transforms::{SnapSettings, snap_axis_offset, snap_yaw};
use crate::housing_scene::ids::ObjectId;

use super::{GizmoBasis, solve_axis_drag, solve_plane_drag, solve_yaw_drag};

pub struct GizmoDragInput<'a> {
    pub basis: &'a GizmoBasis,
    pub initial_transforms: &'a [(ObjectId, Transform3D)],
    pub anchor_scalar: f32,
    pub anchor_plane_pt: Vec3,
    pub anchor_yaw_vec: Vec3,
}

pub struct GizmoDragSolution {
    pub entries: Vec<(ObjectId, Transform3D)>,
    pub yaw_delta: Option<f32>,
    pub pos_delta: Option<[f32; 3]>,
}

pub fn axis_dir_for_handle(basis: &GizmoBasis, handle: GizmoHandle) -> Option<Vec3> {
    match handle {
        GizmoHandle::AxisX => Some(basis.axes[0]),
        GizmoHandle::AxisY => Some(basis.axes[1]),
        GizmoHandle::AxisZ => Some(basis.axes[2]),
        _ => None,
    }
}

/// The two basis axes spanning a plane handle (the axes other than its normal).
fn plane_axes_for_handle(basis: &GizmoBasis, handle: GizmoHandle) -> Option<[Vec3; 2]> {
    match handle {
        GizmoHandle::PlaneXY => Some([basis.axes[0], basis.axes[1]]),
        GizmoHandle::PlaneXZ => Some([basis.axes[0], basis.axes[2]]),
        GizmoHandle::PlaneYZ => Some([basis.axes[1], basis.axes[2]]),
        _ => None,
    }
}

fn translate_all(
    input: &GizmoDragInput<'_>,
    delta: Vec3,
) -> (Vec<(ObjectId, Transform3D)>, Option<[f32; 3]>) {
    let entries: Vec<(ObjectId, Transform3D)> = input
        .initial_transforms
        .iter()
        .map(|&(id, tf)| {
            let mut next = tf;
            next.pos = (Vec3::from_array(tf.pos) + delta).to_array();
            (id, next)
        })
        .collect();
    let pos_delta = basis_pos_delta(input, &entries);
    (entries, pos_delta)
}

pub fn plane_normal_for_handle(basis: &GizmoBasis, handle: GizmoHandle) -> Option<Vec3> {
    match handle {
        GizmoHandle::PlaneXY => Some(basis.axes[2]),
        GizmoHandle::PlaneXZ => Some(basis.axes[1]),
        GizmoHandle::PlaneYZ => Some(basis.axes[0]),
        _ => None,
    }
}

fn basis_pos_delta(
    input: &GizmoDragInput<'_>,
    entries: &[(ObjectId, Transform3D)],
) -> Option<[f32; 3]> {
    let ((_, next), (_, init)) = entries.first().zip(input.initial_transforms.first())?;
    let d = Vec3::from_array(next.pos) - Vec3::from_array(init.pos);
    Some([
        d.dot(input.basis.axes[0]),
        d.dot(input.basis.axes[1]),
        d.dot(input.basis.axes[2]),
    ])
}

pub fn solve_gizmo_drag_entries(
    input: &GizmoDragInput<'_>,
    handle: GizmoHandle,
    ray: &PickRay,
    snap: SnapSettings,
) -> Option<GizmoDragSolution> {
    if let Some(axis_dir) = axis_dir_for_handle(input.basis, handle) {
        let cur_s = solve_axis_drag(ray, input.basis.origin, axis_dir)?;
        let offset = snap_axis_offset(
            input.basis.origin,
            axis_dir,
            cur_s - input.anchor_scalar,
            snap.grid_step,
        );
        let (entries, pos_delta) = translate_all(input, axis_dir * offset);
        return Some(GizmoDragSolution {
            entries,
            yaw_delta: None,
            pos_delta,
        });
    }
    if let Some(normal) = plane_normal_for_handle(input.basis, handle) {
        let cur_pt = solve_plane_drag(ray, input.basis.origin, normal)?;
        let raw = cur_pt - input.anchor_plane_pt;
        let delta = plane_axes_for_handle(input.basis, handle)?
            .iter()
            .map(|&axis| {
                axis * snap_axis_offset(input.basis.origin, axis, raw.dot(axis), snap.grid_step)
            })
            .sum::<Vec3>();
        let (entries, pos_delta) = translate_all(input, delta);
        return Some(GizmoDragSolution {
            entries,
            yaw_delta: None,
            pos_delta,
        });
    }
    let raw_delta = solve_yaw_drag(ray, input.basis.origin, input.anchor_yaw_vec)?;
    let snapped_delta = snap_yaw(raw_delta, snap.angle_step_deg);
    let (sin_d, cos_d) = snapped_delta.sin_cos();
    let piv_x = input.basis.origin.x;
    let piv_z = input.basis.origin.z;
    let multi = input.initial_transforms.len() > 1;
    let entries = input
        .initial_transforms
        .iter()
        .map(|&(id, tf)| {
            let mut next = tf;
            next.rotation_rad = normalize_yaw(tf.rotation_rad + snapped_delta);
            if multi {
                let dx = tf.pos[0] - piv_x;
                let dz = tf.pos[2] - piv_z;
                next.pos[0] = piv_x + dx * cos_d + dz * sin_d;
                next.pos[2] = piv_z - dx * sin_d + dz * cos_d;
            }
            (id, next)
        })
        .collect();
    Some(GizmoDragSolution {
        entries,
        yaw_delta: Some(snapped_delta),
        pos_delta: None,
    })
}
