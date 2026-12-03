use glam::Vec3;

use super::{
    EmitterPoolState, MAX_POOL_PER_EMITTER, MAX_TRAIL_POINTS, SimulatedParticle, VFX_AVFX_FPS,
    VFX_FIXED_DT, eval_ptcl_pos_offset, eval_trail_sample,
};
use crate::assets::avfx::{AvfxParticleDesc, AvfxSimpleParticle};

fn step_simple_substeps(p: &mut SimulatedParticle, smpl: &AvfxSimpleParticle, dt: f32) {
    // Retail `sub_1403F92F0` advances `Smpl` in fixed 0.1-AVFX-frame substeps
    // (`5` per 60Hz tick): `vel *= CA; pos += vel * 0.1;` (damping applies
    // per 0.1-frame substep, i.e. `CA^10` per AVFX frame).
    // Retail `sub_1403F99B0` adds gravity analytically without damping:
    // `+ 0.5 * CG * age_frames^2`. Integrating `CG * (a + 0.05) * 0.1`
    // across substeps telescopes identically to `0.5 * CG * age_frames^2`.
    const SUBSTEPS: usize = 5;
    const SUB_FRAMES: f32 = 0.1;
    let damp = Vec3::new(
        smpl.vel_damp[0].clamp(0.0, 1.0),
        smpl.vel_damp[1].clamp(0.0, 1.0),
        smpl.vel_damp[2].clamp(0.0, 1.0),
    );
    let g_per_f2 = Vec3::from(smpl.gravity);
    let mut age_frames = (p.age_sec - dt).max(0.0) * VFX_AVFX_FPS;
    let mut vel_per_frame = p.vel_local / VFX_AVFX_FPS;
    for _ in 0..SUBSTEPS {
        vel_per_frame *= damp;
        p.pos_local +=
            vel_per_frame * SUB_FRAMES + g_per_f2 * ((age_frames + 0.5 * SUB_FRAMES) * SUB_FRAMES);
        age_frames += SUB_FRAMES;
    }
    p.vel_local = vel_per_frame * VFX_AVFX_FPS;
    p.rot += p.ang_vel * dt;
}

fn update_particle_trail(
    p: &mut SimulatedParticle,
    desc: &AvfxParticleDesc,
    emitter_age_frames: f32,
    has_ptcl_pos: bool,
    max_trail: usize,
) {
    let p_frame = p.authored_frame(desc);
    let curve_off = if has_ptcl_pos {
        eval_ptcl_pos_offset(desc, p_frame)
    } else {
        Vec3::ZERO
    };
    let sample = eval_trail_sample(desc, p.pos_local + curve_off, emitter_age_frames);
    if p.trail
        .back()
        .is_none_or(|prev| prev.distance_squared(sample) > 1e-5)
    {
        p.trail.push_back(sample);
        while p.trail.len() > max_trail {
            p.trail.pop_front();
        }
    }
}

fn step_spawn_on_start_particles(particles: &mut Vec<SimulatedParticle>, desc: &AvfxParticleDesc) {
    if desc.curves.loop_end_frames > desc.curves.loop_start_frames {
        for p in &mut *particles {
            let seconds_per_frame = if p.life_sec.is_finite() && desc.curves.life_frames > 0. {
                p.life_sec / desc.curves.life_frames
            } else {
                1. / VFX_AVFX_FPS
            };
            let end = desc.curves.loop_end_frames * seconds_per_frame;
            let start = desc.curves.loop_start_frames * seconds_per_frame;
            if p.age_sec >= end {
                p.age_sec = start + (p.age_sec - end).rem_euclid(end - start);
            }
        }
    }
    particles.retain(|p| p.age_sec <= p.life_sec);
}

impl EmitterPoolState {
    pub fn step_one_tick(&mut self, desc: &AvfxParticleDesc) {
        if self.sleeping {
            return;
        }
        self.total_ticks += 1;

        let dt = VFX_FIXED_DT;
        let frames_per_tick = VFX_AVFX_FPS * dt; // 0.5 AVFX frames per 60 Hz tick
        self.emitter_age_frames += frames_per_tick;
        let emit = &desc.resolved.emit;
        let loop_end = emit.loop_end;
        if loop_end > 1.0 && self.emitter_age_frames >= loop_end {
            self.emitter_age_frames = emit.loop_start
                + (self.emitter_age_frames - loop_end)
                    .rem_euclid(loop_end - emit.loop_start.min(loop_end - 1.0));
        }

        self.step_particle_motion(desc, dt);
        if self.is_persistent {
            return;
        }

        // CrTm creates the owner once; a Smpl owner keeps emitting its own CCnt/CrI/CrIC stream.
        // Retail stores that nested block at particle definition +536 (0x1403A65C1, 0x1403E1010).
        if desc.resolved.spawn_on_start && desc.simple.is_none() {
            step_spawn_on_start_particles(&mut self.particles, desc);
            return;
        }
        let timeline_active = !emit
            .timeline_end_frame
            .is_some_and(|end| self.emitter_age_frames >= end)
            && self.emitter_age_frames >= emit.timeline_start_frame;
        if let Some(smpl) = &desc.simple
            && smpl.create_new
            && timeline_active
        {
            // Retail `sub_1403F92F0:99-118`: with `bCrN != 0`, expired slots immediately
            // respawn in place while `CrI`/`CrIC` continues filling remaining `CCnt` slots.
            let life_sec = smpl.life_frames.max(2.0) / VFX_AVFX_FPS;
            for idx in 0..self.particles.len() {
                if self.particles[idx].age_sec >= self.particles[idx].life_sec {
                    let excess = (self.particles[idx].age_sec - self.particles[idx].life_sec)
                        .rem_euclid(life_sec);
                    self.particles[idx] = self.create_simple_particle(smpl, excess);
                }
            }
        } else {
            self.particles.retain(|p| p.age_sec < p.life_sec);
        }
        if !timeline_active {
            return;
        }

        if let Some(smpl) = &desc.simple {
            let pool_cap = usize::from(smpl.create_count).clamp(1, MAX_POOL_PER_EMITTER);
            let done = if smpl.create_new {
                self.particles.len() >= pool_cap
            } else {
                self.next_spawn_order >= pool_cap as u64
            };
            if done {
                return;
            }
        }

        let (interval, burst) = self.compute_spawn_cadence(desc);
        self.spawn_accum_frames += frames_per_tick;
        let mut spawns_left = 4;
        while self.spawn_accum_frames >= interval && spawns_left > 0 {
            self.spawn_accum_frames -= interval;
            spawns_left -= 1;
            if self.next_unit() * 100.0 <= emit.create_prob.clamp(0.0, 100.0) {
                self.spawn_burst(desc, burst);
            }
        }
        if self.particles.is_empty() && desc.simple.as_ref().is_none_or(|s| s.create_new) {
            self.spawn_burst(desc, 1);
        }
    }

    fn step_particle_motion(&mut self, desc: &AvfxParticleDesc, dt: f32) {
        let g_emit = desc
            .resolved
            .emit
            .gravity
            .eval(self.emitter_age_frames, 0.0);
        let ars_emit = desc
            .resolved
            .emit
            .air_resistance
            .eval(self.emitter_age_frames, 0.0);
        let max_trail = desc.geom.point_count.clamp(4, MAX_TRAIL_POINTS as u16) as usize;
        let has_ptcl_pos = self.has_ptcl_pos_curve;
        let keep_trail = self.keep_trail;

        for p in &mut self.particles {
            p.age_sec += dt;
            if !self.is_persistent {
                if let Some(smpl) = &desc.simple {
                    step_simple_substeps(p, smpl, dt);
                } else {
                    let p_frame = p.authored_frame(desc);
                    let g = (g_emit + desc.curves.gravity.eval(p_frame, 0.0)).clamp(-20.0, 20.0);
                    let drag =
                        (ars_emit + desc.curves.air_resistance.eval(p_frame, 0.0)).clamp(0.0, 12.0);
                    p.vel_local.y -= g * dt;
                    p.vel_local *= (1.0 - drag * dt).max(0.0);
                    p.pos_local += p.vel_local * dt;
                    p.rot += p.ang_vel * dt;
                }
            } else if p.life_sec > 0.0 && p.age_sec >= p.life_sec {
                p.age_sec = p.age_sec.rem_euclid(p.life_sec);
            }

            if keep_trail {
                update_particle_trail(p, desc, self.emitter_age_frames, has_ptcl_pos, max_trail);
            }
        }
    }

    fn compute_spawn_cadence(&mut self, desc: &AvfxParticleDesc) -> (f32, usize) {
        if let Some(smpl) = &desc.simple {
            let iv = (smpl.create_interval.max(1.0) + smpl.create_interval_rand * self.next_unit())
                .max(1.0);
            let cnt = usize::from(smpl.create_interval_count.clamp(1, 6));
            return (iv, cnt);
        }
        let effective_life = desc
            .resolved
            .emit_override_life
            .unwrap_or(desc.curves.life_frames)
            .max(4.0);
        let emit = &desc.resolved.emit;
        let has_cri = !emit.create_interval.keys.is_empty();
        let default_interval = if has_cri {
            emit.create_interval
                .eval(self.emitter_age_frames, 8.0)
                .clamp(1.0, 180.0)
        } else {
            (effective_life / f32::from(self.fallback_count.max(1))).clamp(2.0, 90.0)
        };
        let cri_rand = emit
            .create_interval_rand
            .eval(self.emitter_age_frames, 0.0)
            .abs();
        let interval = (default_interval + cri_rand * (self.next_unit() - 0.5)).max(1.0);

        let default_crc = if !emit.create_count.keys.is_empty() {
            emit.create_count
                .eval(self.emitter_age_frames, f32::from(self.fallback_count))
        } else if has_cri {
            f32::from(self.fallback_count.min(3))
        } else {
            1.0
        };
        let crc_rand = emit
            .create_count_rand
            .eval(self.emitter_age_frames, 0.0)
            .abs();
        let burst = (default_crc + crc_rand * self.next_unit())
            .round()
            .clamp(1.0, 6.0) as usize;
        (interval, burst)
    }
}
