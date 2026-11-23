use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

use glam::{EulerRot, Quat, Vec3};

use crate::assets::{read_f32, read_i32, read_u8, read_u16, read_u32};

#[derive(Clone, Debug, Default)]
pub struct SgbInitialState {
    pub visibility: HashMap<u32, bool>,
    pub light_active: HashMap<u32, bool>,
    pub vfx_active: HashMap<u32, bool>,
    pub emissive_off: HashSet<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct TmfcKeyframe {
    pub interp: u32,
    pub time_sec: f32,
    pub value: f32,
    pub in_tangent: f32,
    pub out_tangent: f32,
}

#[derive(Clone, Debug)]
pub struct TmfcTrack {
    pub start_sec: f32,
    pub duration_sec: f32,
    pub loop_anim: bool,
    /// Bitmask from `C013.placement`: bit 0 = pos, bit 1 = rot, bit 2 = scale.
    pub channel_mask: u8,
    pub pos: [Vec<TmfcKeyframe>; 3],
    pub rot_deg: [Vec<TmfcKeyframe>; 3],
    pub scale: [Vec<TmfcKeyframe>; 3],
}

impl Default for TmfcTrack {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            duration_sec: 0.0,
            loop_anim: false,
            channel_mask: 0x07,
            pos: Default::default(),
            rot_deg: Default::default(),
            scale: Default::default(),
        }
    }
}

impl TmfcTrack {
    pub fn is_empty(&self) -> bool {
        self.pos.iter().all(Vec::is_empty)
            && self.rot_deg.iter().all(Vec::is_empty)
            && self.scale.iter().all(Vec::is_empty)
    }

    pub fn has_motion(&self) -> bool {
        let pos_m = (self.channel_mask & 0x01) != 0 && self.pos.iter().any(|c| c.len() > 1);
        let rot_m = (self.channel_mask & 0x02) != 0 && self.rot_deg.iter().any(|c| c.len() > 1);
        let scl_m = (self.channel_mask & 0x04) != 0 && self.scale.iter().any(|c| c.len() > 1);
        pos_m || rot_m || scl_m
    }

    pub fn max_time_sec(&self) -> f32 {
        let mut m = 0.0f32;
        for c in self
            .pos
            .iter()
            .chain(self.rot_deg.iter())
            .chain(self.scale.iter())
        {
            if let Some(last) = c.last() {
                m = m.max(last.time_sec);
            }
        }
        m
    }

    pub fn eval(
        &self,
        elapsed_sec: f32,
        fallback_pos: [f32; 3],
        fallback_rot_rad: [f32; 3],
        fallback_scale: [f32; 3],
    ) -> ([f32; 3], [f32; 3], [f32; 3]) {
        if elapsed_sec + 1e-5 < self.start_sec {
            return (fallback_pos, fallback_rot_rad, fallback_scale);
        }
        let mut t = (elapsed_sec - self.start_sec).max(0.0);
        if self.duration_sec > 1e-4 {
            if self.loop_anim {
                t = t.rem_euclid(self.duration_sec);
            } else {
                t = t.min(self.duration_sec);
            }
        }
        let p = if (self.channel_mask & 0x01) != 0 {
            [
                eval_curve(&self.pos[0], t, fallback_pos[0]),
                eval_curve(&self.pos[1], t, fallback_pos[1]),
                eval_curve(&self.pos[2], t, fallback_pos[2]),
            ]
        } else {
            fallback_pos
        };
        let r = if (self.channel_mask & 0x02) != 0 {
            [
                eval_curve_deg_or_rad(&self.rot_deg[0], t, fallback_rot_rad[0]),
                eval_curve_deg_or_rad(&self.rot_deg[1], t, fallback_rot_rad[1]),
                eval_curve_deg_or_rad(&self.rot_deg[2], t, fallback_rot_rad[2]),
            ]
        } else {
            fallback_rot_rad
        };
        let s = if (self.channel_mask & 0x04) != 0 {
            [
                eval_curve(&self.scale[0], t, fallback_scale[0]),
                eval_curve(&self.scale[1], t, fallback_scale[1]),
                eval_curve(&self.scale[2], t, fallback_scale[2]),
            ]
        } else {
            fallback_scale
        };
        (p, r, s)
    }
}

fn eval_curve(keys: &[TmfcKeyframe], t: f32, fallback: f32) -> f32 {
    let Some(first) = keys.first() else {
        return fallback;
    };
    if t <= first.time_sec || keys.len() == 1 {
        return first.value;
    }
    let last = keys[keys.len() - 1];
    if t >= last.time_sec {
        return last.value;
    }
    let idx = keys.partition_point(|k| k.time_sec <= t);
    let a = keys[idx.saturating_sub(1)];
    let b = keys[idx.min(keys.len() - 1)];
    let dt = b.time_sec - a.time_sec;
    if dt <= 1e-6 {
        return b.value;
    }
    let s = ((t - a.time_sec) / dt).clamp(0.0, 1.0);
    match a.interp {
        // Mode 0: Cubic Hermite F-curve with in/out tangents (value/sec).
        0 => {
            let s2 = s * s;
            let s3 = s2 * s;
            let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
            let h10 = s3 - 2.0 * s2 + s;
            let h01 = -2.0 * s3 + 3.0 * s2;
            let h11 = s3 - s2;
            h00 * a.value
                + h10 * (a.out_tangent * dt)
                + h01 * b.value
                + h11 * (b.in_tangent * dt)
        }
        // Mode 1: Linear interpolation.
        1 => a.value + (b.value - a.value) * s,
        // Mode 2+: Step/constant hold.
        _ => a.value,
    }
}

fn eval_curve_deg_or_rad(keys: &[TmfcKeyframe], t: f32, fallback_rad: f32) -> f32 {
    if keys.is_empty() {
        fallback_rad
    } else {
        eval_curve(keys, t, 0.0).to_radians()
    }
}

#[derive(Clone, Debug, Default)]
pub struct BoolTrack {
    pub duration_sec: f32,
    pub loop_anim: bool,
    pub keys: Vec<(f32, bool)>,
}

impl BoolTrack {
    pub fn eval(&self, elapsed_sec: f32, default_val: bool) -> bool {
        let Some(&(first_t, _)) = self.keys.first() else {
            return default_val;
        };
        let mut t = elapsed_sec.max(0.0);
        if self.duration_sec > 1e-4 {
            if self.loop_anim {
                t = t.rem_euclid(self.duration_sec);
            } else {
                t = t.min(self.duration_sec);
            }
        }
        if t + 1e-5 < first_t {
            return default_val;
        }
        let mut cur = default_val;
        for &(kt, kv) in &self.keys {
            if kt <= t + 1e-5 {
                cur = kv;
            } else {
                break;
            }
        }
        cur
    }
}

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
    #[expect(dead_code, reason = "preserves the second authored transform-controller period")]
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
                let h = det_unit_f32(
                    seed ^ cycle.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (c as u64 + 1),
                );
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
    #[expect(dead_code, reason = "preserves the authored rotation-controller ramp duration")]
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
    #[cfg(test)]
    pub fn eval_rgba_override(&self, elapsed_sec: f32) -> Option<[f32; 4]> {
        let rgb = self
            .timer1
            .and_then(|t| t.eval_rgb(elapsed_sec))
            .or_else(|| self.timer2.and_then(|t| t.eval_rgb(elapsed_sec)))?;
        Some([rgb[0], rgb[1], rgb[2], 1.0])
    }
}

/// Retail `SGMovePathActionController` (`ClientPath` + `SharedGroupInstance.move_path_settings`).
#[derive(Clone, Debug)]
pub struct MovePathTrack {
    pub points: Vec<Vec3>,
    pub duration_sec: f32,
    pub loop_anim: bool,
    pub reverse: bool,
    /// `0 = NoRotate`, `1 = AllAxis`, `2 = YAxisOnly`.
    pub rotation_mode: u8,
    pub vertical_swing_range: [f32; 2],
    pub horizontal_swing_range: [f32; 2],
    pub swing_move_speed_range: [f32; 2],
    #[expect(dead_code, reason = "preserves the path's authored swing rotation amplitude")]
    pub swing_rotation: [f32; 2],
    #[expect(dead_code, reason = "preserves the path's authored swing rotation rate")]
    pub swing_rotation_speed_range: [f32; 2],
}

impl MovePathTrack {
    pub fn eval(&self, elapsed_sec: f32, base_pos: [f32; 3], base_rot: [f32; 3]) -> (Vec3, Quat) {
        let base_q = Quat::from_euler(EulerRot::XYZ, base_rot[0], base_rot[1], base_rot[2]);
        if self.points.is_empty() {
            return (Vec3::from(base_pos), base_q);
        }
        if self.points.len() == 1 {
            return (self.points[0], base_q);
        }
        let closed = self.loop_anim && self.points.len() >= 3;
        let seg_count = if closed {
            self.points.len()
        } else {
            self.points.len() - 1
        };
        let mut cum_len = Vec::with_capacity(seg_count + 1);
        cum_len.push(0.0f32);
        let mut total = 0.0f32;
        for i in 0..seg_count {
            let a = self.points[i];
            let b = self.points[(i + 1) % self.points.len()];
            total += a.distance(b);
            cum_len.push(total);
        }
        if total <= 1e-4 {
            return (self.points[0], base_q);
        }

        let dur = self.duration_sec.max(1.0);
        let mut u = elapsed_sec.max(0.0) / dur;
        u = if self.loop_anim {
            u.rem_euclid(1.0)
        } else {
            u.clamp(0.0, 1.0)
        };
        if self.reverse {
            u = 1.0 - u;
        }
        let target_dist = u * total;
        let seg = cum_len
            .partition_point(|&d| d <= target_dist)
            .saturating_sub(1)
            .min(seg_count - 1);
        let seg_start = cum_len[seg];
        let seg_len = (cum_len[seg + 1] - seg_start).max(1e-5);
        let s = ((target_dist - seg_start) / seg_len).clamp(0.0, 1.0);

        let n = self.points.len();
        let p0 = if closed {
            self.points[(seg + n - 1) % n]
        } else {
            self.points[seg.saturating_sub(1)]
        };
        let p1 = self.points[seg % n];
        let p2 = self.points[(seg + 1) % n];
        let p3 = if closed {
            self.points[(seg + 2) % n]
        } else {
            self.points[(seg + 2).min(n - 1)]
        };

        let s2 = s * s;
        let s3 = s2 * s;
        let mut pos = 0.5
            * ((2.0 * p1)
                + (-p0 + p2) * s
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * s2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * s3);
        let mut tangent = 0.5
            * ((-p0 + p2)
                + 2.0 * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * s
                + 3.0 * (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * s2);
        if self.reverse {
            tangent = -tangent;
        }
        let fwd = tangent.normalize_or(Vec3::Z);

        let v_amp = 0.5 * (self.vertical_swing_range[0] + self.vertical_swing_range[1]);
        let h_amp = 0.5 * (self.horizontal_swing_range[0] + self.horizontal_swing_range[1]);
        let swing_period = (0.5 * (self.swing_move_speed_range[0] + self.swing_move_speed_range[1]))
            .max(1.0)
            / 30.0;
        if v_amp.abs() > 1e-5 {
            pos.y += v_amp * (TAU * elapsed_sec / swing_period).sin();
        }
        if h_amp.abs() > 1e-5 {
            let right = Vec3::Y.cross(fwd).normalize_or(Vec3::X);
            pos += right * (h_amp * (TAU * elapsed_sec / swing_period).cos());
        }

        let rot = match self.rotation_mode {
            1 => {
                let yaw = fwd.x.atan2(fwd.z);
                let pitch = (-fwd.y).clamp(-1.0, 1.0).asin();
                Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0)
            }
            2 => {
                let horiz = Vec3::new(fwd.x, 0.0, fwd.z);
                if horiz.length_squared() > 1e-6 {
                    Quat::from_rotation_y(horiz.x.atan2(horiz.z))
                } else {
                    base_q
                }
            }
            _ => base_q,
        };
        (pos, rot)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DynamicNodeTrack {
    pub tmfc: Option<TmfcTrack>,
    pub tmfc_tracks: Vec<TmfcTrack>,
    pub transform_ctrl: Option<SgTransformController>,
    pub rotation_ctrl: Option<SgRotationController>,
    pub clock_hand: Option<SgClockHand>,
    pub color_ctrl: Option<SgColorController>,
    pub emissive: Option<BoolTrack>,
    pub light_active: Option<BoolTrack>,
    pub visibility: Option<BoolTrack>,
    pub vfx_active: Option<BoolTrack>,
}

impl DynamicNodeTrack {
    #[expect(dead_code, reason = "retains the full authored controller-presence predicate before per-instance filtering")]
    pub fn has_any_track(&self) -> bool {
        self.tmfc.is_some()
            || !self.tmfc_tracks.is_empty()
            || self.transform_ctrl.is_some()
            || self.rotation_ctrl.is_some()
            || self.clock_hand.is_some()
            || self.color_ctrl.is_some()
            || self.emissive.is_some()
            || self.light_active.is_some()
            || self.visibility.is_some()
            || self.vfx_active.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct SgbTimelineData {
    pub initial: SgbInitialState,
    pub tracks: HashMap<u32, DynamicNodeTrack>,
}

/// Scans an `SGB1` file for its `SCN1` chunk offset instead of assuming offset `12`.
pub fn find_scn1_chunk(sgb_bytes: &[u8]) -> Option<usize> {
    if sgb_bytes.len() < 12 || sgb_bytes.get(0..4) != Some(b"SGB1") {
        return None;
    }
    let chunk_count = read_u32(sgb_bytes, 8).ok()? as usize;
    let mut pos = 12usize;
    for _ in 0..chunk_count {
        if pos + 8 > sgb_bytes.len() {
            break;
        }
        if sgb_bytes.get(pos..pos + 4) == Some(b"SCN1") {
            return Some(pos);
        }
        let sz = read_i32(sgb_bytes, pos + 4).unwrap_or(0);
        if sz <= 0 {
            break;
        }
        pos = pos.saturating_add(sz as usize);
    }
    // Fallback for synthetic test buffers with chunk_count == 0 and SCN1 directly at offset 12
    if sgb_bytes.get(12..16) == Some(b"SCN1") {
        return Some(12);
    }
    None
}

/// Evaluates `SCN1` auto-play timelines in an `.sgb` buffer so hidden parts,
/// emissive parts, and VFX spawn in their authentic default client state.
#[cfg(test)]
pub fn evaluate_sgb_initial_state(sgb_bytes: &[u8]) -> SgbInitialState {
    evaluate_sgb_timelines_inner(sgb_bytes, 0, false).initial
}

/// Evaluates `SCN1` timelines AND `SGActionController` handlers in an `.sgb` buffer.
pub fn evaluate_sgb_timelines(sgb_bytes: &[u8], state_index: u8) -> SgbTimelineData {
    evaluate_sgb_timelines_inner(sgb_bytes, state_index, true)
}

fn evaluate_sgb_timelines_inner(
    sgb_bytes: &[u8],
    state_index: u8,
    collect_tracks: bool,
) -> SgbTimelineData {
    let mut out = SgbTimelineData::default();
    let Some(scn) = find_scn1_chunk(sgb_bytes) else {
        return out;
    };
    if scn + 0x38 > sgb_bytes.len() {
        return out;
    }

    if collect_tracks {
        parse_action_controllers(sgb_bytes, scn, &mut out);
    }

    let Ok(off_tl) = read_i32(sgb_bytes, scn + 0x18) else {
        return out;
    };
    if off_tl <= 0 {
        return out;
    }

    let Some(tl_sec) = (scn + 8).checked_add_signed(off_tl as isize) else {
        return out;
    };
    let (Ok(t_off), Ok(t_cnt)) = (read_i32(sgb_bytes, tl_sec), read_i32(sgb_bytes, tl_sec + 4))
    else {
        return out;
    };
    if t_cnt <= 0 {
        return out;
    }
    let Some(tl_arr) = tl_sec.checked_add_signed(t_off as isize) else {
        return out;
    };

    let target_sub_id = if state_index > 0 {
        resolve_state_sub_id(sgb_bytes, scn, state_index)
    } else {
        None
    };

    let mut matched_state_tl = false;
    for ti in 0..t_cnt as usize {
        let tp = tl_arr + ti * 0x2C;
        if tp + 0x2C > sgb_bytes.len() {
            break;
        }
        let sub_id = read_u32(sgb_bytes, tp).unwrap_or(0);
        let auto_play = sgb_bytes[tp + 0x20] != 0;
        let state_match = target_sub_id.is_some_and(|sid| sid == sub_id);
        if state_match {
            matched_state_tl = true;
        }
        if !auto_play && !state_match {
            continue;
        }
        let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
        let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
        let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
        let loop_anim = sgb_bytes[tp + 0x21] != 0;
        apply_timeline(
            sgb_bytes,
            tp,
            inst_off,
            inst_cnt,
            tmb_off,
            loop_anim,
            state_match && !auto_play,
            collect_tracks,
            &mut out,
        );
    }

    if state_index > 0 && !matched_state_tl {
        let fallback_idx = usize::from(state_index - 1);
        if fallback_idx < t_cnt as usize {
            let tp = tl_arr + fallback_idx * 0x2C;
            if tp + 0x2C <= sgb_bytes.len() && sgb_bytes[tp + 0x20] == 0 {
                let inst_off = read_i32(sgb_bytes, tp + 8).unwrap_or(0);
                let inst_cnt = read_i32(sgb_bytes, tp + 12).unwrap_or(0).max(0) as usize;
                let tmb_off = read_i32(sgb_bytes, tp + 20).unwrap_or(0);
                let loop_anim = sgb_bytes[tp + 0x21] != 0;
                apply_timeline(
                    sgb_bytes,
                    tp,
                    inst_off,
                    inst_cnt,
                    tmb_off,
                    loop_anim,
                    true,
                    collect_tracks,
                    &mut out,
                );
            }
        }
    }

    out
}

/// Parses retail `SGActionController` pointer table (`ffxiv_dx11.exe` `0x14070468b..0x1407046d0`):
/// `scn_base + *(i32*)(scn_base + 0x20)` -> `act + *(i32*)(act + 0x20)` -> `arr` + `cnt`.
fn parse_action_controllers(data: &[u8], scn: usize, out: &mut SgbTimelineData) {
    let scn_base = scn + 8;
    let Ok(off_act) = read_i32(data, scn_base + 0x20) else {
        return;
    };
    if off_act <= 0 {
        return;
    }
    let Some(act) = scn_base.checked_add_signed(off_act as isize) else {
        return;
    };
    if act + 0x24 > data.len() {
        return;
    }
    let Ok(lh_off) = read_i32(data, act + 0x20) else {
        return;
    };
    if lh_off <= 0 {
        return;
    }
    let Some(lh) = act.checked_add_signed(lh_off as isize) else {
        return;
    };
    let (Ok(arr_off), Ok(ctrl_cnt)) = (read_i32(data, lh), read_i32(data, lh + 4)) else {
        return;
    };
    if ctrl_cnt <= 0 {
        return;
    }
    let Some(arr) = lh.checked_add_signed(arr_off as isize) else {
        return;
    };

    for ci in 0..(ctrl_cnt as usize).min(64) {
        let Ok(d_off) = read_i32(data, arr + ci * 4) else {
            break;
        };
        let Some(desc) = arr.checked_add_signed(d_off as isize) else {
            continue;
        };
        if desc + 0x18 > data.len() {
            continue;
        }
        let Ok(ctrl_type) = read_i32(data, desc) else {
            continue;
        };
        let enabled = read_u8(data, desc + 4).unwrap_or(0) != 0;
        if !enabled {
            continue;
        }
        match ctrl_type {
            // Type 2: SGRotationActionController
            2 if desc + 0x20 <= data.len() => {
                let target_id = u32::from(read_u8(data, desc + 0x10).unwrap_or(0));
                let axis = read_i32(data, desc + 0x14).unwrap_or(1);
                let period_frames = read_f32(data, desc + 0x18).unwrap_or(0.0);
                let ramp_frames = read_f32(data, desc + 0x1C).unwrap_or(0.0);
                if target_id != 0 && period_frames.is_finite() && period_frames.abs() > 1e-4 {
                    out.tracks.entry(target_id).or_default().rotation_ctrl =
                        Some(SgRotationController {
                            axis: axis.clamp(0, 2) as u8,
                            period_frames,
                            ramp_frames: if ramp_frames.is_finite() {
                                ramp_frames.max(0.0)
                            } else {
                                0.0
                            },
                        });
                }
            }
            // Type 4: SGClockActionController
            4 if desc + 0x12 <= data.len() => {
                let hour_id = u32::from(read_u8(data, desc + 0x10).unwrap_or(0));
                let min_id = u32::from(read_u8(data, desc + 0x11).unwrap_or(0));
                if hour_id != 0 {
                    out.tracks.entry(hour_id).or_default().clock_hand = Some(SgClockHand::Hour);
                }
                if min_id != 0 {
                    out.tracks.entry(min_id).or_default().clock_hand = Some(SgClockHand::Minute);
                }
            }
            // Type 5: SGTransformActionController
            5 if desc + 0x2C <= data.len() => {
                let t_off = read_i32(data, desc + 0x10).unwrap_or(0);
                let t_cnt = read_i32(data, desc + 0x14).unwrap_or(0).clamp(0, 16) as usize;
                let loop_anim = read_u8(data, desc + 0x18).unwrap_or(0) != 0;
                let tr_off = read_i32(data, desc + 0x20).unwrap_or(0);
                let rot_off = read_i32(data, desc + 0x24).unwrap_or(0);
                let scl_off = read_i32(data, desc + 0x28).unwrap_or(0);
                let translation = parse_transform_timer(data, desc, tr_off);
                let rotation = parse_transform_timer(data, desc, rot_off);
                let scale = parse_transform_timer(data, desc, scl_off);
                if (translation.is_some() || rotation.is_some() || scale.is_some())
                    && t_cnt > 0
                    && t_off > 0
                    && let Some(t_base) = desc.checked_add_signed(t_off as isize)
                    && t_base + t_cnt <= data.len()
                {
                    let ctrl = SgTransformController {
                        loop_anim,
                        translation,
                        rotation,
                        scale,
                    };
                    for &raw_id in &data[t_base..t_base + t_cnt] {
                        let tid = u32::from(raw_id);
                        if tid != 0 {
                            out.tracks.entry(tid).or_default().transform_ctrl = Some(ctrl);
                        }
                    }
                }
            }
            // Type 6: SGColorActionController (ActionController2 — coexists with types 1..5)
            6 if desc + 0x28 <= data.len() => {
                let t_off = read_i32(data, desc + 0x10).unwrap_or(0);
                let t_cnt = read_i32(data, desc + 0x14).unwrap_or(0).clamp(0, 16) as usize;
                let t1_off = read_i32(data, desc + 0x20).unwrap_or(0);
                let t2_off = read_i32(data, desc + 0x24).unwrap_or(0);
                let timer1 = parse_color_timer(data, desc, t1_off);
                let timer2 = parse_color_timer(data, desc, t2_off);
                if (timer1.is_some() || timer2.is_some())
                    && t_cnt > 0
                    && t_off > 0
                    && let Some(t_base) = desc.checked_add_signed(t_off as isize)
                    && t_base + t_cnt <= data.len()
                {
                    let ctrl = SgColorController { timer1, timer2 };
                    for &raw_id in &data[t_base..t_base + t_cnt] {
                        let tid = u32::from(raw_id);
                        if tid != 0 {
                            out.tracks.entry(tid).or_default().color_ctrl = Some(ctrl);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_transform_timer(data: &[u8], desc: usize, rel_off: i32) -> Option<SgTransformTimer> {
    if rel_off <= 0 {
        return None;
    }
    let tm = desc.checked_add_signed(rel_off as isize)?;
    if tm + 36 > data.len() || read_u8(data, tm).ok()? == 0 {
        return None;
    }
    let tx = read_f32(data, tm + 0x04).ok()?;
    let ty = read_f32(data, tm + 0x08).ok()?;
    let tz = read_f32(data, tm + 0x0C).ok()?;
    if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() {
        return None;
    }
    let random_range = read_f32(data, tm + 0x10).unwrap_or(0.0);
    let period1_frames = read_u32(data, tm + 0x14).ok()?;
    let period2_frames = read_u32(data, tm + 0x18).unwrap_or(0);
    let curve_mode = read_u32(data, tm + 0x1C).unwrap_or(0).min(3) as u8;
    let repeat_mode = read_u32(data, tm + 0x20).unwrap_or(0).min(2) as u8;
    Some(SgTransformTimer {
        target: [tx, ty, tz],
        random_range: if random_range.is_finite() {
            random_range
        } else {
            0.0
        },
        period1_sec: sg_frames_to_sec(period1_frames),
        period2_sec: sg_frames_to_sec(period2_frames),
        curve_mode,
        repeat_mode,
    })
}

fn parse_color_timer(data: &[u8], desc: usize, rel_off: i32) -> Option<SgColorTimer> {
    if rel_off <= 0 {
        return None;
    }
    let tm = desc.checked_add_signed(rel_off as isize)?;
    if tm + 60 > data.len() || read_u8(data, tm).ok()? == 0 {
        return None;
    }
    let color_mode = read_u8(data, tm + 0x01).unwrap_or(0) != 0;
    let scalar_mode = read_u8(data, tm + 0x14).unwrap_or(0) != 0;
    if !color_mode && !scalar_mode {
        return None;
    }
    let s_int = read_f32(data, tm + 0x08).unwrap_or(1.0);
    let e_int = read_f32(data, tm + 0x10).unwrap_or(1.0);
    let s_int = if s_int.is_finite() { s_int.max(0.0) } else { 1.0 };
    let e_int = if e_int.is_finite() { e_int.max(0.0) } else { 1.0 };
    // Retail `0x14079a040`: linear HDR intensity multiplier applied to linearized sRGB byte color.
    let start_linear = [
        (f32::from(data[tm + 4]) / 255.0).powi(2) * s_int,
        (f32::from(data[tm + 5]) / 255.0).powi(2) * s_int,
        (f32::from(data[tm + 6]) / 255.0).powi(2) * s_int,
    ];
    let end_linear = [
        (f32::from(data[tm + 12]) / 255.0).powi(2) * e_int,
        (f32::from(data[tm + 13]) / 255.0).powi(2) * e_int,
        (f32::from(data[tm + 14]) / 255.0).powi(2) * e_int,
    ];
    let start_scalar = read_f32(data, tm + 0x18).unwrap_or(1.0);
    let end_scalar = read_f32(data, tm + 0x1C).unwrap_or(1.0);
    let period_frames = read_u32(data, tm + 0x20).unwrap_or(30);
    let curve_mode = read_u32(data, tm + 0x24).unwrap_or(0).min(3) as u8;
    let ping_pong = read_u8(data, tm + 0x28).unwrap_or(0) != 0;
    Some(SgColorTimer {
        color_mode,
        scalar_mode,
        start_linear,
        end_linear,
        start_scalar: if start_scalar.is_finite() {
            start_scalar
        } else {
            1.0
        },
        end_scalar: if end_scalar.is_finite() {
            end_scalar
        } else {
            1.0
        },
        period_sec: sg_frames_to_sec(period_frames),
        curve_mode,
        ping_pong,
    })
}

fn resolve_state_sub_id(sgb_bytes: &[u8], scn: usize, state_index: u8) -> Option<u32> {
    let off_act = read_i32(sgb_bytes, scn + 0x28).ok()?;
    if off_act > 0
        && let Some(act) = (scn + 8).checked_add_signed(off_act as isize)
        && act + 28 <= sgb_bytes.len()
    {
        let state_mode = read_i32(sgb_bytes, act + 24).unwrap_or(0);
        if state_mode == 3 {
            if state_index == 1 {
                let sid = sgb_bytes[act + 1];
                if sid != 0 {
                    return Some(u32::from(sid));
                }
            } else if state_index == 2 {
                let sid = sgb_bytes[act + 2];
                if sid != 0 {
                    return Some(u32::from(sid));
                }
            }
        }
        let slot = usize::from(state_index - 1);
        if slot < 16 {
            let sid = sgb_bytes[act + 5 + slot];
            if sid != 0 {
                return Some(u32::from(sid));
            }
        }
    }
    Some(u32::from(state_index))
}

#[derive(Clone, Copy)]
enum ParsedTmbNode {
    Control {
        tag: [u8; 4],
        time: u16,
        arg2: u32,
    },
    ModelAnim {
        time: u16,
        duration: i32,
        tmfc_id: i32,
        placement: i32,
    },
}

impl ParsedTmbNode {
    fn time(&self) -> u16 {
        match *self {
            Self::Control { time, .. } => time,
            Self::ModelAnim { time, .. } => time,
        }
    }
}

#[expect(clippy::too_many_arguments, clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: separate TMLB decoding and controller track construction")]
fn apply_timeline(
    data: &[u8],
    tp: usize,
    inst_off: i32,
    inst_cnt: usize,
    tmb_off: i32,
    loop_anim: bool,
    forced_state: bool,
    collect_tracks: bool,
    out: &mut SgbTimelineData,
) {
    let Some(inst_base) = tp.checked_add_signed(inst_off as isize) else {
        return;
    };
    let Some(tmb_p) = tp.checked_add_signed(tmb_off as isize) else {
        return;
    };
    if tmb_p + 12 > data.len() || data.get(tmb_p..tmb_p + 4) != Some(b"TMLB") {
        return;
    }
    let tmb_size = read_u32(data, tmb_p + 4).unwrap_or(0) as usize;
    let tmb_end = if tmb_size >= 12 {
        tmb_p.saturating_add(tmb_size).min(data.len())
    } else {
        data.len()
    };
    let node_count = read_u32(data, tmb_p + 8).unwrap_or(0) as usize;

    let mut timeline_dur_frames: u16 = 0;
    let mut tmac_map: HashMap<i32, Vec<u16>> = HashMap::new();
    let mut tmtr_map: HashMap<u16, Vec<u16>> = HashMap::new();
    let mut nodes: HashMap<u16, ParsedTmbNode> = HashMap::new();
    let mut tmfcs: HashMap<u16, TmfcTrack> = HashMap::new();

    let mut p = tmb_p + 12;
    for _ in 0..node_count {
        if p + 8 > data.len() {
            break;
        }
        let tag: [u8; 4] = [data[p], data[p + 1], data[p + 2], data[p + 3]];
        let nsz = read_u32(data, p + 4).unwrap_or(0) as usize;
        if nsz < 8 || p + nsz > data.len() {
            break;
        }
        match &tag {
            b"TMDH" if nsz >= 16 => {
                timeline_dur_frames = read_u16(data, p + 12).unwrap_or(0);
            }
            b"TMAC" if nsz >= 28 => {
                let time = read_u16(data, p + 10).unwrap_or(0) as i32;
                let loff = read_i32(data, p + 20).unwrap_or(0);
                let lcnt = read_i32(data, p + 24).unwrap_or(0).max(0) as usize;
                let ids = read_u16_list(data, p + 8, loff, lcnt);
                tmac_map.entry(time).or_default().extend(ids);
            }
            b"TMTR" if nsz >= 24 => {
                let id = read_u16(data, p + 8).unwrap_or(0);
                let loff = read_i32(data, p + 12).unwrap_or(0);
                let lcnt = read_i32(data, p + 16).unwrap_or(0).max(0) as usize;
                let ids = read_u16_list(data, p + 8, loff, lcnt);
                tmtr_map.entry(id).or_default().extend(ids);
            }
            b"TMFC" if collect_tracks && nsz >= 20 => {
                let id = read_u16(data, p + 8).unwrap_or(0);
                if let Some(parsed) = parse_tmfc(data, p, tmb_end) {
                    tmfcs.insert(id, parsed);
                }
            }
            b"C013" if collect_tracks && nsz >= 28 => {
                let nid = read_u16(data, p + 8).unwrap_or(0);
                let c_time = read_u16(data, p + 10).unwrap_or(0);
                let duration = read_i32(data, p + 12).unwrap_or(0);
                let tmfc_id = read_i32(data, p + 20).unwrap_or(-1);
                let placement = read_i32(data, p + 24).unwrap_or(7);
                nodes.insert(
                    nid,
                    ParsedTmbNode::ModelAnim {
                        time: c_time,
                        duration,
                        tmfc_id,
                        placement,
                    },
                );
            }
            _ if tag[0] == b'C' && nsz >= 24 => {
                let nid = read_u16(data, p + 8).unwrap_or(0);
                let c_time = read_u16(data, p + 10).unwrap_or(0);
                let arg2 = read_u32(data, p + 20).unwrap_or(0);
                nodes.insert(
                    nid,
                    ParsedTmbNode::Control {
                        tag,
                        time: c_time,
                        arg2,
                    },
                );
            }
            _ => {}
        }
        p += nsz;
    }

    let timeline_dur_sec = f32::from(timeline_dur_frames) / 30.0;

    for j in 0..inst_cnt {
        let rec = inst_base + j * 8;
        if rec + 8 > data.len() {
            break;
        }
        let Ok(tmac_time) = read_i32(data, rec) else {
            break;
        };
        let Ok(inst_id) = read_u32(data, rec + 4) else {
            break;
        };
        let Some(tmtr_ids) = tmac_map.get(&tmac_time) else {
            continue;
        };
        let mut events = Vec::new();
        for &tr_id in tmtr_ids {
            if let Some(c_ids) = tmtr_map.get(&tr_id) {
                for &cid in c_ids {
                    if let Some(&cn) = nodes.get(&cid) {
                        events.push(cn);
                    }
                }
            }
        }
        events.sort_by_key(ParsedTmbNode::time);

        let mut c019_keys = Vec::new();
        let mut c109_keys = Vec::new();
        let mut c110_keys = Vec::new();
        let mut vfx_keys = Vec::new();
        let mut tmfc_tracks: Vec<TmfcTrack> = Vec::new();

        for ev in events {
            match ev {
                ParsedTmbNode::ModelAnim {
                    time,
                    duration,
                    tmfc_id,
                    placement,
                } => {
                    if collect_tracks
                        && let Ok(tid) = u16::try_from(tmfc_id)
                        && let Some(raw) = tmfcs.get(&tid)
                    {
                        let mut track = raw.clone();
                        track.start_sec = f32::from(time) / 30.0;
                        track.loop_anim = loop_anim;
                        track.channel_mask = if placement > 0 {
                            (placement as u8) & 0x07
                        } else {
                            0x07
                        };
                        // Preserve exact C013/TMDH loop duration (do NOT inflate to post-duration wraparound keys).
                        track.duration_sec = if duration > 0 {
                            duration as f32 / 30.0
                        } else if timeline_dur_sec > 0.0 {
                            timeline_dur_sec
                        } else {
                            track.max_time_sec()
                        };
                        if track.has_motion() || forced_state {
                            tmfc_tracks.push(track);
                        }
                    }
                }
                ParsedTmbNode::Control { tag, time, arg2 } => {
                    let t_sec = f32::from(time) / 30.0;
                    let val = (arg2 & 0xFF) != 0;
                    match &tag {
                        b"C019" => {
                            if time == 0 || forced_state {
                                out.initial.visibility.insert(inst_id, val);
                            }
                            if collect_tracks {
                                c019_keys.push((t_sec, val));
                            }
                        }
                        b"C109" => {
                            if !loop_anim || time == 0 {
                                out.initial.light_active.insert(inst_id, val);
                            }
                            if collect_tracks {
                                c109_keys.push((t_sec, val));
                            }
                        }
                        b"C110" => {
                            if !loop_anim || time == 0 {
                                if !val {
                                    out.initial.emissive_off.insert(inst_id);
                                } else {
                                    out.initial.emissive_off.remove(&inst_id);
                                }
                            }
                            if collect_tracks {
                                c110_keys.push((t_sec, val));
                            }
                        }
                        b"C058" => {
                            if !loop_anim || time == 0 {
                                out.initial.vfx_active.insert(inst_id, true);
                            }
                            if collect_tracks {
                                vfx_keys.push((t_sec, true));
                            }
                        }
                        b"C059" => {
                            if (arg2 & 0xFF) == 1 {
                                if !loop_anim && time == 0 {
                                    out.initial.vfx_active.insert(inst_id, false);
                                }
                                if collect_tracks {
                                    vfx_keys.push((t_sec, false));
                                }
                            }
                        }
                        b"C140" => {
                            if !loop_anim && time == 0 {
                                out.initial.vfx_active.insert(inst_id, false);
                            }
                            if collect_tracks {
                                vfx_keys.push((t_sec, false));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        if collect_tracks {
            let make_bool_track = |keys: Vec<(f32, bool)>| -> Option<BoolTrack> {
                if keys.len() > 1 || (forced_state && !keys.is_empty()) {
                    let last_t = keys.last().map(|k| k.0).unwrap_or(0.0);
                    Some(BoolTrack {
                        duration_sec: timeline_dur_sec.max(last_t),
                        loop_anim,
                        keys,
                    })
                } else {
                    None
                }
            };
            let vis = make_bool_track(c019_keys);
            let light = make_bool_track(c109_keys);
            let emissive = make_bool_track(c110_keys);
            let vfx_active = make_bool_track(vfx_keys);
            if !tmfc_tracks.is_empty()
                || vis.is_some()
                || light.is_some()
                || emissive.is_some()
                || vfx_active.is_some()
            {
                let entry = out.tracks.entry(inst_id).or_default();
                if !tmfc_tracks.is_empty() {
                    if entry.tmfc.is_none() {
                        entry.tmfc = Some(tmfc_tracks[0].clone());
                    }
                    entry.tmfc_tracks.extend(tmfc_tracks);
                }
                if let Some(v) = vis {
                    entry.visibility = Some(v);
                }
                if let Some(l) = light {
                    entry.light_active = Some(l);
                }
                if let Some(e) = emissive {
                    entry.emissive = Some(e);
                }
                if let Some(va) = vfx_active {
                    entry.vfx_active = Some(va);
                }
            }
        }
    }
}

fn parse_tmfc(data: &[u8], node_start: usize, node_end: usize) -> Option<TmfcTrack> {
    let data_off = read_i32(data, node_start + 12).ok()?;
    let fcnt = read_i32(data, node_start + 16).ok()?.max(0) as usize;
    if fcnt == 0 {
        return None;
    }
    let base_off = (node_start + 12).checked_add_signed(data_off as isize)?;
    let mut rpos = base_off.checked_add(fcnt * 16)?;
    if rpos > node_end {
        return None;
    }
    let mut track = TmfcTrack::default();
    for fi in 0..fcnt {
        let e = base_off + fi * 16;
        let attr = read_u8(data, e + 4).ok()?;
        let rcnt = read_i32(data, e + 12).ok()?.max(0) as usize;
        let next_rpos = rpos.checked_add(rcnt * 24)?;
        if next_rpos > node_end {
            return None;
        }
        let mut curve = Vec::with_capacity(rcnt);
        for ri in 0..rcnt {
            let r = rpos + ri * 24;
            let interp = read_u32(data, r).unwrap_or(0);
            let time_frames = read_f32(data, r + 4).ok()?;
            let value = read_f32(data, r + 12).ok()?;
            let raw_in_tan = read_f32(data, r + 16).unwrap_or(0.0);
            let raw_out_tan = read_f32(data, r + 20).unwrap_or(0.0);
            if time_frames.is_finite() && value.is_finite() {
                curve.push(TmfcKeyframe {
                    interp,
                    time_sec: time_frames / 30.0,
                    value,
                    in_tangent: if raw_in_tan.is_finite() {
                        raw_in_tan * 30.0
                    } else {
                        0.0
                    },
                    out_tangent: if raw_out_tan.is_finite() {
                        raw_out_tan * 30.0
                    } else {
                        0.0
                    },
                });
            }
        }
        curve.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        match attr {
            64..=66 => track.pos[(attr - 64) as usize] = curve,
            67..=69 => track.rot_deg[(attr - 67) as usize] = curve,
            71..=73 => track.scale[(attr - 71) as usize] = curve,
            _ => {}
        }
        rpos = next_rpos;
    }
    if track.is_empty() { None } else { Some(track) }
}

fn read_u16_list(data: &[u8], struct_start: usize, rel_off: i32, count: usize) -> Vec<u16> {
    if count == 0 {
        return Vec::new();
    }
    let Some(base) = struct_start.checked_add_signed(rel_off as isize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = base + i * 2;
        if let Ok(v) = read_u16(data, off) {
            out.push(v);
        } else {
            break;
        }
    }
    out
}

/// Extracts compact 12-byte member visibility override records (if present) per `SharedGroup`
/// instance ID in an `.lgb` or `.sgb` buffer, skipping 48-byte `SGOverriddenLight` blocks.
pub fn extract_shared_group_overrides(file_bytes: &[u8]) -> HashMap<u32, HashMap<u32, bool>> {
    let mut out = HashMap::new();
    let Some(magic) = file_bytes.get(0..4) else {
        return out;
    };
    if magic == b"SGB1" {
        let Some(scn) = find_scn1_chunk(file_bytes) else {
            return out;
        };
        let (Ok(off_lg), Ok(num_lg)) = (
            read_i32(file_bytes, scn + 8),
            read_i32(file_bytes, scn + 12),
        ) else {
            return out;
        };
        let Some(lg_arr) = (scn + 8).checked_add_signed(off_lg as isize) else {
            return out;
        };
        for g in 0..num_lg.max(0) as usize {
            let lg = lg_arr + g * 16;
            let (Ok(loff_start), Ok(loff_cnt)) =
                (read_i32(file_bytes, lg + 8), read_i32(file_bytes, lg + 12))
            else {
                break;
            };
            let Some(arr) = lg.checked_add_signed(loff_start as isize) else {
                continue;
            };
            for i in 0..loff_cnt.max(0) as usize {
                let Ok(loff) = read_i32(file_bytes, arr + i * 4) else {
                    break;
                };
                if let Some(layer_off) = arr.checked_add_signed(loff as isize) {
                    collect_layer_sg_overrides(file_bytes, layer_off, &mut out);
                }
            }
        }
    } else if magic == b"LGB1" {
        let mut pos = 12usize;
        while pos + 24 <= file_bytes.len() {
            if file_bytes.get(pos..pos + 4) == Some(b"LGP1") {
                let csz = read_i32(file_bytes, pos + 4).unwrap_or(0);
                let arr = pos + 24;
                let cnt = read_i32(file_bytes, pos + 20).unwrap_or(0);
                for i in 0..cnt.max(0) as usize {
                    if let Ok(loff) = read_i32(file_bytes, arr + i * 4)
                        && let Some(layer_off) = arr.checked_add_signed(loff as isize)
                    {
                        collect_layer_sg_overrides(file_bytes, layer_off, &mut out);
                    }
                }
                pos += csz.max(8) as usize;
            } else {
                pos += 1;
            }
        }
    }
    out
}

fn collect_layer_sg_overrides(
    data: &[u8],
    layer_off: usize,
    out: &mut HashMap<u32, HashMap<u32, bool>>,
) {
    let (Ok(obj_rel), Ok(obj_cnt)) = (read_i32(data, layer_off + 8), read_i32(data, layer_off + 12))
    else {
        return;
    };
    let Some(obj_base) = layer_off.checked_add_signed(obj_rel as isize) else {
        return;
    };
    for k in 0..obj_cnt.max(0) as usize {
        let Ok(rel) = read_i32(data, obj_base + k * 4) else {
            break;
        };
        let Some(obj) = obj_base.checked_add_signed(rel as isize) else {
            continue;
        };
        if obj + 0x54 <= data.len()
            && read_i32(data, obj).ok() == Some(6)
            && let Ok(sg_id) = read_u32(data, obj + 4)
        {
            let sg = obj + 0x30;
            let ov_off = read_i32(data, sg + 0x08).unwrap_or(0);
            let ov_cnt = read_i32(data, sg + 0x0C).unwrap_or(0);
            let mp_off = read_i32(data, sg + 0x1C).unwrap_or(0);
            if ov_cnt > 0
                && ov_off > 0
                && mp_off > ov_off
                && (mp_off - ov_off) as usize == ov_cnt as usize * 12
                && let Some(rec_base) = sg.checked_add_signed(ov_off as isize)
            {
                let mut map = HashMap::new();
                for m in 0..ov_cnt as usize {
                    let rec = rec_base + m * 12;
                    if let (Ok(member_id), Ok(flags)) = (read_u32(data, rec), read_u32(data, rec + 4))
                    {
                        if (flags & 0x04) != 0 {
                            map.insert(member_id, false);
                        } else if (flags & 0x08) != 0 {
                            map.insert(member_id, true);
                        }
                    }
                }
                if !map.is_empty() {
                    out.insert(sg_id, map);
                }
            }
        }
    }
}

/// Reads retail `SharedGroupStainInfo.DefaultStainIndex` from raw `.sgb` `SCN1` housing settings
/// (`SharedGroup::LoadSgbHousingData` `0x140703fb4..0x140704145`: `*(i32*)(SCN1_payload + 0x2c)` -> `byte[0]`).
pub fn extract_sgb_default_stain(sgb_bytes: &[u8]) -> u8 {
    let Some(scn) = find_scn1_chunk(sgb_bytes) else {
        return 0;
    };
    let scn_payload = scn + 8;
    let extra_off = read_i32(sgb_bytes, scn_payload + 0x2c).unwrap_or(0);
    if extra_off > 0 {
        return scn_payload
            .checked_add(extra_off as usize)
            .and_then(|o| sgb_bytes.get(o).copied())
            .unwrap_or(0);
    }
    0
}
