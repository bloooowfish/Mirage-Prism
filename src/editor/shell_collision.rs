use glam::Vec3;

use super::placement_bounds::{INTERIOR_SPHERE_RADIUS, PlacementBounds, clamp_to_interior_sphere};
use crate::catalog::types::PlacementCategory;
use crate::editor::document::Transform3D;
use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::scene::collision::ShellCollisionData;

/// Fallback horizontal collision radius when an item's local bounds are unavailable.
pub const DEFAULT_ITEM_COLLISION_RADIUS: f32 = 0.25;
const MIN_ITEM_COLLISION_RADIUS: f32 = 0.08;
const MAX_ITEM_COLLISION_RADIUS: f32 = 2.50;

#[derive(Clone, Copy, Debug)]
pub struct ShellCollisionCheckInput {
    pub pos: Vec3,
    pub yaw_rad: f32,
    pub scope: ZoneScope,
    pub size: HouseSize,
    #[expect(
        dead_code,
        reason = "Retained in public check input while retail server checks evaluate pivot bounds only."
    )]
    pub category: PlacementCategory,
    #[expect(
        dead_code,
        reason = "Retained in public check input while retail server checks evaluate pivot bounds only."
    )]
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellCollisionReason {
    InvalidTransform,
    OutOfBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellCollisionStatus {
    Ok,
    Colliding(ShellCollisionReason),
}

impl ShellCollisionStatus {
    pub fn is_colliding(self) -> bool {
        matches!(self, Self::Colliding(_))
    }
}

/// Preserve a design's relative layout by shifting all members rigidly across up to 4 shell-snap passes.
/// Returns `None` if any colliding member cannot snap or no shared rigid shift keeps every member clear.
pub(crate) fn plan_design_shell_snap(
    inputs: &[ShellCollisionCheckInput],
    shell: &ShellCollisionData,
    anchor: Vec3,
) -> Option<Vec<Transform3D>> {
    let mut total_delta = Vec3::ZERO;
    for _ in 0..4 {
        let mut step_delta = Vec3::ZERO;
        let mut any_colliding = false;
        for &input in inputs {
            let candidate = ShellCollisionCheckInput {
                pos: input.pos + total_delta,
                ..input
            };
            if !check_shell_fixture_collision(candidate, shell).is_colliding() {
                continue;
            }
            any_colliding = true;
            let verified = resolve_forced_shell_snap(candidate, shell, Some(anchor))?;
            let delta = Vec3::from_array(verified.pos) - candidate.pos;
            if delta.length_squared() > step_delta.length_squared() {
                step_delta = delta;
            }
        }
        if !any_colliding {
            return Some(shifted_design_transforms(inputs, total_delta));
        }
        if step_delta == Vec3::ZERO {
            return None;
        }
        total_delta += step_delta;
    }
    let all_clear = inputs.iter().all(|&input| {
        let candidate = ShellCollisionCheckInput {
            pos: input.pos + total_delta,
            ..input
        };
        !check_shell_fixture_collision(candidate, shell).is_colliding()
    });
    all_clear.then(|| shifted_design_transforms(inputs, total_delta))
}

fn shifted_design_transforms(inputs: &[ShellCollisionCheckInput], delta: Vec3) -> Vec<Transform3D> {
    inputs
        .iter()
        .map(|&input| Transform3D {
            pos: (input.pos + delta).to_array(),
            rotation_rad: input.yaw_rad,
        })
        .collect()
}

/// Retail `ffxiv_dx11.exe` `sub_14072F530` collision radius: `fminf(half_x, half_z)`.
pub fn compute_item_collision_radius(bounds_min: Vec3, bounds_max: Vec3) -> f32 {
    if !bounds_min.is_finite()
        || !bounds_max.is_finite()
        || bounds_max.x < bounds_min.x
        || bounds_max.z < bounds_min.z
    {
        return DEFAULT_ITEM_COLLISION_RADIUS;
    }
    let half_x = 0.5 * (bounds_max.x - bounds_min.x);
    let half_z = 0.5 * (bounds_max.z - bounds_min.z);
    if half_x <= 1e-4 && half_z <= 1e-4 {
        return DEFAULT_ITEM_COLLISION_RADIUS;
    }
    half_x
        .min(half_z)
        .clamp(MIN_ITEM_COLLISION_RADIUS, MAX_ITEM_COLLISION_RADIUS)
}

/// Evaluates whether placing or moving an item at `input` violates retail 7.58 server limits.
///
/// - `ZoneScope::Exterior`: `planmap.lgb` `MapRange` OBB and vertical `|y| <= 7.0`.
/// - `ZoneScope::Interior`: origin-centered 3D sphere `||pos||_2 <= 50.0`.
///
/// Neither scope blocks on shell/fixture `.pcb` obstacle geometry (allowing void building and
/// free overlapping).
pub fn check_shell_fixture_collision(
    input: ShellCollisionCheckInput,
    shell: &ShellCollisionData,
) -> ShellCollisionStatus {
    if !input.pos.is_finite() || !input.yaw_rad.is_finite() {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::InvalidTransform);
    }
    let bounds = PlacementBounds::resolve(input.scope, input.size, Some(shell));
    if !bounds.contains(input.pos) {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds);
    }
    ShellCollisionStatus::Ok
}

fn resolve_interior_server_snap(input: ShellCollisionCheckInput) -> Option<Transform3D> {
    let snapped = clamp_to_interior_sphere(input.pos);
    (snapped.is_finite()
        && snapped.length_squared() <= INTERIOR_SPHERE_RADIUS * INTERIOR_SPHERE_RADIUS)
        .then_some(Transform3D {
            pos: snapped.to_array(),
            rotation_rad: input.yaw_rad,
        })
}

fn resolve_exterior_server_snap(
    input: ShellCollisionCheckInput,
    shell: &ShellCollisionData,
    anchor_hint: Option<Vec3>,
) -> Option<Transform3D> {
    let bounds = PlacementBounds::resolve(ZoneScope::Exterior, input.size, Some(shell));
    let y_clamped = Vec3::new(
        input.pos.x,
        input.pos.y.clamp(bounds.extents.0.y, bounds.extents.1.y),
        input.pos.z,
    );
    let snapped = if !shell.plot_ranges.is_empty() {
        shell
            .plot_ranges
            .iter()
            .map(|range| clamp_pos_to_bounds(range.clamp_point(y_clamped), bounds.extents))
            .filter(|cand| cand.is_finite() && bounds.contains(*cand))
            .min_by(|a, b| {
                a.distance_squared(input.pos)
                    .total_cmp(&b.distance_squared(input.pos))
            })
    } else {
        let cand = clamp_pos_to_bounds(y_clamped, bounds.extents);
        (cand.is_finite() && bounds.contains(cand)).then_some(cand)
    }
    .or_else(|| anchor_hint.filter(|a| a.is_finite() && bounds.contains(*a)))?;
    Some(Transform3D {
        pos: snapped.to_array(),
        rotation_rad: input.yaw_rad,
    })
}

fn clamp_pos_to_bounds(pos: Vec3, (bmin, bmax): (Vec3, Vec3)) -> Vec3 {
    Vec3::new(
        pos.x.clamp(bmin.x, bmax.x),
        pos.y.clamp(bmin.y, bmax.y),
        pos.z.clamp(bmin.z, bmax.z),
    )
}

/// Clamps an out-of-bounds transform to the nearest valid server placement boundary.
pub fn resolve_forced_shell_snap(
    input: ShellCollisionCheckInput,
    shell: &ShellCollisionData,
    anchor_hint: Option<Vec3>,
) -> Option<Transform3D> {
    let sanitized_yaw = if input.yaw_rad.is_finite() {
        input.yaw_rad
    } else {
        0.0
    };
    let clean_in = ShellCollisionCheckInput {
        yaw_rad: sanitized_yaw,
        ..input
    };
    if !clean_in.pos.is_finite() {
        let fallback = anchor_hint.filter(|a| a.is_finite()).unwrap_or(Vec3::ZERO);
        return resolve_forced_shell_snap(
            ShellCollisionCheckInput {
                pos: fallback,
                ..clean_in
            },
            shell,
            None,
        );
    }
    if check_shell_fixture_collision(clean_in, shell) == ShellCollisionStatus::Ok {
        return Some(Transform3D {
            pos: clean_in.pos.to_array(),
            rotation_rad: sanitized_yaw,
        });
    }
    match clean_in.scope {
        ZoneScope::Exterior => resolve_exterior_server_snap(clean_in, shell, anchor_hint),
        ZoneScope::Interior => resolve_interior_server_snap(clean_in),
    }
}
