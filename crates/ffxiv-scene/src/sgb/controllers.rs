use glam::Quat;
use std::f32::consts::TAU;

/// Retail 30 fps frame-to-second conversion (`floor(frames * 1000 / 30) / 1000.0`).
#[inline]
pub fn sg_frames_to_sec(frames: u32) -> f32 {
    ((u64::from(frames) * 1000) / 30) as f32 / 1000.0
}

/// Retail easing curve (`0x140794fb0` / `0x140795080`, `p = 3`).
///
/// For ping-pong/pendulum reverse halves (`is_reverse == true`, `u = 1 - frac`), retail swaps
/// `curve_mode == 2` (Ease-In) and `curve_mode == 3` (Ease-Out) so easing symmetry matches the
/// direction of travel.
#[inline]
pub fn eval_sg_curve(curve_mode: u8, u: f32, is_reverse: bool) -> f32 {
    let u = u.clamp(0.0, 1.0);
    match curve_mode {
        0 => u,
        1 => {
            if u < 0.5 {
                0.5 * (2.0 * u).powi(3)
            } else {
                0.5 + 0.5 * (1.0 - (2.0 - 2.0 * u).powi(3))
            }
        }
        2 => {
            if is_reverse {
                1.0 - (1.0 - u).powi(3)
            } else {
                u.powi(3)
            }
        }
        3 => {
            if is_reverse {
                u.powi(3)
            } else {
                1.0 - (1.0 - u).powi(3)
            }
        }
        _ => u,
    }
}

#[inline]
fn det_unit_f32(seed: u64) -> f32 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) * (1.0 / 16_777_216.0)
}

#[derive(Clone, Copy, Debug)]
pub struct SgTransformTimer {
    pub target: [f32; 3],
    pub random_range: f32,
    pub period1_sec: f32,
    pub period2_sec: f32,
    pub curve_mode: u8,
    pub repeat_mode: u8,
}

impl SgTransformTimer {
    fn eval_phase(&self, elapsed_sec: f32, loop_anim: bool) -> (u64, f32, f32, bool) {
        if self.period1_sec <= 1e-5 {
            return (0, 1.0, 1.0, false);
        }
        let raw = elapsed_sec.max(0.0) / self.period1_sec;
        match self.repeat_mode {
            // 0: Wrap (0 -> 1, repeat)
            0 => {
                if loop_anim {
                    (raw.floor() as u64, raw.fract(), 1.0, false)
                } else {
                    (0, raw.clamp(0.0, 1.0), 1.0, false)
                }
            }
            // 1: Ping-Pong (0 -> 1 -> 0, full cycle = 2 * Period1)
            1 => {
                if loop_anim {
                    let half = raw.floor() as u64;
                    let frac = raw.fract();
                    let is_rev = !half.is_multiple_of(2);
                    let u = if is_rev { 1.0 - frac } else { frac };
                    (half / 2, u, 1.0, is_rev)
                } else if raw <= 1.0 {
                    (0, raw.clamp(0.0, 1.0), 1.0, false)
                } else {
                    (0, (2.0 - raw).clamp(0.0, 1.0), 1.0, true)
                }
            }
            // 2: Symmetric Pendulum (0 -> +V -> 0 -> -V -> 0, full cycle = 4 * Period1)
            2 => {
                let half = if loop_anim {
                    raw.floor() as u64
                } else {
                    (raw.floor() as u64).min(3)
                };
                let frac = if !loop_anim && raw >= 4.0 {
                    1.0
                } else {
                    raw.fract()
                };
                let cycle = half / 2;
                match half % 4 {
                    0 => (cycle, frac, 1.0, false),
                    1 => (cycle, 1.0 - frac, 1.0, true),
                    2 => (cycle, frac, -1.0, false),
                    _ => (cycle, 1.0 - frac, -1.0, true),
                }
            }
            _ => (0, raw.clamp(0.0, 1.0), 1.0, false),
        }
    }

    /// Evaluates delta translation (meters) or delta Euler rotation (radians).
    pub fn eval_delta(&self, elapsed_sec: f32, loop_anim: bool, seed: u64) -> [f32; 3] {
        let (cycle, u, sign, is_reverse) = self.eval_phase(elapsed_sec, loop_anim);
        let s = eval_sg_curve(self.curve_mode, u, is_reverse);
        let mut out = [0.0f32; 3];
        for (c, slot) in out.iter_mut().enumerate() {
            let mut tv = self.target[c];
            if self.random_range.abs() > 1e-6 && tv.abs() > 1e-6 {
                let h =
                    det_unit_f32(seed ^ cycle.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (c as u64 + 1));
                tv -= tv * self.random_range * h;
            }
            *slot = sign * tv * s;
        }
        out
    }

    /// Evaluates component-wise scale multiplier (mirrors around `1.0` for pendulum mode).
    pub fn eval_scale_mul(&self, elapsed_sec: f32, loop_anim: bool, seed: u64) -> [f32; 3] {
        let (cycle, u, sign, is_reverse) = self.eval_phase(elapsed_sec, loop_anim);
        let s = eval_sg_curve(self.curve_mode, u, is_reverse);
        let mut out = [1.0f32; 3];
        for (c, slot) in out.iter_mut().enumerate() {
            let mut delta = self.target[c] - 1.0;
            if self.random_range.abs() > 1e-6 && delta.abs() > 1e-6 {
                let h = det_unit_f32(
                    seed ^ cycle.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (c as u64 + 17),
                );
                delta -= delta * self.random_range * h;
            }
            let mul = 1.0 + sign * delta * s;
            *slot = if self.repeat_mode == 2 {
                mul.max(0.01)
            } else {
                mul
            };
        }
        out
    }
}

/// Retail Type 5 `SGTransformActionController`.
#[derive(Clone, Copy, Debug)]
pub struct SgTransformController {
    pub loop_anim: bool,
    pub translation: Option<SgTransformTimer>,
    pub rotation: Option<SgTransformTimer>,
    pub scale: Option<SgTransformTimer>,
}

/// Retail Type 2 `SGRotationActionController`.
#[derive(Clone, Copy, Debug)]
pub struct SgRotationController {
    /// `0 = X`, `1 = Y`, `2 = Z`.
    pub axis: u8,
    /// Signed frames per full 360° revolution at 30 fps.
    pub period_frames: f32,
    pub ramp_frames: f32,
}

impl SgRotationController {
    pub fn eval_quat(&self, elapsed_sec: f32) -> Quat {
        let abs_p = self.period_frames.abs();
        if !abs_p.is_finite() || abs_p <= 1e-4 {
            return Quat::IDENTITY;
        }
        let sign = if self.period_frames >= 0.0 { 1.0 } else { -1.0 };
        let angle = sign * (TAU / abs_p) * (elapsed_sec.max(0.0) * 30.0);
        match self.axis {
            0 => Quat::from_rotation_x(angle),
            1 => Quat::from_rotation_y(angle),
            _ => Quat::from_rotation_z(angle),
        }
    }
}

/// Retail Type 4 `SGClockActionController` hand role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SgClockHand {
    Hour,
    Minute,
}

impl SgClockHand {
    /// Evaluates retail Eorzea-time Z-axis clock hand rotation (`0x140759de0`).
    pub fn eval_quat(self, eorzea_hour: f32) -> Quat {
        let t_day = eorzea_hour.rem_euclid(24.0) * 3600.0;
        let hours = (t_day / 3600.0).floor();
        let mins = ((t_day % 3600.0) / 60.0).floor();
        let secs = t_day % 60.0;
        let angle = match self {
            Self::Hour => -TAU * (hours / 12.0 + mins / 720.0),
            Self::Minute => -TAU * (mins / 60.0 + secs / 3600.0),
        };
        Quat::from_rotation_z(angle)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SgColorTimer {
    pub color_mode: bool,
    pub scalar_mode: bool,
    pub start_linear: [f32; 3],
    pub end_linear: [f32; 3],
    pub start_scalar: f32,
    pub end_scalar: f32,
    pub period_sec: f32,
    pub curve_mode: u8,
    pub ping_pong: bool,
}

impl SgColorTimer {
    pub fn eval_rgb(&self, elapsed_sec: f32) -> Option<[f32; 3]> {
        if !self.color_mode && !self.scalar_mode {
            return None;
        }
        let (u, is_reverse) = if self.period_sec <= 1e-5 {
            (0.0, false)
        } else {
            let raw = elapsed_sec.max(0.0) / self.period_sec;
            if self.ping_pong {
                let half = raw.floor() as u64;
                let frac = raw.fract();
                let is_rev = !half.is_multiple_of(2);
                (if is_rev { 1.0 - frac } else { frac }, is_rev)
            } else {
                (raw.fract(), false)
            }
        };
        let s = eval_sg_curve(self.curve_mode, u, is_reverse);
        if self.color_mode {
            Some([
                self.start_linear[0] + (self.end_linear[0] - self.start_linear[0]) * s,
                self.start_linear[1] + (self.end_linear[1] - self.start_linear[1]) * s,
                self.start_linear[2] + (self.end_linear[2] - self.start_linear[2]) * s,
            ])
        } else {
            let v = (self.start_scalar + (self.end_scalar - self.start_scalar) * s).max(0.0);
            Some([v, v, v])
        }
    }
}

/// Retail Type 6 `SGColorActionController` (`ActionController2`).
#[derive(Clone, Copy, Debug)]
pub struct SgColorController {
    pub timer1: Option<SgColorTimer>,
    pub timer2: Option<SgColorTimer>,
}

impl SgColorController {
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn eval_rgba_override(&self, elapsed_sec: f32) -> Option<[f32; 4]> {
        let rgb = self
            .timer1
            .and_then(|t| t.eval_rgb(elapsed_sec))
            .or_else(|| self.timer2.and_then(|t| t.eval_rgb(elapsed_sec)))?;
        Some([rgb[0], rgb[1], rgb[2], 1.0])
    }
}

/// Retail Type 1 `SGDoorActionController` open-state leaf transform delta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SgDoorOpenPose {
    pub delta_pos: [f32; 3],
    pub delta_rot: Quat,
}

impl SgDoorOpenPose {
    /// Builds an open-state delta transform from a retail `ctrl_type == 1` descriptor.
    pub fn from_descriptor(
        door_type: i32,
        axis: i32,
        max_rotation: f32,
        max_translation: f32,
        is_secondary_leaf: bool,
    ) -> Option<Self> {
        match door_type {
            0 => {
                if !max_rotation.is_finite() || max_rotation.abs() <= 1e-6 {
                    return None;
                }
                let angle = if is_secondary_leaf {
                    -max_rotation
                } else {
                    max_rotation
                };
                let delta_rot = match axis {
                    0 => Quat::from_rotation_x(angle),
                    1 => Quat::from_rotation_y(angle),
                    2 => Quat::from_rotation_z(angle),
                    _ => return None,
                };
                Some(Self {
                    delta_pos: [0.0; 3],
                    delta_rot,
                })
            }
            1 => {
                if !max_translation.is_finite() || max_translation.abs() <= 1e-6 {
                    return None;
                }
                let dx = if is_secondary_leaf {
                    max_translation
                } else {
                    -max_translation
                };
                Some(Self {
                    delta_pos: [dx, 0.0, 0.0],
                    delta_rot: Quat::IDENTITY,
                })
            }
            2 => {
                if !max_translation.is_finite() || max_translation.abs() <= 1e-6 {
                    return None;
                }
                Some(Self {
                    delta_pos: [0.0, max_translation, 0.0],
                    delta_rot: Quat::IDENTITY,
                })
            }
            _ => None,
        }
    }
}
