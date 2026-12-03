use super::{
    VfxDecalDraw,
    eval::{eval_emitter_world, particle_frame},
    sim::SimulatedParticle,
};
use glam::{EulerRot, Mat4, Vec3};

/// The world AABB encloses all corners of the native decal projector, including parent shear.
pub(super) struct DecalProjection {
    pub world: Mat4,
    pub center: Vec3,
    pub min: Vec3,
    pub max: Vec3,
}

impl DecalProjection {
    pub fn within_distance(&self, point: Vec3, limit: f32) -> bool {
        self.min.max(point).min(self.max).distance_squared(point) <= limit * limit
    }
}

pub(super) fn projection(
    draw: &VfxDecalDraw,
    emitter_world: Mat4,
    particle: Option<&SimulatedParticle>,
    frame: f32,
) -> Option<DecalProjection> {
    if !frame.is_finite() {
        return None;
    }
    let desc = &draw.desc;
    let default_pos = if particle.is_some() {
        desc.render.offset
    } else {
        [0.; 3]
    };
    let authored_pos = Vec3::from_array(std::array::from_fn(|i| {
        desc.curves.pos[i].eval(frame, default_pos[i])
    }));
    let authored_rot =
        Vec3::from_array(std::array::from_fn(|i| desc.curves.rot[i].eval(frame, 0.)));
    let (pos, rot, scale_mul) = particle.map_or((authored_pos, authored_rot, 1.), |p| {
        (
            authored_pos + p.pos_local,
            authored_rot + p.rot,
            p.scale_mul,
        )
    });
    let base_scale = match (particle, &desc.simple) {
        (Some(p), Some(simple)) => {
            simple.eval_scale((p.age_sec / p.life_sec.max(0.05)).clamp(0., 1.))
        }
        _ => desc.render.scale,
    };
    let defaults = [
        base_scale[0],
        base_scale[1],
        base_scale[0].max(base_scale[1]),
    ];
    let mut scale = Vec3::from_array(std::array::from_fn(|i| {
        desc.curves.scl[i].eval(frame, defaults[i])
    }))
    .abs();
    if !scale.is_finite() || scale.min_element() == 0. {
        return None;
    }
    scale = scale.clamp(Vec3::splat(0.05), Vec3::splat(16.0)) * (draw.scaling_scale * scale_mul);
    let world = emitter_world
        * Mat4::from_translation(pos)
        * Mat4::from_euler(EulerRot::YXZ, rot.y, rot.x, rot.z)
        * Mat4::from_scale(scale);
    let determinant = world.determinant();
    if !world.is_finite() || !determinant.is_finite() || !determinant.recip().is_finite() {
        return None;
    }
    let center = world.w_axis.truncate();
    let half = world.x_axis.truncate().abs()
        + world.y_axis.truncate().abs()
        + world.z_axis.truncate().abs();
    let (min, max) = (center - half, center + half);
    (min.is_finite() && max.is_finite()).then_some(DecalProjection {
        world,
        center,
        min,
        max,
    })
}

pub(super) fn in_simulation_range(draw: &VfxDecalDraw, elapsed_sec: f32, camera: Vec3) -> bool {
    const RANGE: f32 = 72.0;
    // Keep spawning near the emitter even while its pool is empty.
    let can_spawn_near =
        |origin: Vec3| origin.distance_squared(camera) <= (RANGE + draw.bound_radius).powi(2);
    if can_spawn_near(draw.world_origin) {
        return true;
    }
    let world = eval_emitter_world(draw.base_world, &draw.desc, &draw.pool);
    if can_spawn_near(world.w_axis.truncate()) {
        return true;
    }
    let near = |p: Option<&SimulatedParticle>| {
        let (frame, _) = particle_frame(&draw.desc, p, elapsed_sec, draw.phase);
        projection(draw, world, p, frame)
            .is_some_and(|projector| projector.within_distance(camera, RANGE))
    };
    if draw.pool.is_persistent {
        near(None)
    } else {
        draw.pool.particles.iter().any(|p| near(Some(p)))
    }
}
