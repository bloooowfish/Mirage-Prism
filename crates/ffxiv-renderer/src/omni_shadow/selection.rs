use glam::Vec3;

use super::{
    MAX_LOCAL_SHADOW_DISTANCE, MAX_OMNI_SHADOWS, SHADOW_FADE_DURATION_SEC, is_dormant_window_light,
};
use crate::assets::env::EvaluatedEnv;
use crate::scene::{SceneLight, SceneLightShape};

/// Retail `ShadowManager` (`0x14025E571`, `GetConfigOption(141)` = `ShadowLightValidType`:
/// `0->8, 1->14, 2->20`): maximum number of local shadow slots active in the dynamic shadow
/// mask (`SM+0x80`) at High/Maximum preset (`2 -> 20`).
pub const DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS: usize = 20;

/// Retail `Light.RegisterWithRenderer` (`0x14026b1f0:29`):
/// lights enter `ShadowManager+552` only when `max(R, G, B) * intensity > 0.3`.
const RETAIL_SHADOW_INTENSITY_CUTOFF: f32 = 0.3;

/// Returns whether a light meets retail `Light.RegisterWithRenderer` (`0x14026b1f0:29`)
/// intensity cutoff (`max(R, G, B) * intensity > 0.3`, equivalent to `max(color_linear) > 0.09`).
pub fn meets_retail_shadow_intensity_cutoff(l: &SceneLight) -> bool {
    let max_sq = l.color_linear[0]
        .max(l.color_linear[1])
        .max(l.color_linear[2]);
    max_sq.is_finite() && max_sq > RETAIL_SHADOW_INTENSITY_CUTOFF * RETAIL_SHADOW_INTENSITY_CUTOFF
}

/// Computes distance from camera to a light's bounding volume for retail `ShadowManager` sorting.
/// `Flat` (Plane) uses retail `sub_1402BFE10` unsigned box distance (`>= 0.0`);
/// `Point`/`Spot`/`Line` retain signed distance to preserve continuous bisector ranking.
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
            // Retail `0x1402C0280`: unsigned distance to OBB of extents
            // `(diag + 2*margin, diag + 2*margin, diag + far_z)` shifted `-diag` along local Z.
            let margin = (l.spot_cone_falloff_deg / 50.0).max(0.0001);
            let sx = l.plane_extents[0].max(0.01);
            let sy = l.plane_extents[1].max(0.01);
            let diag = (sx + 2.0 * margin).hypot(sy + 2.0 * margin);
            let far_z = l.effective_range.min(l.clip_bounds.max.z).max(0.1);
            let hx = 0.5 * diag + margin;
            let hy = hx;
            let hz = 0.5 * (diag + far_z);
            let center = l.position + pz * (0.5 * (far_z - diag));
            let d = cam_pos - center;
            let lx = d.dot(px).abs() - hx;
            let ly = d.dot(py).abs() - hy;
            let lz = d.dot(pz).abs() - hz;
            Vec3::new(lx.max(0.0), ly.max(0.0), lz.max(0.0)).length()
        }
    }
}

/// Retail `ShadowManager::UpdateShadows` (`0x1402BC870`): selects up to `max_dynamic` (`8 / 14 / 20`)
/// nearest ranked slots whose lights have `char_shadow_enabled` (`flags & 0x04`) for `SM+128`.
pub fn select_dynamic_shadow_slots(
    layout: &[Option<(usize, usize)>; MAX_OMNI_SHADOWS],
    lights: &[SceneLight],
    max_dynamic: usize,
) -> [bool; MAX_OMNI_SHADOWS] {
    let mut mask = [false; MAX_OMNI_SHADOWS];
    let mut candidates = [(0usize, 0usize); MAX_OMNI_SHADOWS];
    let mut len = 0usize;
    for (slot, entry) in layout.iter().enumerate() {
        let Some((light_idx, rank)) = *entry else {
            continue;
        };
        if lights.get(light_idx).is_some_and(|l| l.char_shadow_enabled) {
            candidates[len] = (rank, slot);
            len += 1;
        }
    }
    candidates[..len].sort_unstable();
    for &(_, slot) in candidates[..len].iter().take(max_dynamic) {
        mask[slot] = true;
    }
    mask
}

/// Retail `sub_14028C4D0:76`: lights with both `bg_shadow_enabled` and `char_shadow_enabled`
/// (`flags & 0x0C == 0x0C`) never bake `model+563 == 1` housing furniture into the static atlas;
/// furniture casters render only while the slot is active in the `SM+128` dynamic mask.
pub fn light_includes_furniture_casters(l: &SceneLight, in_dynamic_mask: bool) -> bool {
    !(l.bg_shadow_enabled && l.char_shadow_enabled) || in_dynamic_mask
}

/// Distance hysteresis (meters) applied to previous active/Tier-0 owners during continuous camera
/// motion so walking near a bisector cannot thrash `rank 3 <-> 4` or `rank 19 <-> 20`.
pub(super) const SHADOW_RANK_HYSTERESIS_M: f32 = 0.5;

/// Filters `bg_shadow_enabled` local lights, sorts ascending by signed distance, and caps to 20 slots.
#[cfg(test)]
pub fn rank_shadow_candidates(lights: &[SceneLight], cam_pos: Vec3) -> Vec<usize> {
    rank_visible_shadow_candidates(lights, cam_pos, true)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn rank_visible_shadow_candidates(
    lights: &[SceneLight],
    cam_pos: Vec3,
    show_furniture: bool,
) -> Vec<usize> {
    rank_visible_shadow_candidates_with_hysteresis(lights, cam_pos, show_furniture, &[], &[], None)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn rank_visible_shadow_candidates_for_env(
    lights: &[SceneLight],
    cam_pos: Vec3,
    show_furniture: bool,
    env: &EvaluatedEnv,
) -> Vec<usize> {
    let mut scratch = Vec::new();
    let mut out = Vec::new();
    rank_visible_shadow_candidates_into(
        lights,
        cam_pos,
        show_furniture,
        &RankHysteresis::default(),
        Some(env),
        &mut scratch,
        &mut out,
    );
    out
}

#[derive(Clone, Copy, Default)]
pub(super) struct RankHysteresis<'a> {
    pub(super) prev_active: &'a [Option<usize>],
    pub(super) prev_tier0: &'a [Option<usize>],
}

/// Ranks visible local-shadow candidates into reusable scratch buffers with optional hysteresis.
pub(super) fn rank_visible_shadow_candidates_into(
    lights: &[SceneLight],
    cam_pos: Vec3,
    show_furniture: bool,
    hysteresis: &RankHysteresis<'_>,
    env: Option<&EvaluatedEnv>,
    ranked: &mut Vec<(usize, f32)>,
    out: &mut Vec<usize>,
) {
    ranked.clear();
    ranked.extend(lights.iter().enumerate().filter_map(|(idx, l)| {
        if !l.visible
            || !l.bg_shadow_enabled
            || !meets_retail_shadow_intensity_cutoff(l)
            || (l.from_furniture && !show_furniture)
            || env.is_some_and(|e| is_dormant_window_light(l, e))
        {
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
    }));

    let has_active_bias = hysteresis.prev_active.iter().any(Option::is_some);
    let has_tier0_bias = hysteresis.prev_tier0.iter().any(Option::is_some);
    let active_score = |idx: usize, dist: f32| -> f32 {
        if has_active_bias && hysteresis.prev_active.contains(&Some(idx)) {
            dist - SHADOW_RANK_HYSTERESIS_M
        } else {
            dist
        }
    };
    ranked.sort_by(|a, b| {
        active_score(a.0, a.1)
            .total_cmp(&active_score(b.0, b.1))
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    ranked.truncate(MAX_OMNI_SHADOWS);

    if has_tier0_bias {
        let tier_score = |idx: usize, dist: f32| -> f32 {
            if hysteresis.prev_tier0.contains(&Some(idx)) {
                dist - SHADOW_RANK_HYSTERESIS_M
            } else {
                dist
            }
        };
        ranked.sort_by(|a, b| {
            tier_score(a.0, a.1)
                .total_cmp(&tier_score(b.0, b.1))
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
    }
    out.clear();
    out.extend(ranked.iter().map(|&(i, _)| i));
}

#[cfg(any(test, feature = "test-hooks"))]
pub(super) fn rank_visible_shadow_candidates_with_hysteresis(
    lights: &[SceneLight],
    cam_pos: Vec3,
    show_furniture: bool,
    prev_active: &[Option<usize>],
    prev_tier0: &[Option<usize>],
    env: Option<&EvaluatedEnv>,
) -> Vec<usize> {
    let mut scratch = Vec::new();
    let mut out = Vec::new();
    rank_visible_shadow_candidates_into(
        lights,
        cam_pos,
        show_furniture,
        &RankHysteresis {
            prev_active,
            prev_tier0,
        },
        env,
        &mut scratch,
        &mut out,
    );
    out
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

/// Match existing owners first, then assign newcomers while honoring any fading-out locks.
/// Returns `(slot_layout, has_deferred_candidates)`.
pub(super) fn assign_ranked_preserving_fading(
    ranked: &[usize],
    owners: &[Option<usize>; MAX_OMNI_SHADOWS],
    fading_locks: &[bool; MAX_OMNI_SHADOWS],
) -> ([Option<(usize, usize)>; MAX_OMNI_SHADOWS], bool) {
    let mut slots = [None; MAX_OMNI_SHADOWS];
    for (rank, &light) in ranked.iter().enumerate() {
        if let Some(i) = owners.iter().position(|owner| *owner == Some(light)) {
            slots[i] = Some((light, rank));
        }
    }
    let mut has_deferred = false;
    for (rank, &light) in ranked.iter().enumerate() {
        if owners.contains(&Some(light)) {
            continue;
        }
        let free = slots
            .iter()
            .enumerate()
            .position(|(i, s)| s.is_none() && !fading_locks[i] && owners[i].is_none())
            .or_else(|| {
                slots
                    .iter()
                    .enumerate()
                    .position(|(i, s)| s.is_none() && !fading_locks[i])
            });
        if let Some(i) = free {
            slots[i] = Some((light, rank));
        } else {
            has_deferred = true;
        }
    }
    (slots, has_deferred)
}

/// Match existing owners first so changes within the ranking only change shader channels.
#[cfg(any(test, feature = "test-hooks"))]
pub fn assign_ranked(
    ranked: &[usize],
    owners: &[Option<usize>; MAX_OMNI_SHADOWS],
) -> [Option<(usize, usize)>; MAX_OMNI_SHADOWS] {
    assign_ranked_preserving_fading(ranked, owners, &[false; MAX_OMNI_SHADOWS]).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    fn point_light(pos: Vec3, range: f32) -> SceneLight {
        SceneLight {
            shape: SceneLightShape::Point,
            position: pos,
            direction: Vec3::NEG_Y,
            world: Mat4::from_translation(pos),
            root_world: Mat4::from_translation(pos),
            world_scale: 1.0,
            base_color_linear: [1.0; 3],
            color_linear: [1.0; 3],
            intensity: 1.0,
            falloff_type: crate::scene::LightFalloffType::Linear,
            range_rate: 1.0,
            effective_range: range,
            attenuation_scale: 1.0,
            spot_angle_deg: 0.0,
            spot_cone_falloff_deg: 0.0,
            flat_skew_rad: [0.0; 2],
            specular_enabled: false,
            bg_shadow_enabled: true,
            char_shadow_enabled: true,
            from_furniture: false,
            owner_furniture_id: None,
            owner: crate::scene::OwnerTag::WORLD,
            is_chandelier: false,
            base_visible: true,
            base_light_active: true,
            editor_hidden: false,
            visible: true,
            anim_seed: 0,
            anim_chain: Vec::new(),
            texture_path: None,
            follows_directional_light: false,
            ssao_omnishadows: true,
            shadow_plane_near: 0.1,
            clip_bounds: Default::default(),
            plane_extents: [1.0, 1.0],
        }
    }

    impl crate::tests::logic::core_regressions::ShadowSelection {
        pub(crate) fn cold_ranking_matches_zero_hysteresis_and_boundaries_resist_chatter() {
            // 22 point lights along +X so we can test both rank 3<->4 and rank 19<->20 boundaries.
            let mut lights = Vec::new();
            // 0..3 are guaranteed Tier-0 anchors at x = -10.
            for _ in 0..3 {
                lights.push(point_light(Vec3::new(-10.0, 0.0, 0.0), 30.0));
            }
            // Light 3 (at x = 0) vs Light 4 (at x = 10) meet at bisector x = 5.0 (rank 3 <-> 4).
            lights.push(point_light(Vec3::new(0.0, 0.0, 0.0), 20.0));
            lights.push(point_light(Vec3::new(10.0, 0.0, 0.0), 20.0));
            // Lights 5..19 fill slots 5..18 reliably.
            for i in 0..14 {
                lights.push(point_light(Vec3::new(5.0, 0.0, 0.0), 10.0 - i as f32 * 0.1));
            }
            // Light 19 (at x = 0, range 1) vs Light 20 (at x = 10, range 1) meet at x = 5.0 (rank 19 <-> 20).
            lights.push(point_light(Vec3::new(0.0, 0.0, 0.0), 1.0));
            lights.push(point_light(Vec3::new(10.0, 0.0, 0.0), 1.0));

            let cam_left = Vec3::new(4.9, 0.0, 0.0);
            let cold = rank_visible_shadow_candidates(&lights, cam_left, true);
            let cold_explicit = rank_visible_shadow_candidates_with_hysteresis(
                &lights,
                cam_left,
                true,
                &[],
                &[],
                None,
            );
            assert_eq!(cold, cold_explicit);
            assert!(cold[..4].contains(&3));
            assert!(!cold[..4].contains(&4));
            assert!(cold.contains(&19));
            assert!(!cold.contains(&20));

            let active: Vec<_> = cold.iter().copied().map(Some).collect();
            let tier0: Vec<_> = cold[..4].iter().copied().map(Some).collect();

            // Stepping 0.2m past the bisector (delta_dist = 0.2m < 0.5m) holds both rank 3 and rank 19.
            let near_right = rank_visible_shadow_candidates_with_hysteresis(
                &lights,
                Vec3::new(5.1, 0.0, 0.0),
                true,
                &active,
                &tier0,
                None,
            );
            assert!(near_right[..4].contains(&3));
            assert!(!near_right[..4].contains(&4));
            assert!(near_right.contains(&19));
            assert!(!near_right.contains(&20));

            // Stepping 0.4m past the bisector (delta_dist = 0.8m > 0.5m) cleanly flips both boundaries.
            let far_right = rank_visible_shadow_candidates_with_hysteresis(
                &lights,
                Vec3::new(5.4, 0.0, 0.0),
                true,
                &active,
                &tier0,
                None,
            );
            assert!(far_right[..4].contains(&4));
            assert!(!far_right[..4].contains(&3));
            assert!(far_right.contains(&20));
            assert!(!far_right.contains(&19));
        }

        pub(crate) fn fading_slot_locks_defer_newcomers_and_dormant_windows_skip_ranking() {
            let owners: [Option<usize>; MAX_OMNI_SHADOWS] = std::array::from_fn(Some);
            let mut locks = [false; MAX_OMNI_SHADOWS];
            locks[19] = true;
            let mut ranked: Vec<usize> = (0..19).collect();
            ranked.push(20);

            // While slot 19 holds a fading-out owner, newcomer 20 is deferred instead of snapping off 19.
            let (layout, deferred) = assign_ranked_preserving_fading(&ranked, &owners, &locks);
            assert!(deferred);
            assert!(layout[19].is_none());

            // If light 19 re-enters the top-20 while still fading, it reclaims its own locked slot.
            let reclaimed_ranked: Vec<usize> = (0..20).collect();
            let (reclaimed, not_deferred) =
                assign_ranked_preserving_fading(&reclaimed_ranked, &owners, &locks);
            assert!(!not_deferred);
            assert_eq!(reclaimed[19], Some((19, 19)));

            // Dormant time-adjusted Flat windows must not rank at night or with back-facing sun.
            let mut window = point_light(Vec3::ZERO, 10.0);
            window.shape = SceneLightShape::Flat;
            window.follows_directional_light = true;
            window.world = Mat4::IDENTITY;

            let mut env = crate::assets::env::ZoneEnvironment::default().evaluate(12.0);
            env.is_day = true;
            env.sun_dir = Vec3::NEG_Z; // ray_world = -sun_dir = +Z aligns with window +Z normal
            assert_eq!(
                rank_visible_shadow_candidates_for_env(&[window.clone()], Vec3::ZERO, true, &env),
                vec![0]
            );

            env.sun_dir = Vec3::Z; // sun behind window (+Z => ray_world = -Z => cos = 0)
            assert!(
                rank_visible_shadow_candidates_for_env(&[window.clone()], Vec3::ZERO, true, &env)
                    .is_empty()
            );

            env.sun_dir = Vec3::NEG_Z;
            env.is_day = false;
            assert!(
                rank_visible_shadow_candidates_for_env(&[window], Vec3::ZERO, true, &env)
                    .is_empty()
            );
        }
    }
}
