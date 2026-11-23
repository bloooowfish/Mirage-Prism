use super::*;

pub(super) struct FrameClockAndHistory {
    force_camera_cut: bool,
    pub(super) prev_view: Option<Mat4>,
    pub(super) prev_proj: Option<Mat4>,
    pub(super) prev_proj_unjittered: Option<Mat4>,
    pub(super) prev_jitter: [f32; 2],
    pub(super) prev_waving_bytes: Option<[u8; 48]>,
    pub(super) prev_cam_pos: Vec3,
    pub(super) prev_cam_forward: Vec3,
    pub(super) frame_index: u32,
    pub(super) start_time: Instant,
    pub(super) synthetic_elapsed_sec: Option<f32>,
    pub(super) prev_elapsed_sec: f32,
    pub(super) anim_time_sec: f32,
    pub(super) last_wall_elapsed_sec: Option<f32>,
    pub(super) prev_enable_sgb_anim: bool,
    pub(super) anim_motion_epoch: u64,
    pub(super) last_sgb_anim_eval: Option<(bool, f32, f32)>,
}

impl FrameClockAndHistory {
    pub(super) fn new() -> Self {
        Self {
            force_camera_cut: false,
            prev_view: None,
            prev_proj: None,
            prev_proj_unjittered: None,
            prev_jitter: [0.0, 0.0],
            prev_waving_bytes: None,
            prev_cam_pos: Vec3::ZERO,
            prev_cam_forward: Vec3::NEG_Z,
            frame_index: 0,
            start_time: Instant::now(),
            synthetic_elapsed_sec: None,
            prev_elapsed_sec: 0.0,
            anim_time_sec: 0.0,
            last_wall_elapsed_sec: None,
            prev_enable_sgb_anim: true,
            anim_motion_epoch: 0,
            last_sgb_anim_eval: None,
        }
    }
}

use crate::assets::env::EvaluatedEnv;

pub(super) struct FrameInputs<'a> {
    pub(super) camera: &'a Camera,
    pub(super) frustum: &'a Frustum,
    pub(super) use_hiz: bool,
    pub(super) view: Mat4,
    pub(super) prev_view: Mat4,
    pub(super) proj: Mat4,
    pub(super) vp_mat: Mat4,
    pub(super) eval_env: &'a EvaluatedEnv,
    pub(super) level_scale: f32,
    pub(super) sky_vis: f32,
    pub(super) elapsed_sec: f32,
    pub(super) prev_elapsed_sec: f32,
    pub(super) hdr_scale: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) vp: &'a D3D11_VIEWPORT,
    pub(super) dt_sec: f32,
    pub(super) cam_vel_mat: Mat4,
    pub(super) options: RenderOptions,
}

impl FrameClockAndHistory {
    pub(super) fn reset_view(&mut self) {
        self.prev_view = None;
        self.prev_proj = None;
        self.prev_proj_unjittered = None;
        self.prev_jitter = [0.0, 0.0];
        self.prev_waving_bytes = None;
        self.frame_index = 0;
    }
    pub(super) fn discard_incomplete_frame(&mut self) {
        self.force_camera_cut = true;
    }

    pub(super) fn animation_time(
        &mut self,
        elapsed_sec: f32,
        cam_jumped: bool,
        options: RenderOptions,
    ) -> (f32, bool) {
        let (anim_t, anim_reset_vel) = if let Some(synth) = self.synthetic_elapsed_sec {
            let t = if options.enable_sgb_anim {
                synth * options.sgb_anim_speed
            } else {
                0.0
            };
            (
                t,
                cam_jumped || options.enable_sgb_anim != self.prev_enable_sgb_anim,
            )
        } else {
            let dt_wall = self
                .last_wall_elapsed_sec
                .map(|prev| (elapsed_sec - prev).clamp(0.0, 0.1))
                .unwrap_or(0.0);
            self.last_wall_elapsed_sec = Some(elapsed_sec);
            if options.enable_sgb_anim {
                self.anim_time_sec += dt_wall * options.sgb_anim_speed;
            }
            let t = if options.enable_sgb_anim {
                self.anim_time_sec
            } else {
                0.0
            };
            (
                t,
                cam_jumped || options.enable_sgb_anim != self.prev_enable_sgb_anim,
            )
        };
        self.prev_enable_sgb_anim = options.enable_sgb_anim;
        (anim_t, anim_reset_vel)
    }

    pub(super) fn camera_jumped(&self, camera: &Camera) -> bool {
        self.force_camera_cut
            || self.prev_view.is_none()
            || camera.pos.distance(self.prev_cam_pos) > 2.5
            || camera.forward().dot(self.prev_cam_forward) < 0.7
    }
    pub(super) fn complete_frame(
        &mut self,
        frame: &FrameInputs<'_>,
        projection_unjittered: Mat4,
        jitter: [f32; 2],
        waving: [u8; 48],
    ) {
        self.force_camera_cut = false;
        self.prev_view = Some(frame.view);
        self.prev_proj = Some(frame.proj);
        self.prev_proj_unjittered = Some(projection_unjittered);
        self.prev_jitter = jitter;
        self.prev_waving_bytes = Some(waving);
        self.prev_cam_pos = frame.camera.pos;
        self.prev_cam_forward = frame.camera.forward();
        self.prev_elapsed_sec = frame.elapsed_sec;
        self.frame_index = self.frame_index.wrapping_add(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    impl crate::tests::logic::regressions::FrameHistory {
        pub(crate) fn camera_jump_and_resize_invalidate_view_history() {
            let camera = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
            let mut h = FrameClockAndHistory::new();
            assert!(h.camera_jumped(&camera));
            h.prev_view = Some(camera.view_matrix());
            h.prev_cam_pos = camera.pos;
            h.prev_cam_forward = camera.forward();
            assert!(!h.camera_jumped(&camera));
            assert!(h.camera_jumped(&Camera::look_at(Vec3::X * 3.0, Vec3::X * 3.0 + Vec3::NEG_Z)));
            assert!(h.camera_jumped(&Camera::look_at(Vec3::ZERO, Vec3::X)));
            h.frame_index = 7;
            let completed = h.prev_view;
            h.discard_incomplete_frame();
            assert_eq!(h.prev_view, completed);
            assert_eq!(h.frame_index, 7);
            assert!(h.camera_jumped(&camera));
            h.frame_index = 8;
            h.prev_waving_bytes = Some([1; 48]);
            h.prev_jitter = [1.0, 1.0];
            h.reset_view();
            assert!(h.camera_jumped(&camera));
            assert!(h.prev_waving_bytes.is_none());
            assert_eq!(h.prev_jitter, [0.0; 2]);
            assert_eq!(h.frame_index, 0);
        }
    }
}
