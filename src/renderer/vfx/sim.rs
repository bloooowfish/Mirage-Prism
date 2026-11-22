use std::collections::VecDeque;

use glam::{EulerRot, Mat4, Vec3};

use crate::assets::avfx::{AvfxEmitterParams, AvfxParticleDesc, AvfxParticleKind};

pub const VFX_SIM_HZ: f32 = 60.0;
pub const VFX_FIXED_DT: f32 = 1.0 / VFX_SIM_HZ;
pub const VFX_AVFX_FPS: f32 = 30.0;
pub const MAX_POOL_PER_EMITTER: usize = 24;
pub const MAX_TRAIL_POINTS: usize = 32;

#[derive(Clone, Debug)]
pub struct SimulatedParticle {
    pub age_sec: f32,
    pub life_sec: f32,
    pub pos_local: Vec3,
    pub vel_local: Vec3,
    pub rot: Vec3,
    pub ang_vel: Vec3,
    pub scale_mul: f32,
    pub seed: u32,
    pub sub_index: u8,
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
    next_sub_index: u8,
}

impl EmitterPoolState {
    pub fn new(desc: &AvfxParticleDesc, fallback_count: u8, seed: u32) -> Self {
        let effective_life = desc.emit_override_life.unwrap_or(desc.life_frames);
        let has_timed_spawn = !desc.emit.create_interval.keys.is_empty();
        let is_persistent = effective_life <= 1.0
            || (!has_timed_spawn
                && matches!(
                    desc.kind,
                    AvfxParticleKind::Model { .. }
                        | AvfxParticleKind::Decal { .. }
                        | AvfxParticleKind::DecalRing { .. }
                        | AvfxParticleKind::Laser
                        | AvfxParticleKind::Disc
                ));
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
            next_sub_index: 0,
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
                    life_sec,
                    pos_local: Vec3::ZERO,
                    vel_local: Vec3::ZERO,
                    rot: Vec3::ZERO,
                    ang_vel: Vec3::ZERO,
                    scale_mul: 1.0,
                    seed: s,
                    sub_index: sub_i,
                    trail,
                });
            }
        } else {
            // Pre-seed immediately and warm up so frame 0 / `--frames N` enters steady flow.
            state.spawn_burst(desc, 1);
            let life_ticks = (effective_life * 2.0).round().clamp(30.0, 240.0) as u32;
            let warmup_ticks = life_ticks.max(90);
            for _ in 0..warmup_ticks {
                state.step_one_tick(desc);
            }
            if state.particles.is_empty() {
                state.spawn_burst(desc, 1);
            }
        }
        state.total_ticks = 0;
        state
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
            self.emitter_age_frames =
                desc.emit.loop_start + (self.emitter_age_frames - loop_end).rem_euclid(loop_end - desc.emit.loop_start.min(loop_end - 1.0));
        }

        let g_emit = desc.emit.gravity.eval(self.emitter_age_frames, 0.0);
        let ars_emit = desc.emit.air_resistance.eval(self.emitter_age_frames, 0.0);
        let max_trail = desc
            .geom
            .point_count
            .clamp(4, MAX_TRAIL_POINTS as u16) as usize;
        let has_ptcl_pos = self.has_ptcl_pos_curve;
        let keep_trail = self.keep_trail;

        for p in &mut self.particles {
            p.age_sec += dt;
            if !self.is_persistent {
                let p_frame = p.age_sec * VFX_AVFX_FPS;
                let g = (g_emit + desc.ptcl_gravity.eval(p_frame, 0.0)).clamp(-20.0, 20.0);
                let drag =
                    (ars_emit + desc.ptcl_air_resistance.eval(p_frame, 0.0)).clamp(0.0, 12.0);
                p.vel_local.y -= g * dt;
                p.vel_local *= (1.0 - drag * dt).max(0.0);
                p.pos_local += p.vel_local * dt;
                p.rot += p.ang_vel * dt;
            } else if p.life_sec > 0.0 && p.age_sec >= p.life_sec {
                p.age_sec = p.age_sec.rem_euclid(p.life_sec);
            }

            if keep_trail {
                let p_frame = p.age_sec * VFX_AVFX_FPS;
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

        self.particles.retain(|p| p.age_sec < p.life_sec);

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

        self.spawn_accum_frames += frames_per_tick;
        let mut spawns_left = 4;
        while self.spawn_accum_frames >= interval && spawns_left > 0 {
            self.spawn_accum_frames -= interval;
            spawns_left -= 1;
            if self.next_unit() * 100.0 <= desc.emit.create_prob.clamp(0.0, 100.0) {
                self.spawn_burst(desc, burst);
            }
        }
        if self.particles.is_empty() {
            self.spawn_burst(desc, 1);
        }
    }

    fn spawn_burst(&mut self, desc: &AvfxParticleDesc, count: usize) {
        let effective_life = desc.emit_override_life.unwrap_or(desc.life_frames).max(4.0);
        let life_sec = effective_life / VFX_AVFX_FPS;
        let ef = self.emitter_age_frames;

        for _ in 0..count {
            if self.particles.len() >= MAX_POOL_PER_EMITTER {
                if self.is_persistent {
                    break;
                }
                self.particles.remove(0);
            }
            let r0 = self.next_unit();
            let r1 = self.next_unit();
            let r2 = self.next_unit();
            let r3 = self.next_unit();
            let seed = self.next_u32();

            let rad = desc.emit.radius.eval(ef, 0.0).abs().clamp(0.0, 4.0);
            let len = desc.emit.length.eval(ef, 0.0).abs().clamp(0.0, 4.0);
            let spd_base = desc.emit.inject_speed.eval(ef, 0.0);
            let spd_rand = desc.emit.inject_speed_rand.eval(ef, 0.0).abs();
            let speed = (spd_base + spd_rand * (r3 - 0.5)).clamp(-12.0, 12.0);
            let cone_angle = desc.emit.inject_angle.eval(ef, 0.25).clamp(0.0, std::f32::consts::PI);

            let azimuth = r0 * std::f32::consts::TAU;
            let (sin_a, cos_a) = azimuth.sin_cos();
            let ring_r = rad * r1.sqrt();

            let (spawn_pos, dir) = match desc.emit.emitter_variety {
                // Cone / ConeModel
                1 | 2 => {
                    let pos = Vec3::new(cos_a * ring_r, 0.0, sin_a * ring_r);
                    let tilt = cone_angle * r2;
                    let (st, ct) = tilt.sin_cos();
                    let d = Vec3::new(cos_a * st, ct, sin_a * st).normalize_or(Vec3::Y);
                    (pos, d)
                }
                // Sphere / SphereModel
                3 => {
                    let z = 1.0 - 2.0 * r1;
                    let xy = (1.0 - z * z).max(0.0).sqrt();
                    let unit = Vec3::new(xy * cos_a, z, xy * sin_a).normalize_or(Vec3::Y);
                    (unit * (rad * r2.cbrt()), unit)
                }
                // CylinderModel
                4 => {
                    let y = (r2 - 0.5) * len.max(0.1);
                    let pos = Vec3::new(cos_a * ring_r, y, sin_a * ring_r);
                    let d = Vec3::new(cos_a, 0.35, sin_a).normalize_or(Vec3::Y);
                    (pos, d)
                }
                // Point / Model
                _ => {
                    let pos = if rad > 1e-4 {
                        Vec3::new(cos_a * ring_r, (r2 - 0.5) * rad * 0.35, sin_a * ring_r)
                    } else {
                        Vec3::ZERO
                    };
                    let tilt = cone_angle * r2;
                    let (st, ct) = tilt.sin_cos();
                    let d = Vec3::new(cos_a * st, ct, sin_a * st).normalize_or(Vec3::Y);
                    (pos, d)
                }
            };

            let mut vel = dir * speed;
            // Subtle deterministic buoyancy if non-curve particle has neither velocity nor Ptcl.Pos keys
            if vel.length_squared() < 1e-5 && !self.has_ptcl_pos_curve && rad < 1e-4 {
                vel = Vec3::new((r0 - 0.5) * 0.08, 0.14 + r1 * 0.10, (r2 - 0.5) * 0.08);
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

            let sub_index = self.next_sub_index;
            self.next_sub_index = self.next_sub_index.wrapping_add(1);

            self.particles.push(SimulatedParticle {
                age_sec: 0.0,
                life_sec,
                pos_local: spawn_pos,
                vel_local: vel,
                rot: Vec3::ZERO,
                ang_vel: Vec3::new(0.0, 0.0, (r1 - 0.5) * 0.6),
                scale_mul: (0.88 + 0.24 * r2).clamp(0.5, 1.5),
                seed,
                sub_index,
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

pub fn eval_ptcl_pos_offset(desc: &AvfxParticleDesc, frame: f32) -> Vec3 {
    Vec3::new(
        desc.pos_curves[0].eval(frame, desc.offset[0]).clamp(-4.0, 4.0),
        desc.pos_curves[1].eval(frame, desc.offset[1]).clamp(-4.0, 4.0),
        desc.pos_curves[2].eval(frame, desc.offset[2]).clamp(-4.0, 4.0),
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
        emit.pos_curves[0].eval(frame, fallback_offset[0]).clamp(-4.0, 4.0)
    } else {
        fallback_offset[0]
    };
    let py = if has_pos {
        emit.pos_curves[1].eval(frame, fallback_offset[1]).clamp(-4.0, 4.0)
    } else {
        fallback_offset[1]
    };
    let pz = if has_pos {
        emit.pos_curves[2].eval(frame, fallback_offset[2]).clamp(-4.0, 4.0)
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
    if desc.emit.sub_emitter_depth == 0 {
        eval_emit_transform(
            &desc.emit,
            desc.emit_offset,
            desc.emit_rot,
            desc.emit_scale,
            emit_age_frames,
        )
        .transform_point3(raw_local)
    } else {
        raw_local
    }
}
