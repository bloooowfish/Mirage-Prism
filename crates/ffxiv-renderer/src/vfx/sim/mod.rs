mod spawn;
mod step;

#[cfg(test)]
pub(crate) use spawn::sample_simple_injection;

use std::collections::VecDeque;

use glam::{EulerRot, Mat4, Vec3};

use crate::assets::avfx::{AvfxEmitterParams, AvfxParticleDesc};

pub const VFX_SIM_HZ: f32 = 60.0;
pub const VFX_FIXED_DT: f32 = 1.0 / VFX_SIM_HZ;
pub const VFX_AVFX_FPS: f32 = 30.0;
pub const MAX_POOL_PER_EMITTER: usize = 48;
pub const MAX_TRAIL_POINTS: usize = 32;

#[derive(Clone, Debug)]
pub struct SimulatedParticle {
    pub age_sec: f32,
    pub(crate) emitter_frame_at_birth: f32,
    pub life_sec: f32,
    pub pos_local: Vec3,
    pub vel_local: Vec3,
    pub rot: Vec3,
    pub ang_vel: Vec3,
    pub scale_mul: f32,
    pub scale_mul_y: f32,
    pub seed: u32,
    /// Monotonic within an emitter, including after evicting older live particles.
    pub spawn_order: u64,
    pub trail: VecDeque<Vec3>,
}

#[derive(Clone, Debug)]
pub struct EmitterPoolState {
    pub particles: Vec<SimulatedParticle>,
    pub emitter_age_frames: f32,
    pub spawn_accum_frames: f32,
    pub rng_state: u32,
    pub is_persistent: bool,
    pub keep_trail: bool,
    pub fallback_count: u8,
    pub has_ptcl_pos_curve: bool,
    pub sleeping: bool,
    pub total_ticks: u64,
    next_spawn_order: u64,
}

impl SimulatedParticle {
    /// Retail advances particle curves by nominal life / actual life (0x1403CE620, 0x1403B0380).
    pub(crate) fn authored_frame(&self, desc: &AvfxParticleDesc) -> f32 {
        if desc.resolved.emit_override_life.is_some()
            && desc.curves.life_frames > 0.
            && self.life_sec > 0.
        {
            (self.age_sec / self.life_sec).clamp(0., 1.) * desc.curves.life_frames
        } else {
            self.age_sec * VFX_AVFX_FPS
        }
    }
}

impl EmitterPoolState {
    pub(super) fn color_sample(
        &self,
        particle: Option<&SimulatedParticle>,
    ) -> crate::assets::avfx::ColorSample {
        crate::assets::avfx::ColorSample {
            seed: particle.map_or(self.rng_state, |p| p.seed),
            tick: self.total_ticks as u32,
        }
    }

    pub(super) fn parent_tint(
        &self,
        desc: &AvfxParticleDesc,
        mut tint: [f32; 4],
        particle: Option<&SimulatedParticle>,
    ) -> [f32; 4] {
        use crate::assets::avfx::ColorInheritance;
        let mut elapsed = self.total_ticks as f32 * (VFX_FIXED_DT * VFX_AVFX_FPS);
        for (index, source) in desc.resolved.parent_colors.iter().enumerate() {
            let frame = match (index, source.mode) {
                (0, ColorInheritance::AtBirth) => {
                    let age = particle.map_or(elapsed, |p| {
                        p.age_sec * VFX_AVFX_FPS - desc.resolved.initial_age_frames
                    });
                    elapsed = (elapsed - age).max(0.);
                    particle.map_or(source.start, |p| p.emitter_frame_at_birth)
                }
                (0, _) => self.emitter_age_frames,
                (_, ColorInheritance::AtBirth) => {
                    // Resolved child emitters are created with the effect instance.
                    elapsed = 0.;
                    source.frame_at(elapsed)
                }
                _ => source.frame_at(elapsed),
            };
            source.modulate(&mut tint, frame);
        }
        tint
    }

    pub fn set_sleeping(&mut self, sleeping: bool) {
        self.sleeping = sleeping;
    }

    pub(super) fn next_u32(&mut self) -> u32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        if x == 0 {
            x = 0x6C8E_9CF5;
        }
        self.rng_state = x;
        x
    }

    pub(super) fn next_unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

pub fn eval_ptcl_pos_offset(desc: &AvfxParticleDesc, frame: f32) -> Vec3 {
    Vec3::new(
        desc.curves.pos[0]
            .eval(frame, desc.render.offset[0])
            .clamp(-4.0, 4.0),
        desc.curves.pos[1]
            .eval(frame, desc.render.offset[1])
            .clamp(-4.0, 4.0),
        desc.curves.pos[2]
            .eval(frame, desc.render.offset[2])
            .clamp(-4.0, 4.0),
    )
}

pub fn eval_emit_transform(
    emit: &AvfxEmitterParams,
    fallback_offset: [f32; 3],
    fallback_rot: [f32; 3],
    fallback_scale: [f32; 3],
    frame: f32,
) -> Mat4 {
    let has_pos = emit.pos_curves.iter().any(|c| !c.keys.is_empty());
    let has_rot = emit.rot_curves.iter().any(|c| !c.keys.is_empty());
    let has_scl = emit.scl_curves.iter().any(|c| !c.keys.is_empty());
    let px = if has_pos {
        emit.pos_curves[0]
            .eval(frame, fallback_offset[0])
            .clamp(-4.0, 4.0)
    } else {
        fallback_offset[0]
    };
    let py = if has_pos {
        emit.pos_curves[1]
            .eval(frame, fallback_offset[1])
            .clamp(-4.0, 4.0)
    } else {
        fallback_offset[1]
    };
    let pz = if has_pos {
        emit.pos_curves[2]
            .eval(frame, fallback_offset[2])
            .clamp(-4.0, 4.0)
    } else {
        fallback_offset[2]
    };
    let rx = if has_rot {
        emit.rot_curves[0].eval(frame, fallback_rot[0])
    } else {
        fallback_rot[0]
    };
    let ry = if has_rot {
        emit.rot_curves[1].eval(frame, fallback_rot[1])
    } else {
        fallback_rot[1]
    };
    let rz = if has_rot {
        emit.rot_curves[2].eval(frame, fallback_rot[2])
    } else {
        fallback_rot[2]
    };
    let sx = if has_scl {
        emit.scl_curves[0]
            .eval(frame, fallback_scale[0])
            .abs()
            .clamp(0.05, 6.0)
    } else {
        fallback_scale[0]
    };
    let sy = if has_scl {
        emit.scl_curves[1]
            .eval(frame, fallback_scale[1])
            .abs()
            .clamp(0.05, 6.0)
    } else {
        fallback_scale[1]
    };
    let sz = if has_scl {
        emit.scl_curves[2]
            .eval(frame, fallback_scale[2])
            .abs()
            .clamp(0.05, 6.0)
    } else {
        fallback_scale[2]
    };
    Mat4::from_translation(Vec3::new(px, py, pz))
        * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
        * Mat4::from_scale(Vec3::new(sx, sy, sz))
}

#[derive(Clone, Debug, Default)]
pub struct VfxClock {
    pub sim_tick: u64,
    pub last_elapsed_sec: f32,
}

impl VfxClock {
    pub fn ticks_to_advance(&mut self, elapsed_sec: f32) -> (u32, bool) {
        let clamped_elapsed = elapsed_sec.max(0.0);
        if clamped_elapsed + 1e-4 < self.last_elapsed_sec {
            self.last_elapsed_sec = clamped_elapsed;
            self.sim_tick = (clamped_elapsed * VFX_SIM_HZ + 1e-4).floor() as u64;
            return (0, true);
        }
        self.last_elapsed_sec = clamped_elapsed;
        let target_tick = (clamped_elapsed * VFX_SIM_HZ + 1e-4).floor() as u64;
        if target_tick <= self.sim_tick {
            return (0, false);
        }
        let delta = (target_tick - self.sim_tick).min(8) as u32;
        self.sim_tick = target_tick;
        (delta, false)
    }
}

pub(super) fn eval_trail_sample(
    desc: &AvfxParticleDesc,
    raw_local: Vec3,
    emit_age_frames: f32,
) -> Vec3 {
    eval_emit_transform(
        &desc.resolved.emit,
        desc.resolved.emit_offset,
        desc.resolved.emit_rot,
        desc.resolved.emit_scale,
        emit_age_frames,
    )
    .transform_point3(raw_local)
}
