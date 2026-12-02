use std::collections::VecDeque;

use glam::{EulerRot, Mat4, Vec3};

use crate::assets::avfx::{
    AvfxEmitterParams, AvfxParticleDesc, AvfxParticleKind, AvfxSimpleParticle,
};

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
        if desc.emit_override_life.is_some() && desc.life_frames > 0. && self.life_sec > 0. {
            (self.age_sec / self.life_sec).clamp(0., 1.) * desc.life_frames
        } else {
            self.age_sec * VFX_AVFX_FPS
        }
    }
}

impl EmitterPoolState {
    pub fn new(desc: &AvfxParticleDesc, fallback_count: u8, seed: u32) -> Self {
        let has_simple = desc.simple.is_some();
        let effective_life = desc
            .simple
            .as_ref()
            .map(|s| s.life_frames)
            .unwrap_or_else(|| desc.emit_override_life.unwrap_or(desc.life_frames));
        let has_timed_spawn = !desc.emit.create_interval.keys.is_empty();
        let is_persistent = !has_simple
            && !desc.spawn_on_start
            && ((effective_life <= 1.0 && desc.life_frames <= 1.0)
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
        let has_ptcl_pos_curve = desc.pos_curves.iter().any(|c| !c.keys.is_empty());
        let clean_count = fallback_count.clamp(1, MAX_POOL_PER_EMITTER as u8);
        let start_frame = if is_persistent {
            let steady = if desc.emit.loop_end > desc.emit.loop_start {
                (desc.emit.loop_start + desc.emit.loop_end) * 0.5
            } else {
                120.0
            };
            desc.emit.start_frame.max(steady)
        } else {
            desc.emit.start_frame.max(0.0)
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
            let life_sec = if effective_life > 1.0 {
                effective_life / VFX_AVFX_FPS
            } else if desc.loop_end_frames > 1.0 {
                desc.loop_end_frames / VFX_AVFX_FPS
            } else {
                4.0
            };
            for sub_i in 0..clean_count {
                let stagger = f32::from(sub_i) / f32::from(clean_count.max(1));
                let s = state.next_u32();
                let mut trail = VecDeque::new();
                if keep_trail {
                    let p0 = eval_ptcl_pos_offset(desc, stagger * life_sec * VFX_AVFX_FPS);
                    trail.push_back(eval_trail_sample(desc, p0, start_frame));
                }
                state.particles.push(SimulatedParticle {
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
        } else if desc.spawn_on_start && !has_simple {
            // ItPr.CrTm=1 is dispatched once on emitter creation, separately from CrI ticks.
            for _ in 0..desc.emit_count {
                let roll = ((state.next_u32() & 0xffff) * 100) >> 16;
                if (roll as f32) < desc.emit.create_prob {
                    state.spawn_burst(desc, 1);
                }
            }
            // ItPr.StFr is the new child's initial age (0x1403CE620).
            for p in &mut state.particles {
                p.age_sec = desc.initial_age_frames / VFX_AVFX_FPS;
            }
        } else if desc.simple.as_ref().is_some_and(|s| !s.create_new) {
            // Retail `bCrN == 0`: finite one-shot pool without continuous respawn.
            if desc.emit.timeline_start_frame <= 0.0 {
                state.spawn_burst(desc, 1);
            }
        } else {
            // Pre-seed immediately and warm up so frame 0 / `--frames N` enters steady flow.
            if desc.emit.timeline_start_frame <= 0.0 {
                state.spawn_burst(desc, 1);
            }
            let warmup_ticks = if let Some(smpl) = &desc.simple {
                let cap = f32::from(smpl.create_count.clamp(1, MAX_POOL_PER_EMITTER as u16));
                let mean_iv =
                    smpl.create_interval.max(1.0) + 0.5 * smpl.create_interval_rand.max(0.0);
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
                state.step_one_tick(desc);
            }
            let expired_timeline = desc
                .emit
                .timeline_end_frame
                .is_some_and(|end| state.emitter_age_frames >= end);
            if state.particles.is_empty() && !expired_timeline {
                state.spawn_burst(desc, 1);
            }
        }
        state.total_ticks = 0;
        state
    }

    /// Creates a scene emitter pool and pre-warms infinite-life (`Life.Val < 0`) startup
    /// particles (e.g. lantern glow `igene_0776au.avfx`) into their steady-state ramp while
    /// keeping `EmitterPoolState::new` faithful to `ItPr.StFr` at creation time.
    pub fn new_prewarmed(desc: &AvfxParticleDesc, fallback_count: u8, seed: u32) -> Self {
        let mut state = Self::new(desc, fallback_count, seed);
        if desc.spawn_on_start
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
        for (index, source) in desc.parent_colors.iter().enumerate() {
            let frame = match (index, source.mode) {
                (0, ColorInheritance::AtBirth) => {
                    let age = particle.map_or(elapsed, |p| {
                        p.age_sec * VFX_AVFX_FPS - desc.initial_age_frames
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

    pub fn step_one_tick(&mut self, desc: &AvfxParticleDesc) {
        if self.sleeping {
            return;
        }
        self.total_ticks += 1;

        let dt = VFX_FIXED_DT;
        let frames_per_tick = VFX_AVFX_FPS * dt; // 0.5 AVFX frames per 60 Hz tick
        self.emitter_age_frames += frames_per_tick;
        let loop_end = desc.emit.loop_end;
        if loop_end > 1.0 && self.emitter_age_frames >= loop_end {
            self.emitter_age_frames = desc.emit.loop_start
                + (self.emitter_age_frames - loop_end)
                    .rem_euclid(loop_end - desc.emit.loop_start.min(loop_end - 1.0));
        }

        let g_emit = desc.emit.gravity.eval(self.emitter_age_frames, 0.0);
        let ars_emit = desc.emit.air_resistance.eval(self.emitter_age_frames, 0.0);
        let max_trail = desc.geom.point_count.clamp(4, MAX_TRAIL_POINTS as u16) as usize;
        let has_ptcl_pos = self.has_ptcl_pos_curve;
        let keep_trail = self.keep_trail;

        for p in &mut self.particles {
            p.age_sec += dt;
            if !self.is_persistent {
                if let Some(smpl) = &desc.simple {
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
                        p.pos_local += vel_per_frame * SUB_FRAMES
                            + g_per_f2 * ((age_frames + 0.5 * SUB_FRAMES) * SUB_FRAMES);
                        age_frames += SUB_FRAMES;
                    }
                    p.vel_local = vel_per_frame * VFX_AVFX_FPS;
                    p.rot += p.ang_vel * dt;
                } else {
                    let p_frame = p.authored_frame(desc);
                    let g = (g_emit + desc.ptcl_gravity.eval(p_frame, 0.0)).clamp(-20.0, 20.0);
                    let drag =
                        (ars_emit + desc.ptcl_air_resistance.eval(p_frame, 0.0)).clamp(0.0, 12.0);
                    p.vel_local.y -= g * dt;
                    p.vel_local *= (1.0 - drag * dt).max(0.0);
                    p.pos_local += p.vel_local * dt;
                    p.rot += p.ang_vel * dt;
                }
            } else if p.life_sec > 0.0 && p.age_sec >= p.life_sec {
                p.age_sec = p.age_sec.rem_euclid(p.life_sec);
            }

            if keep_trail {
                let p_frame = p.authored_frame(desc);
                let curve_off = if has_ptcl_pos {
                    eval_ptcl_pos_offset(desc, p_frame)
                } else {
                    Vec3::ZERO
                };
                let sample =
                    eval_trail_sample(desc, p.pos_local + curve_off, self.emitter_age_frames);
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
        }

        if self.is_persistent {
            return;
        }

        // CrTm creates the owner once; a Smpl owner keeps emitting its own CCnt/CrI/CrIC stream.
        // Retail stores that nested block at particle definition +536 (0x1403A65C1, 0x1403E1010).
        if desc.spawn_on_start && desc.simple.is_none() {
            if desc.loop_end_frames > desc.loop_start_frames {
                for p in &mut self.particles {
                    let seconds_per_frame = if p.life_sec.is_finite() && desc.life_frames > 0. {
                        p.life_sec / desc.life_frames
                    } else {
                        1. / VFX_AVFX_FPS
                    };
                    let end = desc.loop_end_frames * seconds_per_frame;
                    let start = desc.loop_start_frames * seconds_per_frame;
                    if p.age_sec >= end {
                        p.age_sec = start + (p.age_sec - end).rem_euclid(end - start);
                    }
                }
            }
            self.particles.retain(|p| p.age_sec <= p.life_sec);
            return;
        }
        let timeline_active = !desc
            .emit
            .timeline_end_frame
            .is_some_and(|end| self.emitter_age_frames >= end)
            && self.emitter_age_frames >= desc.emit.timeline_start_frame;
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
            if self.next_unit() * 100.0 <= desc.emit.create_prob.clamp(0.0, 100.0) {
                self.spawn_burst(desc, burst);
            }
        }
        if self.particles.is_empty() && desc.simple.as_ref().is_none_or(|s| s.create_new) {
            self.spawn_burst(desc, 1);
        }
    }

    fn compute_spawn_cadence(&mut self, desc: &AvfxParticleDesc) -> (f32, usize) {
        if let Some(smpl) = &desc.simple {
            let iv = (smpl.create_interval.max(1.0) + smpl.create_interval_rand * self.next_unit())
                .max(1.0);
            let cnt = usize::from(smpl.create_interval_count.clamp(1, 6));
            return (iv, cnt);
        }
        let effective_life = desc.emit_override_life.unwrap_or(desc.life_frames).max(4.0);
        let has_cri = !desc.emit.create_interval.keys.is_empty();
        let default_interval = if has_cri {
            desc.emit
                .create_interval
                .eval(self.emitter_age_frames, 8.0)
                .clamp(1.0, 180.0)
        } else {
            (effective_life / f32::from(self.fallback_count.max(1))).clamp(2.0, 90.0)
        };
        let cri_rand = desc
            .emit
            .create_interval_rand
            .eval(self.emitter_age_frames, 0.0)
            .abs();
        let interval = (default_interval + cri_rand * (self.next_unit() - 0.5)).max(1.0);

        let default_crc = if !desc.emit.create_count.keys.is_empty() {
            desc.emit
                .create_count
                .eval(self.emitter_age_frames, f32::from(self.fallback_count))
        } else if has_cri {
            f32::from(self.fallback_count.min(3))
        } else {
            1.0
        };
        let crc_rand = desc
            .emit
            .create_count_rand
            .eval(self.emitter_age_frames, 0.0)
            .abs();
        let burst = (default_crc + crc_rand * self.next_unit())
            .round()
            .clamp(1.0, 6.0) as usize;
        (interval, burst)
    }

    fn spawn_burst(&mut self, desc: &AvfxParticleDesc, count: usize) {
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

    fn create_simple_particle(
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
            if !desc.spawn_on_start
                && vel.length_squared() < 1e-5
                && !self.has_ptcl_pos_curve
                && rad < 1e-4
                && desc.emit.model_positions.is_empty()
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

            let scale_mul =
                if desc.spawn_on_start || !matches!(desc.kind, AvfxParticleKind::Billboard) {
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

    fn next_u32(&mut self) -> u32 {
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

    fn next_unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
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
    let rad = desc.emit.radius.eval(ef, 0.0).abs().clamp(0.0, 4.0);
    let len = desc.emit.length.eval(ef, 0.0).abs().clamp(0.0, 4.0);
    let spd_base = desc.emit.inject_speed.eval(ef, 0.0);
    let spd_rand = desc.emit.inject_speed_rand.eval(ef, 0.0).abs();
    let speed = (spd_base + spd_rand * (r[3] - 0.5)).clamp(-12.0, 12.0);
    let cone_angle = desc
        .emit
        .inject_angle
        .eval(ef, 0.25)
        .clamp(0.0, std::f32::consts::PI);

    let azimuth = r[0] * std::f32::consts::TAU;
    let (sin_a, cos_a) = azimuth.sin_cos();
    let ring_r = rad * r[1].sqrt();

    let (spawn_pos, dir) = match desc.emit.emitter_variety {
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
        5 if !desc.emit.model_positions.is_empty() => {
            let count = desc.emit.model_positions.len();
            let idx = ((r[0] * count as f32) as usize).min(count - 1);
            let pos = Vec3::from_array(desc.emit.model_positions[idx]);
            let normal = desc
                .emit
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

pub fn eval_ptcl_pos_offset(desc: &AvfxParticleDesc, frame: f32) -> Vec3 {
    Vec3::new(
        desc.pos_curves[0]
            .eval(frame, desc.offset[0])
            .clamp(-4.0, 4.0),
        desc.pos_curves[1]
            .eval(frame, desc.offset[1])
            .clamp(-4.0, 4.0),
        desc.pos_curves[2]
            .eval(frame, desc.offset[2])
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

fn eval_trail_sample(desc: &AvfxParticleDesc, raw_local: Vec3, emit_age_frames: f32) -> Vec3 {
    eval_emit_transform(
        &desc.emit,
        desc.emit_offset,
        desc.emit_rot,
        desc.emit_scale,
        emit_age_frames,
    )
    .transform_point3(raw_local)
}

fn physical_life_frames(desc: &AvfxParticleDesc, seed: u32) -> f32 {
    // A negative nominal lifetime has no natural end (0x1403AFB40).
    if desc.spawn_on_start && desc.life_frames < 0. {
        return f32::INFINITY;
    }
    let Some(center) = desc.emit_override_life else {
        return if desc.spawn_on_start {
            desc.life_frames
        } else {
            desc.life_frames.max(4.)
        };
    };
    let radius = i64::from(desc.emit_override_variation);
    let offset = ((i64::from(seed & 0xffff) * (2 * radius + 1)) >> 16) - radius;
    let actual = center + offset as f32;
    if actual > 0. && desc.life_frames > 0. {
        actual
    } else {
        desc.life_frames.max(0.)
    }
}
