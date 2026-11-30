use glam::{Mat4, Vec3};

use super::spec::CharacterBounds;

const MIN_CAPSULE_RADIUS: f32 = 0.15;
const MAX_CAPSULE_RADIUS: f32 = 2.50;
const DIR_EPS: f32 = 1e-8;

/// Transforms a local-space AABB into a tight world-space AABB using affine basis extents.
pub fn transform_local_aabb(local_min: Vec3, local_max: Vec3, world: Mat4) -> (Vec3, Vec3) {
    if !local_min.is_finite() || !local_max.is_finite() || !world.is_finite() {
        let origin = if world.w_axis.truncate().is_finite() {
            world.w_axis.truncate()
        } else {
            Vec3::ZERO
        };
        return (origin - Vec3::splat(0.5), origin + Vec3::splat(0.5));
    }
    let min = local_min.min(local_max);
    let max = local_min.max(local_max);
    let center = world.transform_point3((min + max) * 0.5);
    let half = (max - min) * 0.5;
    let world_half = world.x_axis.truncate().abs() * half.x
        + world.y_axis.truncate().abs() * half.y
        + world.z_axis.truncate().abs() * half.z;
    (center - world_half, center + world_half)
}

/// Computes an upright Y-axis local capsule `(base_y, top_y, radius)` enclosing a local AABB.
pub fn capsule_from_local_aabb(local_min: Vec3, local_max: Vec3) -> (f32, f32, f32) {
    if !local_min.is_finite() || !local_max.is_finite() {
        return (0.0, 1.7, 0.35);
    }
    let min = local_min.min(local_max);
    let max = local_min.max(local_max);
    let half_x = 0.5 * (max.x - min.x).max(0.0);
    let half_z = 0.5 * (max.z - min.z).max(0.0);
    let radius = half_x
        .max(half_z)
        .clamp(MIN_CAPSULE_RADIUS, MAX_CAPSULE_RADIUS);
    let base_y = min.y;
    let top_y = max.y.max(base_y + 1e-3);
    (base_y, top_y, radius)
}

impl CharacterBounds {
    /// Builds full world/local bounds and upright picking capsule from a local-space AABB.
    pub fn from_local_aabb(local_min: Vec3, local_max: Vec3, world: Mat4) -> Self {
        let (min, max) = if local_min.is_finite() && local_max.is_finite() {
            (local_min.min(local_max), local_min.max(local_max))
        } else {
            (Vec3::new(-0.35, 0.0, -0.35), Vec3::new(0.35, 1.7, 0.35))
        };
        let local_capsule = capsule_from_local_aabb(min, max);
        let world_aabb = transform_local_aabb(min, max, world);
        Self {
            local_aabb: (min, max),
            world_aabb,
            local_capsule,
        }
    }

    /// Builds conservative fallback bounds from a known character height and footprint radius.
    pub fn from_fallback_height(height: f32, radius: f32, world: Mat4) -> Self {
        let h = if height.is_finite() && height > 0.1 {
            height
        } else {
            1.7
        };
        let r = if radius.is_finite() {
            radius.clamp(MIN_CAPSULE_RADIUS, MAX_CAPSULE_RADIUS)
        } else {
            0.35
        };
        Self::from_local_aabb(Vec3::new(-r, 0.0, -r), Vec3::new(r, h, r), world)
    }

    /// Recomputes `world_aabb` in O(1) when an actor's transform changes (Tier-1 zero-reload update).
    pub fn with_world(self, world: Mat4) -> Self {
        Self {
            world_aabb: transform_local_aabb(self.local_aabb.0, self.local_aabb.1, world),
            ..self
        }
    }

    /// Horizontal XZ footprint radius derived from `world_aabb` for placement collision checks.
    pub fn xz_footprint_radius(&self) -> f32 {
        let half_x = 0.5 * (self.world_aabb.1.x - self.world_aabb.0.x).max(0.0);
        let half_z = 0.5 * (self.world_aabb.1.z - self.world_aabb.0.z).max(0.0);
        half_x
            .max(half_z)
            .clamp(MIN_CAPSULE_RADIUS, MAX_CAPSULE_RADIUS)
    }
}

fn normalize_ray_dir(dir: Vec3) -> Option<Vec3> {
    if !dir.is_finite() {
        return None;
    }
    let len_sq = dir.length_squared();
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    Some(dir / len_sq.sqrt())
}

/// Ray vs AABB intersection returning `(distance, hit_pos, outward_unit_normal)` for `t >= 0`.
pub fn ray_aabb(
    origin: Vec3,
    dir: Vec3,
    aabb_min: Vec3,
    aabb_max: Vec3,
) -> Option<(f32, Vec3, Vec3)> {
    if !origin.is_finite() || !aabb_min.is_finite() || !aabb_max.is_finite() {
        return None;
    }
    let unit_dir = normalize_ray_dir(dir)?;
    let bmin = aabb_min.min(aabb_max);
    let bmax = aabb_min.max(aabb_max);

    let mut t_enter = f32::NEG_INFINITY;
    let mut t_exit = f32::INFINITY;
    let mut enter_axis = 0usize;
    let mut enter_sign = -1.0f32;

    for axis in 0..3 {
        let o = origin[axis];
        let d = unit_dir[axis];
        let lo = bmin[axis];
        let hi = bmax[axis];
        if d.abs() < DIR_EPS {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / d;
        let (t0, t1, sign) = if inv_d >= 0.0 {
            ((lo - o) * inv_d, (hi - o) * inv_d, -1.0)
        } else {
            ((hi - o) * inv_d, (lo - o) * inv_d, 1.0)
        };
        if t0 > t_enter {
            t_enter = t0;
            enter_axis = axis;
            enter_sign = sign;
        }
        t_exit = t_exit.min(t1);
        if t_enter > t_exit {
            return None;
        }
    }

    if t_exit < 0.0 {
        return None;
    }
    if t_enter >= 0.0 {
        let mut normal = Vec3::ZERO;
        normal[enter_axis] = enter_sign;
        Some((t_enter, origin + unit_dir * t_enter, normal))
    } else {
        Some((0.0, origin, -unit_dir))
    }
}

fn ray_sphere_nearest(origin: Vec3, unit_dir: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let oc = origin - center;
    let b = oc.dot(unit_dir);
    let c = oc.length_squared() - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let t0 = -b - sqrt_d;
    if t0 >= 0.0 {
        return Some(t0);
    }
    let t1 = -b + sqrt_d;
    (t1 >= 0.0).then_some(t1)
}

fn capsule_segment_y(base_y: f32, top_y: f32, radius: f32) -> (f32, f32) {
    let lo = base_y.min(top_y);
    let hi = base_y.max(top_y);
    let mid = 0.5 * (lo + hi);
    ((lo + radius).min(mid), (hi - radius).max(mid))
}

/// Ray vs upright local Y-axis capsule `(base_y, top_y, radius)` returning `(distance, pos, normal)`.
pub fn ray_capsule_local(
    origin: Vec3,
    dir: Vec3,
    local_capsule: (f32, f32, f32),
) -> Option<(f32, Vec3, Vec3)> {
    let (base_y, top_y, radius) = local_capsule;
    if !origin.is_finite() || !base_y.is_finite() || !top_y.is_finite() || !radius.is_finite() {
        return None;
    }
    let unit_dir = normalize_ray_dir(dir)?;
    let r = radius.max(1e-4);
    let (seg_a_y, seg_b_y) = capsule_segment_y(base_y, top_y, r);

    // Check if ray origin already starts inside the capsule.
    let clamped_y = origin.y.clamp(seg_a_y, seg_b_y);
    let delta_origin = origin - Vec3::new(0.0, clamped_y, 0.0);
    if delta_origin.length_squared() <= r * r {
        let normal = delta_origin.normalize_or(-unit_dir);
        return Some((0.0, origin, normal));
    }

    let mut best: Option<(f32, Vec3, Vec3)> = None;
    let mut consider = |t: f32, hit: Vec3, normal: Vec3| {
        if best.is_none_or(|(bt, _, _)| t < bt) {
            best = Some((t, hit, normal));
        }
    };

    // 1. Finite vertical cylinder wall (`x^2 + z^2 = r^2`, `y in [seg_a_y, seg_b_y]`).
    if seg_b_y > seg_a_y + 1e-6 {
        let a = unit_dir.x * unit_dir.x + unit_dir.z * unit_dir.z;
        if a > 1e-10 {
            let b = origin.x * unit_dir.x + origin.z * unit_dir.z;
            let c = origin.x * origin.x + origin.z * origin.z - r * r;
            let disc = b * b - a * c;
            if disc >= 0.0 {
                let sqrt_d = disc.sqrt();
                for t in [(-b - sqrt_d) / a, (-b + sqrt_d) / a] {
                    if t >= 0.0 {
                        let hit = origin + unit_dir * t;
                        if hit.y >= seg_a_y && hit.y <= seg_b_y {
                            let n = Vec3::new(hit.x, 0.0, hit.z).normalize_or(Vec3::X);
                            consider(t, hit, n);
                        }
                    }
                }
            }
        }
    }

    // 2. Bottom & top hemispherical end-caps (degenerates cleanly to one sphere when seg_a == seg_b).
    for cap_y in [seg_a_y, seg_b_y] {
        let center = Vec3::new(0.0, cap_y, 0.0);
        if let Some(t) = ray_sphere_nearest(origin, unit_dir, center, r) {
            let hit = origin + unit_dir * t;
            let n = (hit - center).normalize_or(-unit_dir);
            consider(t, hit, n);
        }
    }

    best
}

/// Ray vs world-transformed upright capsule returning `(world_dist, world_pos, world_unit_normal)`.
pub fn ray_capsule_world(
    origin: Vec3,
    dir: Vec3,
    world: Mat4,
    local_capsule: (f32, f32, f32),
) -> Option<(f32, Vec3, Vec3)> {
    if !origin.is_finite() || !world.is_finite() || world.determinant().abs() <= DIR_EPS {
        return None;
    }
    let unit_world_dir = normalize_ray_dir(dir)?;
    let inv_world = world.inverse();
    let local_origin = inv_world.transform_point3(origin);
    let local_dir = inv_world.transform_vector3(unit_world_dir);
    let (_, local_hit, local_normal) = ray_capsule_local(local_origin, local_dir, local_capsule)?;

    let world_hit = world.transform_point3(local_hit);
    let dist = (world_hit - origin).dot(unit_world_dir).max(0.0);
    let world_normal = inv_world
        .transpose()
        .transform_vector3(local_normal)
        .normalize_or(-unit_world_dir);
    Some((dist, world_hit, world_normal))
}

/// Two-stage raycast against `CharacterBounds`: fast world AABB reject, then exact world capsule.
pub fn ray_character_bounds(
    origin: Vec3,
    dir: Vec3,
    world: Mat4,
    bounds: &CharacterBounds,
) -> Option<(f32, Vec3, Vec3)> {
    ray_aabb(origin, dir, bounds.world_aabb.0, bounds.world_aabb.1)?;
    ray_capsule_world(origin, dir, world, bounds.local_capsule)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use glam::{Mat4, Quat, Vec3};

    use super::*;
    use crate::scene::character::spec::{
        CharacterActorHandle, CharacterAnimSpec, CharacterAppearanceSpec, CharacterRayHit,
        CharacterSpawnSpec, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
        HumanEquipmentSet, MonsterAppearanceSpec, WeaponModelSpec,
    };

    #[test]
    fn quick_no_assets_character_bounds_aabb_and_capsule_transform() {
        let local_min = Vec3::new(-0.30, 0.0, -0.20);
        let local_max = Vec3::new(0.30, 1.70, 0.20);
        let world = Mat4::from_scale_rotation_translation(
            Vec3::splat(0.85),
            Quat::from_rotation_y(FRAC_PI_2),
            Vec3::new(2.0, 0.5, -3.0),
        );

        let bounds = CharacterBounds::from_local_aabb(local_min, local_max, world);
        assert_eq!(bounds.local_capsule, (0.0, 1.70, 0.30));
        // After 90 deg yaw and 0.85 scale, X half-extent comes from Z (0.20*0.85=0.17),
        // Z half-extent comes from X (0.30*0.85=0.255), Y spans [0.5, 0.5 + 1.445].
        assert!((bounds.world_aabb.0.x - (2.0 - 0.17)).abs() < 1e-4);
        assert!((bounds.world_aabb.1.x - (2.0 + 0.17)).abs() < 1e-4);
        assert!((bounds.world_aabb.0.z - (-3.0 - 0.255)).abs() < 1e-4);
        assert!((bounds.world_aabb.1.z - (-3.0 + 0.255)).abs() < 1e-4);
        assert!((bounds.world_aabb.0.y - 0.5).abs() < 1e-4);
        assert!((bounds.world_aabb.1.y - 1.945).abs() < 1e-4);
        assert!((bounds.xz_footprint_radius() - 0.255).abs() < 1e-4);

        let moved = bounds.with_world(Mat4::from_translation(Vec3::new(-4.0, 0.0, 1.0)));
        assert!((moved.world_aabb.0.x + 4.30).abs() < 1e-4);
        assert!((moved.world_aabb.1.y - 1.70).abs() < 1e-4);

        let fallback = CharacterBounds::from_fallback_height(0.92, 0.32, Mat4::IDENTITY);
        assert!((fallback.local_aabb.1.y - 0.92).abs() < 1e-5);
        assert!((fallback.local_capsule.2 - 0.32).abs() < 1e-5);
    }

    #[test]
    fn quick_no_assets_character_bounds_ray_aabb_hits_misses_and_normals() {
        let bmin = Vec3::new(-1.0, 0.0, -1.0);
        let bmax = Vec3::new(1.0, 2.0, 1.0);

        let (t, pos, n) = ray_aabb(Vec3::new(0.0, 1.0, 5.0), Vec3::NEG_Z, bmin, bmax).unwrap();
        assert!((t - 4.0).abs() < 1e-5);
        assert!((pos - Vec3::new(0.0, 1.0, 1.0)).length() < 1e-5);
        assert!((n - Vec3::Z).length() < 1e-5);

        let (t_top, _, n_top) =
            ray_aabb(Vec3::new(0.0, 4.0, 0.0), Vec3::NEG_Y, bmin, bmax).unwrap();
        assert!((t_top - 2.0).abs() < 1e-5);
        assert!((n_top - Vec3::Y).length() < 1e-5);

        // Origin inside box returns t = 0 and outward normal facing -dir.
        let (t_in, pos_in, n_in) = ray_aabb(Vec3::new(0.0, 1.0, 0.0), Vec3::X, bmin, bmax).unwrap();
        assert_eq!(t_in, 0.0);
        assert_eq!(pos_in, Vec3::new(0.0, 1.0, 0.0));
        assert!((n_in - Vec3::NEG_X).length() < 1e-5);

        // Misses, behind-ray, and invalid inputs.
        assert!(ray_aabb(Vec3::new(2.0, 1.0, 5.0), Vec3::NEG_Z, bmin, bmax).is_none());
        assert!(ray_aabb(Vec3::new(0.0, 1.0, 5.0), Vec3::Z, bmin, bmax).is_none());
        assert!(ray_aabb(Vec3::ZERO, Vec3::ZERO, bmin, bmax).is_none());
        assert!(ray_aabb(Vec3::NAN, Vec3::NEG_Z, bmin, bmax).is_none());
    }

    #[test]
    fn quick_no_assets_character_bounds_ray_capsule_body_caps_and_world() {
        let cap = (0.0, 1.80, 0.30);

        // Cylinder side hit at waist height.
        let (t, hit, n) = ray_capsule_local(Vec3::new(0.0, 0.90, 3.0), Vec3::NEG_Z, cap).unwrap();
        assert!((t - 2.70).abs() < 1e-5);
        assert!((hit - Vec3::new(0.0, 0.90, 0.30)).length() < 1e-5);
        assert!((n - Vec3::Z).length() < 1e-5);

        // Top hemisphere cap hit from directly above.
        let (t_top, hit_top, n_top) =
            ray_capsule_local(Vec3::new(0.0, 4.0, 0.0), Vec3::NEG_Y, cap).unwrap();
        assert!((t_top - 2.20).abs() < 1e-5);
        assert!((hit_top - Vec3::new(0.0, 1.80, 0.0)).length() < 1e-5);
        assert!((n_top - Vec3::Y).length() < 1e-5);

        // Bottom hemisphere cap hit from below.
        let (t_bot, hit_bot, n_bot) =
            ray_capsule_local(Vec3::new(0.0, -2.0, 0.0), Vec3::Y, cap).unwrap();
        assert!((t_bot - 2.0).abs() < 1e-5);
        assert!((hit_bot - Vec3::ZERO).length() < 1e-5);
        assert!((n_bot - Vec3::NEG_Y).length() < 1e-5);

        // World-space scaled + translated + rotated capsule via two-stage ray_character_bounds.
        let world = Mat4::from_scale_rotation_translation(
            Vec3::splat(0.85),
            Quat::from_rotation_y(0.75),
            Vec3::new(3.0, 0.0, -2.0),
        );
        let bounds = CharacterBounds::from_local_aabb(
            Vec3::new(-0.30, 0.0, -0.30),
            Vec3::new(0.30, 1.80, 0.30),
            world,
        );
        let ray_origin = Vec3::new(3.0, 0.80, 2.0);
        let ray_dir = Vec3::new(0.0, 0.0, -2.0); // non-unit dir should still normalize cleanly
        let (wt, wh, wn) = ray_character_bounds(ray_origin, ray_dir, world, &bounds).unwrap();
        let expected_r = 0.30 * 0.85;
        assert!((wt - (4.0 - expected_r)).abs() < 1e-4);
        assert!((wh - (ray_origin + Vec3::NEG_Z * wt)).length() < 1e-4);
        assert!((wn - Vec3::Z).length() < 1e-4);

        // Miss & singular world matrix safety.
        assert!(
            ray_character_bounds(Vec3::new(10.0, 0.8, 2.0), Vec3::NEG_Z, world, &bounds).is_none()
        );
        assert!(ray_capsule_world(ray_origin, Vec3::NEG_Z, Mat4::ZERO, cap).is_none());
    }

    #[test]
    fn quick_no_assets_character_bounds_spec_dtos_and_ray_hit() {
        let handle = CharacterActorHandle::new(42).expect("non-zero handle");
        assert_eq!(handle.get(), 42);
        assert!(CharacterActorHandle::new(0).is_none());

        let slot = EquipmentSlotSpec {
            model_id: 84,
            variant: 1,
            stain0: 1,
            stain1: 44,
        };
        assert!(!slot.is_empty());
        assert!(EquipmentSlotSpec::default().is_empty());

        let weapon = WeaponModelSpec {
            skeleton_id: 101,
            model_id: 1,
            variant: 1,
            stain0: 0,
            stain1: 0,
        };
        assert!(!weapon.is_empty());
        assert!(WeaponModelSpec::default().is_empty());

        let equip = HumanEquipmentSet {
            head: EquipmentSlotSpec::default(),
            body: slot,
            hands: slot,
            legs: slot,
            feet: slot,
            ears: EquipmentSlotSpec::default(),
            neck: EquipmentSlotSpec::default(),
            wrists: EquipmentSlotSpec::default(),
            right_ring: EquipmentSlotSpec::default(),
            left_ring: EquipmentSlotSpec::default(),
        };
        let human = CharacterAppearanceSpec::Human(HumanAppearanceSpec {
            skeleton_id: 101,
            customize: [1; 26],
            scale: 1.0,
            equipment: equip,
            glasses: [0, 0],
            main_hand: Some(weapon),
            off_hand: None,
            visor_toggled: false,
            hat_hidden: false,
        });
        assert_eq!(human.effective_scale(), 1.0);
        assert_eq!(HumanAppearanceSpec::default().skeleton_id, 101);

        let demi = CharacterAppearanceSpec::Demihuman(DemihumanAppearanceSpec {
            model_id: 1052,
            base_id: 1,
            variant_id: 1,
            scale: 0.85,
            equipment: equip,
            main_hand: None,
            off_hand: None,
        });
        assert!((demi.effective_scale() - 0.85).abs() < 1e-6);

        let monster = CharacterAppearanceSpec::Monster(MonsterAppearanceSpec {
            model_id: 966,
            base_id: 2,
            variant_id: 1,
            scale: -1.0,
        });
        assert_eq!(monster.effective_scale(), 1.0);

        let spawn = CharacterSpawnSpec {
            appearance: human.clone(),
            anim: CharacterAnimSpec::LoopClip {
                pap_path: None,
                timeline_key: None,
                clip_name: Some("cbnm_id0".to_owned()),
                speed: 1.0,
                phase_offset_sec: 0.25,
            },
            world: Mat4::IDENTITY,
            visible: true,
            cast_shadows: true,
            user_tag: 7,
        };
        assert_eq!(spawn.clone(), spawn);
        assert_ne!(demi, human);
        assert_ne!(monster, demi);
        assert_eq!(CharacterAnimSpec::default(), CharacterAnimSpec::BindPose);
        let sampled = CharacterAnimSpec::SampleAt {
            pap_path: Some("idle.pap".to_owned()),
            timeline_key: None,
            clip_name: None,
            time_sec: 0.5,
        };
        assert_ne!(sampled, CharacterAnimSpec::BindPose);

        let hit = CharacterRayHit {
            handle,
            user_tag: spawn.user_tag,
            distance: 2.5,
            world_pos: Vec3::new(0.0, 1.0, 0.0),
            world_normal: Vec3::Z,
        };
        let mut hit_far = hit;
        hit_far.distance = 3.0;
        assert_ne!(hit_far, hit);
        assert_eq!(hit.handle.get(), 42);
        assert_eq!(hit.user_tag, 7);
        assert!((hit.world_pos.y - 1.0).abs() < 1e-6);
        assert_eq!(hit.world_normal, Vec3::Z);
    }
}
