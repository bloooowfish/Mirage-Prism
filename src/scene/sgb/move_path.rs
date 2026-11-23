use std::f32::consts::TAU;

use glam::{EulerRot, Quat, Vec3};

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
    #[expect(
        dead_code,
        reason = "preserves the path's authored swing rotation amplitude"
    )]
    pub swing_rotation: [f32; 2],
    #[expect(
        dead_code,
        reason = "preserves the path's authored swing rotation rate"
    )]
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
        let swing_period =
            (0.5 * (self.swing_move_speed_range[0] + self.swing_move_speed_range[1])).max(1.0)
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
