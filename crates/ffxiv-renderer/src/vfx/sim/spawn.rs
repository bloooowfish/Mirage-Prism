use std::collections::VecDeque;

use glam::Vec3;

use super::{
    EmitterPoolState, MAX_POOL_PER_EMITTER, SimulatedParticle, VFX_AVFX_FPS, eval_ptcl_pos_offset,
    eval_trail_sample,
};
use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind, AvfxSimpleParticle};

impl EmitterPoolState {
    pub fn new(desc: &AvfxParticleDesc, fallback_count: u8, seed: u32) -> Self {
        let has_simple = desc.simple.is_some();
        let effective_life = desc
            .simple
            .as_ref()
            .map(|s| s.life_frames)
            .unwrap_or_else(|| {
                desc.resolved
                    .emit_override_life
                    .unwrap_or(desc.curves.life_frames)
            });
        let emit = &desc.resolved.emit;
        let has_timed_spawn = !emit.create_interval.keys.is_empty();
        let is_persistent = !has_simple
            && !desc.resolved.spawn_on_start
            && ((effective_life <= 1.0 && desc.curves.life_frames <= 1.0)
                || (!has_timed_spawn
                    && matches!(
                        desc.kind,
                        AvfxParticleKind::Model { .. }
                            | AvfxParticleKind::Decal { .. }
                            | AvfxParticleKind::DecalRing { .. }
                            | AvfxParticleKind::Laser
                            | AvfxParticleKind::Disc
                    )));
        let keep_trail = desc.kind == AvfxParticleKind::Polyline;
        let has_ptcl_pos_curve = desc.curves.pos.iter().any(|c| !c.keys.is_empty());
        let clean_count = fallback_count.clamp(1, MAX_POOL_PER_EMITTER as u8);
        let start_frame = if is_persistent {
            let steady = if emit.loop_end > emit.loop_start {
                (emit.loop_start + emit.loop_end) * 0.5
            } else {
                120.0
            };
            emit.start_frame.max(steady)
        } else {
            emit.start_frame.max(0.0)
        };

        let mut state = Self {
            particles: Vec::with_capacity(usize::from(clean_count).min(MAX_POOL_PER_EMITTER)),
            emitter_age_frames: start_frame,
            spawn_accum_frames: 0.0,
            rng_state: if seed == 0 { 0x9E37_79B9 } else { seed },
            is_persistent,
            keep_trail,
            fallback_count: clean_count,
            has_ptcl_pos_curve,
            sleeping: false,
            total_ticks: 0,
            next_spawn_order: 0,
        };

        if is_persistent {
            state.populate_persistent_pool(desc, effective_life, clean_count, start_frame);
        } else if desc.resolved.spawn_on_start && !has_simple {
            // ItPr.CrTm=1 is dispatched once on emitter creation, separately from CrI ticks.
            for _ in 0..desc.resolved.emit_count {
                let roll = ((state.next_u32() & 0xffff) * 100) >> 16;
                if (roll as f32) < emit.create_prob {
                    state.spawn_burst(desc, 1);
                }
            }
            // ItPr.StFr is the new child's initial age (0x1403CE620).
            for p in &mut state.particles {
                p.age_sec = desc.resolved.initial_age_frames / VFX_AVFX_FPS;
            }
        } else if desc.simple.as_ref().is_some_and(|s| !s.create_new) {
            // Retail `bCrN == 0`: finite one-shot pool without continuous respawn.
            if emit.timeline_start_frame <= 0.0 {
                state.spawn_burst(desc, 1);
            }
        } else {
            state.warmup_continuous_pool(desc, effective_life);
        }
        state.total_ticks = 0;
        state
    }

    fn populate_persistent_pool(
        &mut self,
        desc: &AvfxParticleDesc,
        effective_life: f32,
        clean_count: u8,
        start_frame: f32,
    ) {
        let life_sec = if effective_life > 1.0 {
            effective_life / VFX_AVFX_FPS
        } else if desc.curves.loop_end_frames > 1.0 {
            desc.curves.loop_end_frames / VFX_AVFX_FPS
        } else {
            4.0
        };
        for sub_i in 0..clean_count {
            let stagger = f32::from(sub_i) / f32::from(clean_count.max(1));
            let s = self.next_u32();
            let mut trail = VecDeque::new();
            if self.keep_trail {
                let p0 = eval_ptcl_pos_offset(desc, stagger * life_sec * VFX_AVFX_FPS);
                trail.push_back(eval_trail_sample(desc, p0, start_frame));
            }
            self.particles.push(SimulatedParticle {
                age_sec: stagger * life_sec,
                emitter_frame_at_birth: start_frame,
                life_sec,
                pos_local: Vec3::ZERO,
                vel_local: Vec3::ZERO,
                rot: Vec3::ZERO,
                ang_vel: Vec3::ZERO,
                scale_mul: 1.0,
                scale_mul_y: 1.0,
                seed: s,
                spawn_order: u64::from(sub_i),
                trail,
            });
        }
    }

    fn warmup_continuous_pool(&mut self, desc: &AvfxParticleDesc, effective_life: f32) {
        // Pre-seed immediately and warm up so frame 0 / `--frames N` enters steady flow.
        if desc.resolved.emit.timeline_start_frame <= 0.0 {
            self.spawn_burst(desc, 1);
        }
        let warmup_ticks = if let Some(smpl) = &desc.simple {
            let cap = f32::from(smpl.create_count.clamp(1, MAX_POOL_PER_EMITTER as u16));
            let mean_iv = smpl.create_interval.max(1.0) + 0.5 * smpl.create_interval_rand.max(0.0);
            let per_burst = f32::from(smpl.create_interval_count.clamp(1, 6));
            let fill_frames = (cap / per_burst) * mean_iv;
            ((fill_frames + effective_life) * 2.0)
                .ceil()
                .clamp(90.0, 640.0) as u32
        } else {
            let life_ticks = (effective_life * 2.0).round().clamp(30.0, 240.0) as u32;
            life_ticks.max(90)
        };
        for _ in 0..warmup_ticks {
            self.step_one_tick(desc);
        }
        let expired_timeline = desc
            .resolved
            .emit
            .timeline_end_frame
            .is_some_and(|end| self.emitter_age_frames >= end);
        if self.particles.is_empty() && !expired_timeline {
            self.spawn_burst(desc, 1);
        }
    }

    /// Creates a scene emitter pool and pre-warms infinite-life (`Life.Val < 0`) startup
    /// particles (e.g. lantern glow `igene_0776au.avfx`) into their steady-state ramp while
    /// keeping `EmitterPoolState::new` faithful to `ItPr.StFr` at creation time.
    pub fn new_prewarmed(desc: &AvfxParticleDesc, fallback_count: u8, seed: u32) -> Self {
        let mut state = Self::new(desc, fallback_count, seed);
        if desc.resolved.spawn_on_start
            && desc.simple.is_none()
            && state.particles.iter().any(|p| p.life_sec.is_infinite())
        {
            for _ in 0..90 {
                state.step_one_tick(desc);
            }
            state.total_ticks = 0;
        }
        state
    }

    pub(super) fn spawn_burst(&mut self, desc: &AvfxParticleDesc, count: usize) {
        if let Some(smpl) = &desc.simple {
            self.spawn_simple_burst(smpl, count);
        } else {
            self.spawn_standard_burst(desc, count);
        }
    }

    fn spawn_simple_burst(&mut self, smpl: &AvfxSimpleParticle, count: usize) {
        let pool_cap = usize::from(smpl.create_count).clamp(1, MAX_POOL_PER_EMITTER);
        for _ in 0..count {
            if !smpl.create_new && self.next_spawn_order >= pool_cap as u64 {
                break;
            }
            if self.particles.len() >= pool_cap {
                break;
            }
            let particle = self.create_simple_particle(smpl, 0.0);
            self.particles.push(particle);
        }
    }

    pub(super) fn create_simple_particle(
        &mut self,
        smpl: &AvfxSimpleParticle,
        initial_age_sec: f32,
    ) -> SimulatedParticle {
        let life_sec = smpl.life_frames.max(2.0) / VFX_AVFX_FPS;
        let lo_v = smpl.vel_min.min(smpl.vel_max);
        let hi_v = smpl.vel_min.max(smpl.vel_max);
        let sx0 = smpl.scale_rand_x[0].min(smpl.scale_rand_x[1]);
        let sx1 = smpl.scale_rand_x[0].max(smpl.scale_rand_x[1]);
        let sy0 = smpl.scale_rand_y[0].min(smpl.scale_rand_y[1]);
        let sy1 = smpl.scale_rand_y[0].max(smpl.scale_rand_y[1]);
        let r_pos = [self.next_unit(), self.next_unit(), self.next_unit()];
        let r_speed = self.next_unit();
        let r_dir = [self.next_unit(), self.next_unit()];
        let r_sx = self.next_unit();
        let r_sy = self.next_unit();
        let r_rot = self.next_unit();
        let r_ang = self.next_unit();
        let seed = self.next_u32();
        let spawn_order = self.next_spawn_order;
        self.next_spawn_order = self.next_spawn_order.saturating_add(1);
        // Retail `MODEL_INJECT` (`0x1403E5D89`) cycles `Modl[IJMN].VEmt` vertices round-robin.
        let vert_idx = spawn_order as usize;

        let (mut spawn_pos, dir) = sample_simple_injection(smpl, r_pos, r_dir, vert_idx);
        let speed = (lo_v + (hi_v - lo_v) * r_speed) * VFX_AVFX_FPS;
        let vel = dir * speed;
        if initial_age_sec > 0.0 {
            let init_f = initial_age_sec * VFX_AVFX_FPS;
            spawn_pos += vel * initial_age_sec + 0.5 * Vec3::from(smpl.gravity) * (init_f * init_f);
        }
        // Retail `SMPL_SPAWN` (`0x1403E6A0D..0x1403E6B87`): `RIZ + [-RBZ, +RBZ]`, `RAZ + [-RVZ, +RVZ]`.
        let rot_z = smpl.rot_init_z + (r_rot * 2.0 - 1.0) * smpl.rot_begin_z;
        let ang_vel_z = (smpl.rot_add_z + (r_ang * 2.0 - 1.0) * smpl.rot_vel_z) * VFX_AVFX_FPS;
        let scale_mul = (sx0 + (sx1 - sx0) * r_sx).clamp(0.1, 4.0);
        let scale_mul_y = if smpl.scale_rand_link {
            scale_mul
        } else {
            (sy0 + (sy1 - sy0) * r_sy).clamp(0.1, 4.0)
        };

        SimulatedParticle {
            age_sec: initial_age_sec,
            emitter_frame_at_birth: self.emitter_age_frames,
            life_sec,
            pos_local: spawn_pos,
            vel_local: vel,
            rot: Vec3::new(0.0, 0.0, rot_z),
            ang_vel: Vec3::new(0.0, 0.0, ang_vel_z),
            scale_mul,
            scale_mul_y,
            seed,
            spawn_order,
            trail: VecDeque::new(),
        }
    }

    fn spawn_standard_burst(&mut self, desc: &AvfxParticleDesc, count: usize) {
        let ef = self.emitter_age_frames;
        for _ in 0..count {
            if self.particles.len() >= MAX_POOL_PER_EMITTER {
                if self.is_persistent {
                    break;
                }
                self.particles.remove(0);
            }
            let r = [
                self.next_unit(),
                self.next_unit(),
                self.next_unit(),
                self.next_unit(),
            ];
            let seed = self.next_u32();
            let life_sec = physical_life_frames(desc, seed) / VFX_AVFX_FPS;
            let (spawn_pos, dir, speed, rad) = sample_standard_emission(desc, ef, r);

            let mut vel = dir * speed;
            // Subtle deterministic buoyancy only for continuous-stream emitters without velocity or Ptcl.Pos keys.
            // Startup-anchored (`spawn_on_start`) particles (e.g. lantern halos) stay at their authored origin.
            if !desc.resolved.spawn_on_start
                && vel.length_squared() < 1e-5
                && !self.has_ptcl_pos_curve
                && rad < 1e-4
                && desc.resolved.emit.model_positions.is_empty()
            {
                vel = Vec3::new((r[0] - 0.5) * 0.08, 0.14 + r[1] * 0.10, (r[2] - 0.5) * 0.08);
            }

            let mut trail = VecDeque::new();
            if self.keep_trail {
                let p0 = spawn_pos
                    + if self.has_ptcl_pos_curve {
                        eval_ptcl_pos_offset(desc, 0.0)
                    } else {
                        Vec3::ZERO
                    };
                trail.push_back(p0);
            }

            let spawn_order = self.next_spawn_order;
            self.next_spawn_order = self.next_spawn_order.saturating_add(1);

            let scale_mul = if desc.resolved.spawn_on_start
                || !matches!(desc.kind, AvfxParticleKind::Billboard)
            {
                1.0
            } else {
                (0.88 + 0.24 * r[2]).clamp(0.5, 1.5)
            };

            self.particles.push(SimulatedParticle {
                age_sec: 0.0,
                emitter_frame_at_birth: self.emitter_age_frames,
                life_sec,
                pos_local: spawn_pos,
                vel_local: vel,
                rot: Vec3::ZERO,
                ang_vel: Vec3::ZERO,
                scale_mul,
                scale_mul_y: scale_mul,
                seed,
                spawn_order,
                trail,
            });
        }
    }
}

/// Computes local `(spawn_pos, unit_dir)` for a `Smpl` particle using retail `SIDT`/`SIPT` rules.
pub(crate) fn sample_simple_injection(
    smpl: &AvfxSimpleParticle,
    r_pos: [f32; 3],
    r_dir: [f32; 2],
    vert_idx: usize,
) -> (Vec3, Vec3) {
    let (base_pos, model_normal) = if !smpl.inject_positions.is_empty() {
        let vi = vert_idx % smpl.inject_positions.len();
        let pos = Vec3::from_array(smpl.inject_positions[vi]);
        let norm = smpl
            .inject_normals
            .get(vi)
            .copied()
            .map(Vec3::from_array)
            .unwrap_or(Vec3::Y)
            .normalize_or(Vec3::Y);
        (pos, norm)
    } else {
        (Vec3::ZERO, Vec3::Y)
    };

    let phi = r_dir[1] * std::f32::consts::TAU;
    let (sin_p, cos_p) = phi.sin_cos();
    let dir = match smpl.inject_dir_type {
        0 => {
            let cos_t = 1.0 - 2.0 * r_dir[0];
            let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
            Vec3::new(cos_p * sin_t, cos_t, sin_p * sin_t).normalize_or(Vec3::Y)
        }
        1 => {
            let lo_a = smpl.inject_rad[0].min(smpl.inject_rad[1]);
            let hi_a = smpl.inject_rad[0].max(smpl.inject_rad[1]);
            let c0 = lo_a.cos();
            let c1 = hi_a.cos();
            let y = c0 + (c1 - c0) * r_dir[0];
            let sin_t = (1.0 - y * y).max(0.0).sqrt();
            Vec3::new(cos_p * sin_t, y, sin_p * sin_t).normalize_or(Vec3::Y)
        }
        2 => Vec3::X,
        3 => Vec3::Y,
        4 => Vec3::Z,
        5 => model_normal,
        _ => {
            let lo_a = smpl.inject_rad[0].min(smpl.inject_rad[1]);
            let hi_a = smpl.inject_rad[0].max(smpl.inject_rad[1]);
            let tilt = lo_a + (hi_a - lo_a) * r_dir[0];
            let (st, ct) = tilt.sin_cos();
            Vec3::new(cos_p * st, ct, sin_p * st).normalize_or(Vec3::Y)
        }
    };

    let area = Vec3::from_array(smpl.area);
    let offset = if smpl.inject_dir_type == 1 && smpl.inject_pos_type == 0 {
        dir * area * r_pos[0]
    } else {
        Vec3::new(
            (r_pos[0] * 2.0 - 1.0) * area.x,
            (r_pos[1] * 2.0 - 1.0) * area.y,
            (r_pos[2] * 2.0 - 1.0) * area.z,
        )
    };
    (base_pos + offset, dir)
}

fn sample_standard_emission(
    desc: &AvfxParticleDesc,
    ef: f32,
    r: [f32; 4],
) -> (Vec3, Vec3, f32, f32) {
    let emit = &desc.resolved.emit;
    let rad = emit.radius.eval(ef, 0.0).abs().clamp(0.0, 4.0);
    let len = emit.length.eval(ef, 0.0).abs().clamp(0.0, 4.0);
    let spd_base = emit.inject_speed.eval(ef, 0.0);
    let spd_rand = emit.inject_speed_rand.eval(ef, 0.0).abs();
    let speed = (spd_base + spd_rand * (r[3] - 0.5)).clamp(-12.0, 12.0);
    let cone_angle = emit
        .inject_angle
        .eval(ef, 0.25)
        .clamp(0.0, std::f32::consts::PI);

    let azimuth = r[0] * std::f32::consts::TAU;
    let (sin_a, cos_a) = azimuth.sin_cos();
    let ring_r = rad * r[1].sqrt();

    let (spawn_pos, dir) = match emit.emitter_variety {
        // Cone / ConeModel
        1 | 2 => {
            let pos = Vec3::new(cos_a * ring_r, 0.0, sin_a * ring_r);
            let tilt = cone_angle * r[2];
            let (st, ct) = tilt.sin_cos();
            let d = Vec3::new(cos_a * st, ct, sin_a * st).normalize_or(Vec3::Y);
            (pos, d)
        }
        // Sphere / SphereModel
        3 => {
            let z = 1.0 - 2.0 * r[1];
            let xy = (1.0 - z * z).max(0.0).sqrt();
            let unit = Vec3::new(xy * cos_a, z, xy * sin_a).normalize_or(Vec3::Y);
            (unit * (rad * r[2].cbrt()), unit)
        }
        // CylinderModel
        4 => {
            let y = (r[2] - 0.5) * len.max(0.1);
            let pos = Vec3::new(cos_a * ring_r, y, sin_a * ring_r);
            let d = Vec3::new(cos_a, 0.35, sin_a).normalize_or(Vec3::Y);
            (pos, d)
        }
        // Model (`EVT=5`): emit from `Modl.VEmt` vertices + normals (e.g. Shower Stand steam)
        5 if !emit.model_positions.is_empty() => {
            let count = emit.model_positions.len();
            let idx = ((r[0] * count as f32) as usize).min(count - 1);
            let pos = Vec3::from_array(emit.model_positions[idx]);
            let normal = emit
                .model_normals
                .get(idx)
                .copied()
                .map(Vec3::from_array)
                .unwrap_or(Vec3::Y)
                .normalize_or(Vec3::Y);
            let d = if cone_angle > 1e-4 {
                let perp = normal.any_orthonormal_vector();
                let bitan = normal.cross(perp);
                let (st, ct) = (cone_angle * r[2]).sin_cos();
                (normal * ct + (perp * cos_a + bitan * sin_a) * st).normalize_or(Vec3::Y)
            } else {
                normal
            };
            (pos, d)
        }
        // Point / fallback
        _ => {
            let pos = if rad > 1e-4 {
                Vec3::new(cos_a * ring_r, (r[2] - 0.5) * rad * 0.35, sin_a * ring_r)
            } else {
                Vec3::ZERO
            };
            let tilt = cone_angle * r[2];
            let (st, ct) = tilt.sin_cos();
            let d = Vec3::new(cos_a * st, ct, sin_a * st).normalize_or(Vec3::Y);
            (pos, d)
        }
    };
    (spawn_pos, dir, speed, rad)
}

fn physical_life_frames(desc: &AvfxParticleDesc, seed: u32) -> f32 {
    let nominal_life = desc.curves.life_frames;
    // A negative nominal lifetime has no natural end (0x1403AFB40).
    if desc.resolved.spawn_on_start && nominal_life < 0. {
        return f32::INFINITY;
    }
    let Some(center) = desc.resolved.emit_override_life else {
        return if desc.resolved.spawn_on_start {
            nominal_life
        } else {
            nominal_life.max(4.)
        };
    };
    let radius = i64::from(desc.resolved.emit_override_variation);
    let offset = ((i64::from(seed & 0xffff) * (2 * radius + 1)) >> 16) - radius;
    let actual = center + offset as f32;
    if actual > 0. && nominal_life > 0. {
        actual
    } else {
        nominal_life.max(0.)
    }
}
