use glam::Vec3;

use super::{MAX_LOCAL_SHADOW_DISTANCE, MAX_OMNI_SHADOWS, SHADOW_FADE_DURATION_SEC};
use crate::scene::{SceneLight, SceneLightShape};

/// Computes signed distance from camera to a light's bounding volume for retail `ShadowManager` sorting.
pub fn light_signed_distance(l: &SceneLight, cam_pos: Vec3) -> f32 {
    match l.shape {
        SceneLightShape::Point | SceneLightShape::Spot => {
            cam_pos.distance(l.position) - l.effective_range
        }
        SceneLightShape::Line => {
            let sx = l.plane_extents[0].max(0.01);
            let axis = l.world.x_axis.truncate().normalize_or(Vec3::X);
            let a = l.position - axis * (0.5 * sx);
            let b = l.position + axis * (0.5 * sx);
            let ab = b - a;
            let len_sq = ab.length_squared().max(1e-6);
            let t = ((cam_pos - a).dot(ab) / len_sq).clamp(0.0, 1.0);
            let closest = a + ab * t;
            cam_pos.distance(closest) - l.effective_range
        }
        SceneLightShape::Flat => {
            let px = l.world.x_axis.truncate().normalize_or(Vec3::X);
            let py = l.world.y_axis.truncate().normalize_or(Vec3::Y);
            let pz = l.world.z_axis.truncate().normalize_or(Vec3::Z);
            let hx = 0.5 * l.plane_extents[0].max(0.01);
            let hy = 0.5 * l.plane_extents[1].max(0.01);
            let hz = 0.5 * l.effective_range.max(0.1);
            let center = l.position + pz * hz;
            let d = cam_pos - center;
            let lx = d.dot(px).abs() - hx;
            let ly = d.dot(py).abs() - hy;
            let lz = d.dot(pz).abs() - hz;
            let outside = Vec3::new(lx.max(0.0), ly.max(0.0), lz.max(0.0)).length();
            let inside = lx.max(ly).max(lz).min(0.0);
            outside + inside
        }
    }
}

/// Filters `bg_shadow_enabled` local lights, sorts ascending by signed distance, and caps to 20 slots.
#[cfg(test)]
pub fn rank_shadow_candidates(lights: &[SceneLight], cam_pos: Vec3) -> Vec<usize> {
    rank_visible_shadow_candidates(lights, cam_pos, true)
}

pub(super) fn rank_visible_shadow_candidates(
    lights: &[SceneLight],
    cam_pos: Vec3,
    show_furniture: bool,
) -> Vec<usize> {
    let mut ranked: Vec<(usize, f32)> = lights
        .iter()
        .enumerate()
        .filter_map(|(idx, l)| {
            if !l.visible || !l.bg_shadow_enabled || (l.from_furniture && !show_furniture) {
                return None;
            }
            if !matches!(
                l.shape,
                SceneLightShape::Point
                    | SceneLightShape::Spot
                    | SceneLightShape::Flat
                    | SceneLightShape::Line
            ) {
                return None;
            }
            let dist = light_signed_distance(l, cam_pos);
            if dist > MAX_LOCAL_SHADOW_DISTANCE {
                return None;
            }
            Some((idx, dist))
        })
        .collect();

    ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(MAX_OMNI_SHADOWS);
    ranked.into_iter().map(|(i, _)| i).collect()
}

/// Retail smooth fade (`0.0` = full shadow, `1.0` = faded out) over `0.4s` (`SM+0x40`).
pub fn step_shadow_fade(current: f32, active: bool, dt_sec: f32) -> f32 {
    let step = dt_sec.max(0.0) / SHADOW_FADE_DURATION_SEC;
    if active {
        (current - step).max(0.0)
    } else {
        (current + step).min(1.0)
    }
}

/// Match existing owners first so changes within the ranking only change shader channels.
pub(super) fn assign_ranked(
    ranked: &[usize],
    owners: &[Option<usize>; MAX_OMNI_SHADOWS],
) -> [Option<(usize, usize)>; MAX_OMNI_SHADOWS] {
    let mut slots = [None; MAX_OMNI_SHADOWS];
    for (rank, &light) in ranked.iter().enumerate() {
        if let Some(i) = owners.iter().position(|owner| *owner == Some(light)) {
            slots[i] = Some((light, rank));
        }
    }
    for (rank, &light) in ranked.iter().enumerate() {
        if owners.contains(&Some(light)) {
            continue;
        }
        let free = slots
            .iter()
            .enumerate()
            .position(|(i, s)| s.is_none() && owners[i].is_none());
        let i = free
            .or_else(|| slots.iter().position(Option::is_none))
            .expect("the ranked candidate list is capped to the slot count");
        slots[i] = Some((light, rank));
    }
    slots
}
