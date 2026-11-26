use glam::{Vec2, Vec3};

use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_WALL};
use crate::catalog::types::PlacementCategory;
use crate::editor::document::Transform3D;
use crate::scene::collision::ShellCollisionData;
use crate::scene::ids::{HouseSize, ZoneScope};

/// Fallback horizontal collision radius when an item's local bounds are unavailable.
pub const DEFAULT_ITEM_COLLISION_RADIUS: f32 = 0.25;
const MIN_ITEM_COLLISION_RADIUS: f32 = 0.08;
const MAX_ITEM_COLLISION_RADIUS: f32 = 2.50;
const RETAIL_CROSS_RAY_HEIGHT_Y: f32 = 0.20;
const DOWN_RAY_OFFSET_Y: f32 = 0.05;
const DOWN_RAY_MAX_DIST: f32 = 24.0;
const INSIDE_RAY_MAX_DIST: f32 = 24.0;
const EXTERIOR_MAX_ABS_Y: f32 = 7.0;
const FLOOR_SINK_TOL_Y: f32 = 0.05;
const BOUNDS_TOL_XZ: f32 = 0.05;
const BOUNDS_TOL_Y: f32 = 0.05;
const SNAP_CLEARANCE_MARGIN: f32 = 0.03;
const WALL_ATTACH_OFFSET: f32 = 0.02;
const WALL_SEARCH_MAX_DIST: f32 = 4.0;
const DEPENETRATE_MAX_ITERS: usize = 8;

const OCT_DIRS: [Vec3; 8] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Z,
    Vec3::NEG_Z,
    Vec3::new(0.707_106_77, 0.0, 0.707_106_77),
    Vec3::new(-0.707_106_77, 0.0, 0.707_106_77),
    Vec3::new(0.707_106_77, 0.0, -0.707_106_77),
    Vec3::new(-0.707_106_77, 0.0, -0.707_106_77),
];

const CARDINALS: [Vec3; 4] = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];

#[derive(Clone, Copy, Debug)]
pub struct ShellCollisionCheckInput {
    pub pos: Vec3,
    pub yaw_rad: f32,
    pub scope: ZoneScope,
    pub size: HouseSize,
    pub category: PlacementCategory,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellCollisionReason {
    InvalidTransform,
    OutOfBounds,
    WallOrObstacleOverlap,
    InsideSolidVolume,
    CeilingOrVoidOverlap,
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

fn clamp_radius(r: f32) -> f32 {
    if r.is_finite() {
        r.clamp(MIN_ITEM_COLLISION_RADIUS, MAX_ITEM_COLLISION_RADIUS)
    } else {
        DEFAULT_ITEM_COLLISION_RADIUS
    }
}

pub fn resolve_shell_bounds(
    scope: ZoneScope,
    size: HouseSize,
    shell: &ShellCollisionData,
) -> (Vec3, Vec3) {
    match scope {
        ZoneScope::Interior => {
            if shell.has_placeable_bounds {
                let tol = Vec3::new(BOUNDS_TOL_XZ, BOUNDS_TOL_Y, BOUNDS_TOL_XZ);
                return (
                    shell.placeable_bounds_min - tol,
                    shell.placeable_bounds_max + tol,
                );
            }
            let (bmin, bmax) = match size {
                HouseSize::Apartment | HouseSize::FcRoom => {
                    (Vec3::new(-6.5, -1.0, -8.5), Vec3::new(6.5, 6.5, 8.5))
                }
                HouseSize::Small => (Vec3::new(-10.0, -7.5, -10.0), Vec3::new(10.0, 6.5, 14.5)),
                HouseSize::Medium => (Vec3::new(-14.5, -8.5, -10.0), Vec3::new(14.5, 12.5, 10.0)),
                HouseSize::Large => (Vec3::new(-22.0, -9.5, -18.0), Vec3::new(22.0, 14.5, 16.0)),
            };
            let tol = Vec3::new(BOUNDS_TOL_XZ, BOUNDS_TOL_Y, BOUNDS_TOL_XZ);
            (bmin - tol, bmax + tol)
        }
        ZoneScope::Exterior => {
            if let Some((rmin, rmax)) = shell.plot_range_bounds() {
                return (
                    Vec3::new(rmin.x, -EXTERIOR_MAX_ABS_Y, rmin.z),
                    Vec3::new(rmax.x, EXTERIOR_MAX_ABS_Y, rmax.z),
                );
            }
            if shell.has_placeable_bounds {
                return (
                    Vec3::new(
                        shell.placeable_bounds_min.x - BOUNDS_TOL_XZ,
                        -EXTERIOR_MAX_ABS_Y,
                        shell.placeable_bounds_min.z - BOUNDS_TOL_XZ,
                    ),
                    Vec3::new(
                        shell.placeable_bounds_max.x + BOUNDS_TOL_XZ,
                        EXTERIOR_MAX_ABS_Y,
                        shell.placeable_bounds_max.z + BOUNDS_TOL_XZ,
                    ),
                );
            }
            let (half_x, half_z) = match size {
                HouseSize::Small => (12.0, 12.0),
                HouseSize::Medium => (16.0, 16.0),
                HouseSize::Large => (20.0, 24.0),
                HouseSize::Apartment | HouseSize::FcRoom => (0.0, 0.0),
            };
            (
                Vec3::new(-half_x, -EXTERIOR_MAX_ABS_Y, -half_z),
                Vec3::new(half_x, EXTERIOR_MAX_ABS_Y, half_z),
            )
        }
    }
}

fn in_bounds(pos: Vec3, (bmin, bmax): (Vec3, Vec3)) -> bool {
    pos.x >= bmin.x
        && pos.x <= bmax.x
        && pos.y >= bmin.y
        && pos.y <= bmax.y
        && pos.z >= bmin.z
        && pos.z <= bmax.z
}

fn check_floor_and_ceiling_support(
    pos: Vec3,
    scope: ZoneScope,
    shell: &ShellCollisionData,
) -> Option<ShellCollisionReason> {
    let origin = Vec3::new(pos.x, pos.y + DOWN_RAY_OFFSET_Y, pos.z);
    let floor_hit = shell.raycast_down(origin, DOWN_RAY_MAX_DIST, PCB_MAT_FLOOR);
    if let Some((any_hit, is_ceiling)) = shell.raycast_any_down(origin, DOWN_RAY_MAX_DIST) {
        let floor_above_hit = floor_hit.is_some_and(|fh| fh.point.y >= any_hit.point.y - 1e-3);
        if is_ceiling && !floor_above_hit {
            return Some(ShellCollisionReason::CeilingOrVoidOverlap);
        }
        if scope == ZoneScope::Exterior
            && (any_hit.material & PCB_MAT_FLOOR) == 0
            && (any_hit.material & (PCB_MAT_OBSTACLE | PCB_MAT_WALL)) != 0
            && !floor_above_hit
        {
            return Some(ShellCollisionReason::WallOrObstacleOverlap);
        }
    }

    let Some(hit) = floor_hit else {
        if scope == ZoneScope::Interior
            || shell
                .triangles
                .iter()
                .any(|t| (t.material & PCB_MAT_FLOOR) != 0)
        {
            return Some(ShellCollisionReason::OutOfBounds);
        }
        return None;
    };
    if pos.y < hit.point.y - FLOOR_SINK_TOL_Y {
        return Some(ShellCollisionReason::WallOrObstacleOverlap);
    }
    None
}

fn check_wall_mounted_collision(
    pos: Vec3,
    yaw_rad: f32,
    radius: f32,
    scope: ZoneScope,
    shell: &ShellCollisionData,
) -> ShellCollisionStatus {
    let (sin_y, cos_y) = yaw_rad.sin_cos();
    let front = Vec3::new(sin_y, 0.0, cos_y);
    let right = Vec3::new(cos_y, 0.0, -sin_y);

    let front_probe = Vec3::new(pos.x + front.x * 0.15, pos.y, pos.z + front.z * 0.15);
    if let Some(reason) = check_floor_and_ceiling_support(front_probe, scope, shell) {
        return ShellCollisionStatus::Colliding(reason);
    }

    // Reject if the item's front faces the back of an enclosing wall mesh.
    let back_probe = Vec3::new(pos.x, pos.y + RETAIL_CROSS_RAY_HEIGHT_Y, pos.z);
    if let Some(hit) = shell.raycast_blocking(back_probe, front, 0.15)
        && !hit.front_face
    {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap);
    }

    let r_lat = clamp_radius(radius).min(0.25);
    let lat_origin = Vec3::new(
        pos.x + front.x * 0.08,
        pos.y + RETAIL_CROSS_RAY_HEIGHT_Y,
        pos.z + front.z * 0.08,
    );
    for side in [right, -right] {
        if let Some(hit) = shell.raycast_blocking(lat_origin, side, r_lat)
            && hit.hit.normal.dot(front).abs() < 0.7
        {
            return ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap);
        }
    }

    ShellCollisionStatus::Ok
}

fn dist_xz(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

fn has_blocking_cross_overlap(pos: Vec3, radius: f32, shell: &ShellCollisionData) -> bool {
    let r = clamp_radius(radius);
    let y = pos.y + RETAIL_CROSS_RAY_HEIGHT_Y;
    for dir in CARDINALS {
        let origin = Vec3::new(pos.x - dir.x * r, y, pos.z - dir.z * r);
        if let Some(hit) = shell.raycast_blocking(origin, dir, 2.0 * r)
            && dist_xz(pos, hit.hit.point) < r - 1e-3
        {
            return true;
        }
    }
    false
}

fn is_inside_solid_volume(pos: Vec3, shell: &ShellCollisionData) -> bool {
    let origin = Vec3::new(pos.x, pos.y + RETAIL_CROSS_RAY_HEIGHT_Y, pos.z);
    let mut back_hits = 0u32;
    for dir in CARDINALS {
        if let Some(hit) = shell.raycast_blocking(origin, dir, INSIDE_RAY_MAX_DIST)
            && !hit.front_face
        {
            back_hits += 1;
        }
    }
    back_hits >= 3
}

/// Evaluates whether placing or moving an item at `input` collides with shell/fixture geometry.
/// Matches retail `ffxiv_dx11.exe` `sub_140730E10` + `sub_140731130` Layer-1 cross checks
/// and adds retail `.pcb` enclosure / inter-floor void checks.
pub fn check_shell_fixture_collision(
    input: ShellCollisionCheckInput,
    shell: &ShellCollisionData,
) -> ShellCollisionStatus {
    if !input.pos.is_finite() || !input.yaw_rad.is_finite() {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::InvalidTransform);
    }
    let bounds = resolve_shell_bounds(input.scope, input.size, shell);
    if !in_bounds(input.pos, bounds) {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds);
    }
    if input.scope == ZoneScope::Exterior
        && !shell.plot_ranges.is_empty()
        && !shell.contains_in_plot_range(input.pos)
    {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds);
    }
    if shell.is_empty() {
        return ShellCollisionStatus::Ok;
    }
    if input.category == PlacementCategory::WallMounted {
        return check_wall_mounted_collision(
            input.pos,
            input.yaw_rad,
            input.radius,
            input.scope,
            shell,
        );
    }
    if let Some(reason) = check_floor_and_ceiling_support(input.pos, input.scope, shell) {
        return ShellCollisionStatus::Colliding(reason);
    }
    if has_blocking_cross_overlap(input.pos, input.radius, shell) {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap);
    }
    if is_inside_solid_volume(input.pos, shell) {
        return ShellCollisionStatus::Colliding(ShellCollisionReason::InsideSolidVolume);
    }
    ShellCollisionStatus::Ok
}

fn clamp_pos_to_bounds(pos: Vec3, (bmin, bmax): (Vec3, Vec3), margin_xz: f32) -> Vec3 {
    let lo_x = (bmin.x + margin_xz).min(0.5 * (bmin.x + bmax.x));
    let hi_x = (bmax.x - margin_xz).max(0.5 * (bmin.x + bmax.x));
    let lo_z = (bmin.z + margin_xz).min(0.5 * (bmin.z + bmax.z));
    let hi_z = (bmax.z - margin_xz).max(0.5 * (bmin.z + bmax.z));
    Vec3::new(
        pos.x.clamp(lo_x, hi_x),
        pos.y.clamp(bmin.y, bmax.y),
        pos.z.clamp(lo_z, hi_z),
    )
}

fn find_floor_y_levels(
    x: f32,
    bounds: (Vec3, Vec3),
    z: f32,
    shell: &ShellCollisionData,
) -> Vec<f32> {
    let mut levels = Vec::new();
    let mut y = bounds.1.y;
    for _ in 0..8 {
        let Some(hit) =
            shell.raycast_down(Vec3::new(x, y, z), DOWN_RAY_MAX_DIST * 2.0, PCB_MAT_FLOOR)
        else {
            break;
        };
        levels.push(hit.point.y);
        y = hit.point.y - 0.15;
        if y < bounds.0.y {
            break;
        }
    }
    levels
}

fn rescue_floor_y(
    pos: Vec3,
    target_y: f32,
    scope: ZoneScope,
    bounds: (Vec3, Vec3),
    is_wall_mounted: bool,
    shell: &ShellCollisionData,
) -> Option<f32> {
    let levels = find_floor_y_levels(pos.x, bounds, pos.z, shell);
    let best_floor = levels
        .into_iter()
        .filter(|&fy| {
            check_floor_and_ceiling_support(Vec3::new(pos.x, fy, pos.z), scope, shell).is_none()
        })
        .min_by(|a, b| (a - target_y).abs().total_cmp(&(b - target_y).abs()))?;
    if is_wall_mounted {
        let wall_y = (best_floor + 1.0).clamp(best_floor + 0.1, bounds.1.y - 0.1);
        Some(wall_y)
    } else {
        Some(best_floor)
    }
}

fn push_out_of_solid_volume(pos: Vec3, r: f32, shell: &ShellCollisionData) -> Option<Vec3> {
    let origin = Vec3::new(pos.x, pos.y + RETAIL_CROSS_RAY_HEIGHT_Y, pos.z);
    let mut best: Option<(f32, Vec3)> = None;
    for dir in OCT_DIRS {
        if let Some(hit) = shell.raycast_blocking(origin, dir, INSIDE_RAY_MAX_DIST)
            && !hit.front_face
        {
            let mut nxz = Vec3::new(hit.hit.normal.x, 0.0, hit.hit.normal.z).normalize_or_zero();
            if nxz.dot(dir) < 0.0 {
                nxz = dir;
            }
            if nxz.length_squared() < 1e-6 {
                nxz = dir;
            }
            let cand = Vec3::new(
                hit.hit.point.x + nxz.x * (r + SNAP_CLEARANCE_MARGIN),
                pos.y,
                hit.hit.point.z + nxz.z * (r + SNAP_CLEARANCE_MARGIN),
            );
            if best.is_none_or(|(d, _)| hit.hit.distance < d) {
                best = Some((hit.hit.distance, cand));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn try_wall_snap_candidate(
    input: ShellCollisionCheckInput,
    bounds: (Vec3, Vec3),
    shell: &ShellCollisionData,
    hit: crate::assets::pcb::PcbHit,
    best: &mut Option<(f32, Transform3D)>,
) {
    let n_xz = Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize_or_zero();
    if n_xz.length_squared() < 1e-6 {
        return;
    }
    let next_pos = clamp_pos_to_bounds(
        Vec3::new(
            hit.point.x + n_xz.x * WALL_ATTACH_OFFSET,
            input.pos.y,
            hit.point.z + n_xz.z * WALL_ATTACH_OFFSET,
        ),
        bounds,
        0.0,
    );
    let next_yaw = n_xz.x.atan2(n_xz.z);
    let cand_in = ShellCollisionCheckInput {
        pos: next_pos,
        yaw_rad: next_yaw,
        ..input
    };
    if check_shell_fixture_collision(cand_in, shell) == ShellCollisionStatus::Ok
        && best.is_none_or(|(d, _)| hit.distance < d)
    {
        *best = Some((
            hit.distance,
            Transform3D {
                pos: next_pos.to_array(),
                rotation_rad: next_yaw,
            },
        ));
    }
}

fn snap_wall_mounted_to_shell(
    input: ShellCollisionCheckInput,
    bounds: (Vec3, Vec3),
    shell: &ShellCollisionData,
) -> Option<Transform3D> {
    let (sin_y, cos_y) = input.yaw_rad.sin_cos();
    let front = Vec3::new(sin_y, 0.0, cos_y);
    let back = -front;
    let origin = Vec3::new(
        input.pos.x,
        input.pos.y + RETAIL_CROSS_RAY_HEIGHT_Y,
        input.pos.z,
    );
    let mut best: Option<(f32, Transform3D)> = None;
    let backface_dirs = [front, back, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];
    for dir in backface_dirs {
        if let Some(hit) = shell.raycast_blocking(origin, dir, WALL_SEARCH_MAX_DIST)
            && !hit.front_face
            && (hit.hit.material & PCB_MAT_WALL) != 0
        {
            try_wall_snap_candidate(input, bounds, shell, hit.hit, &mut best);
        }
    }
    if let Some((_, tf)) = best {
        return Some(tf);
    }

    let frontface_dirs = [back, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];
    for dir in frontface_dirs {
        if let Some(hit) = shell.raycast_front_face(origin, dir, WALL_SEARCH_MAX_DIST, PCB_MAT_WALL)
        {
            try_wall_snap_candidate(input, bounds, shell, hit, &mut best);
        }
    }
    best.map(|(_, tf)| tf)
}

fn push_step_away_from_blocking(pos: Vec3, r: f32, shell: &ShellCollisionData) -> Option<Vec3> {
    let y = pos.y + RETAIL_CROSS_RAY_HEIGHT_Y;
    let mut total_push = Vec3::ZERO;
    let mut hits = 0usize;
    for dir in OCT_DIRS {
        let origin = Vec3::new(pos.x - dir.x * r, y, pos.z - dir.z * r);
        let Some(hit) = shell.raycast_blocking(origin, dir, 2.0 * r) else {
            continue;
        };
        if dist_xz(pos, hit.hit.point) >= r - 1e-3 {
            continue;
        }
        let raw_n = Vec3::new(hit.hit.normal.x, 0.0, hit.hit.normal.z).normalize_or_zero();
        let n_xz = if raw_n.length_squared() > 1e-6 {
            raw_n
        } else {
            Vec3::new(-dir.x, 0.0, -dir.z)
        };
        let to_pos = Vec3::new(pos.x - hit.hit.point.x, 0.0, pos.z - hit.hit.point.z);
        let signed_d = to_pos.dot(n_xz);
        let req = (r + SNAP_CLEARANCE_MARGIN) - signed_d;
        if req > 0.0 {
            total_push += n_xz * req.min(r * 1.5);
            hits += 1;
        }
    }
    if hits == 0 || total_push.length_squared() < 1e-10 {
        return None;
    }
    Some(pos + total_push / hits as f32)
}

fn search_anchor_backtrack(
    input: ShellCollisionCheckInput,
    anchor: Vec3,
    bounds: (Vec3, Vec3),
    shell: &ShellCollisionData,
) -> Option<Transform3D> {
    if !anchor.is_finite() {
        return None;
    }
    let is_wall = input.category == PlacementCategory::WallMounted;
    for step in 1..=16 {
        let t = step as f32 / 16.0;
        let cand_xz = input.pos.lerp(anchor, t);
        let mut try_ys = vec![cand_xz.y];
        if let Some(fy) = rescue_floor_y(cand_xz, cand_xz.y, input.scope, bounds, is_wall, shell) {
            try_ys.push(fy);
        }
        for y in try_ys {
            let p = Vec3::new(cand_xz.x, y, cand_xz.z);
            let test = ShellCollisionCheckInput { pos: p, ..input };
            if check_shell_fixture_collision(test, shell) == ShellCollisionStatus::Ok {
                return Some(Transform3D {
                    pos: p.to_array(),
                    rotation_rad: input.yaw_rad,
                });
            }
        }
    }
    None
}

fn search_expanding_spiral(
    input: ShellCollisionCheckInput,
    center: Vec3,
    bounds: (Vec3, Vec3),
    shell: &ShellCollisionData,
) -> Option<Transform3D> {
    const RADII: [f32; 11] = [0.25, 0.5, 0.85, 1.3, 1.85, 2.5, 3.5, 5.0, 7.0, 10.0, 14.0];
    let is_wall = input.category == PlacementCategory::WallMounted;
    let mut best: Option<(f32, Transform3D)> = None;

    for radius in RADII {
        for seg in 0..16 {
            let ang = (seg as f32 / 16.0) * std::f32::consts::TAU;
            let probe = clamp_pos_to_bounds(
                Vec3::new(
                    center.x + ang.cos() * radius,
                    center.y,
                    center.z + ang.sin() * radius,
                ),
                bounds,
                0.0,
            );
            let try_y = rescue_floor_y(probe, input.pos.y, input.scope, bounds, is_wall, shell)
                .into_iter()
                .chain(std::iter::once(probe.y));
            for y in try_y {
                let cand_pos = Vec3::new(probe.x, y, probe.z);
                let cand = ShellCollisionCheckInput {
                    pos: cand_pos,
                    ..input
                };
                if check_shell_fixture_collision(cand, shell) == ShellCollisionStatus::Ok {
                    let dist_sq = cand_pos.distance_squared(input.pos);
                    if best.is_none_or(|(b, _)| dist_sq < b) {
                        best = Some((
                            dist_sq,
                            Transform3D {
                                pos: cand_pos.to_array(),
                                rotation_rad: input.yaw_rad,
                            },
                        ));
                    }
                } else if is_wall && let Some(tf) = snap_wall_mounted_to_shell(cand, bounds, shell)
                {
                    let dist_sq = Vec3::from_array(tf.pos).distance_squared(input.pos);
                    if best.is_none_or(|(b, _)| dist_sq < b) {
                        best = Some((dist_sq, tf));
                    }
                }
            }
        }
        if let Some((_, tf)) = best {
            return Some(tf);
        }
    }
    best.map(|(_, tf)| tf)
}

/// Force-snaps a colliding transform to the nearest valid non-colliding placement position.
pub fn resolve_forced_shell_snap(
    input: ShellCollisionCheckInput,
    shell: &ShellCollisionData,
    anchor_hint: Option<Vec3>,
) -> Transform3D {
    let sanitized_yaw = if input.yaw_rad.is_finite() {
        input.yaw_rad
    } else {
        0.0
    };
    let clean_in = ShellCollisionCheckInput {
        yaw_rad: sanitized_yaw,
        radius: clamp_radius(input.radius),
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
        return Transform3D {
            pos: clean_in.pos.to_array(),
            rotation_rad: sanitized_yaw,
        };
    }

    let bounds = resolve_shell_bounds(clean_in.scope, clean_in.size, shell);
    let is_wall = clean_in.category == PlacementCategory::WallMounted;
    let margin = if is_wall {
        0.0
    } else {
        clean_in.radius.min(0.4)
    };
    let mut cur = clamp_pos_to_bounds(clean_in.pos, bounds, margin);

    if check_floor_and_ceiling_support(cur, clean_in.scope, shell).is_some()
        && let Some(fy) =
            rescue_floor_y(cur, clean_in.pos.y, clean_in.scope, bounds, is_wall, shell)
    {
        cur.y = fy;
    }

    if is_wall {
        let pre_clamp = ShellCollisionCheckInput {
            pos: Vec3::new(clean_in.pos.x, cur.y, clean_in.pos.z),
            ..clean_in
        };
        if let Some(tf) = snap_wall_mounted_to_shell(pre_clamp, bounds, shell).or_else(|| {
            snap_wall_mounted_to_shell(
                ShellCollisionCheckInput {
                    pos: cur,
                    ..clean_in
                },
                bounds,
                shell,
            )
        }) {
            return tf;
        }
    }

    for _ in 0..DEPENETRATE_MAX_ITERS {
        let cur_in = ShellCollisionCheckInput {
            pos: cur,
            ..clean_in
        };
        match check_shell_fixture_collision(cur_in, shell) {
            ShellCollisionStatus::Ok => {
                return Transform3D {
                    pos: cur.to_array(),
                    rotation_rad: sanitized_yaw,
                };
            }
            ShellCollisionStatus::Colliding(ShellCollisionReason::InsideSolidVolume) => {
                let Some(next) = push_out_of_solid_volume(cur, clean_in.radius, shell) else {
                    break;
                };
                cur = clamp_pos_to_bounds(next, bounds, 0.0);
            }
            ShellCollisionStatus::Colliding(ShellCollisionReason::WallOrObstacleOverlap) => {
                let Some(next) = push_step_away_from_blocking(cur, clean_in.radius, shell) else {
                    break;
                };
                cur = clamp_pos_to_bounds(next, bounds, 0.0);
                if let Some(fy) = rescue_floor_y(cur, cur.y, clean_in.scope, bounds, is_wall, shell)
                    && (cur.y - fy).abs() < 0.25
                {
                    cur.y = fy;
                }
            }
            ShellCollisionStatus::Colliding(_) => break,
        }
    }

    if let Some(anchor) = anchor_hint
        && let Some(tf) = search_anchor_backtrack(clean_in, anchor, bounds, shell)
    {
        return tf;
    }
    if let Some(tf) = search_expanding_spiral(clean_in, cur, bounds, shell) {
        return tf;
    }
    if let Some(anchor) = anchor_hint.filter(|a| a.is_finite()) {
        let anc_in = ShellCollisionCheckInput {
            pos: anchor,
            ..clean_in
        };
        if check_shell_fixture_collision(anc_in, shell) == ShellCollisionStatus::Ok {
            return Transform3D {
                pos: anchor.to_array(),
                rotation_rad: sanitized_yaw,
            };
        }
    }
    let center = Vec3::new(
        0.5 * (bounds.0.x + bounds.1.x),
        cur.y,
        0.5 * (bounds.0.z + bounds.1.z),
    );
    if let Some(tf) = search_expanding_spiral(clean_in, center, bounds, shell) {
        return tf;
    }
    Transform3D {
        pos: center.to_array(),
        rotation_rad: sanitized_yaw,
    }
}
