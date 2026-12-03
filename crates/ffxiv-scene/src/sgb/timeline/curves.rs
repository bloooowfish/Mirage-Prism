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
    pub hold_end_pose: bool,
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
            hold_end_pose: false,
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
        self.pos
            .iter()
            .chain(self.rot_deg.iter())
            .chain(self.scale.iter())
            .filter_map(|c| c.last().map(|k| k.time_sec))
            .fold(0.0f32, f32::max)
    }

    pub fn eval(
        &self,
        elapsed_sec: f32,
        fallback_pos: [f32; 3],
        fallback_rot_rad: [f32; 3],
        fallback_scale: [f32; 3],
    ) -> ([f32; 3], [f32; 3], [f32; 3]) {
        if !self.hold_end_pose && elapsed_sec + 1e-5 < self.start_sec {
            return (fallback_pos, fallback_rot_rad, fallback_scale);
        }
        let t = if self.hold_end_pose {
            self.duration_sec.max(self.max_time_sec())
        } else {
            let local = (elapsed_sec - self.start_sec).max(0.0);
            if self.duration_sec > 1e-4 {
                if self.loop_anim {
                    local.rem_euclid(self.duration_sec)
                } else {
                    local.min(self.duration_sec)
                }
            } else {
                local
            }
        };
        let p = eval_axis_triple(
            &self.pos,
            t,
            fallback_pos,
            (self.channel_mask & 0x01) != 0,
            false,
        );
        let r = eval_axis_triple(
            &self.rot_deg,
            t,
            fallback_rot_rad,
            (self.channel_mask & 0x02) != 0,
            true,
        );
        let s = eval_axis_triple(
            &self.scale,
            t,
            fallback_scale,
            (self.channel_mask & 0x04) != 0,
            false,
        );
        (p, r, s)
    }
}

fn eval_axis_triple(
    axes: &[Vec<TmfcKeyframe>; 3],
    t: f32,
    fallback: [f32; 3],
    enabled: bool,
    deg_to_rad: bool,
) -> [f32; 3] {
    if !enabled {
        return fallback;
    }
    [0, 1, 2].map(|i| {
        if deg_to_rad && !axes[i].is_empty() {
            eval_curve(&axes[i], t, 0.0).to_radians()
        } else {
            eval_curve(&axes[i], t, fallback[i])
        }
    })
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
            h00 * a.value + h10 * (a.out_tangent * dt) + h01 * b.value + h11 * (b.in_tangent * dt)
        }
        // Mode 1: Linear interpolation.
        1 => a.value + (b.value - a.value) * s,
        // Mode 2+: Step/constant hold.
        _ => a.value,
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
