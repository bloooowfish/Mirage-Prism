use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct StaticRenderKey {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) cam_pos_bits: [u32; 3],
    pub(super) cam_fwd_bits: [u32; 3],
    pub(super) cam_fov_bits: u32,
    pub(super) options: RenderOptions,
    pub(super) anim_motion_epoch: u64,
    pub(super) batch_count: usize,
    pub(super) draw_calls: usize,
}

impl StaticRenderKey {
    pub(super) fn capture(
        camera: &Camera,
        options: RenderOptions,
        width: u32,
        height: u32,
        anim_motion_epoch: u64,
        batch_count: usize,
        draw_calls: usize,
    ) -> Self {
        let fwd = camera.forward();
        Self {
            width,
            height,
            cam_pos_bits: [
                camera.pos.x.to_bits(),
                camera.pos.y.to_bits(),
                camera.pos.z.to_bits(),
            ],
            cam_fwd_bits: [fwd.x.to_bits(), fwd.y.to_bits(), fwd.z.to_bits()],
            cam_fov_bits: camera.fov_y_rad.to_bits(),
            options,
            anim_motion_epoch,
            batch_count,
            draw_calls,
        }
    }
}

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
    start_time: Instant,
    pub(super) synthetic_elapsed_sec: Option<f32>,
    pub(super) prev_elapsed_sec: f32,
    pub(super) anim_time_sec: f32,
    pub(super) last_wall_elapsed_sec: Option<f32>,
    pub(super) prev_enable_sgb_anim: bool,
    pub(super) last_depth_valid: bool,
    pub(super) last_depth_show_furniture: bool,
    pub(super) converged_static_frames: u32,
    pub(super) last_static_key: Option<StaticRenderKey>,
    pub(super) last_frame_had_water: bool,
    pub(super) last_frame_precipitating: bool,
}

impl FrameClockAndHistory {
    pub(super) fn last_jitter(&self) -> [f32; 2] {
        self.prev_jitter
    }

    pub(super) fn elapsed_seconds(&self) -> f32 {
        self.synthetic_elapsed_sec
            .unwrap_or_else(|| self.start_time.elapsed().as_secs_f32())
    }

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
            last_depth_valid: false,
            last_depth_show_furniture: true,
            converged_static_frames: 0,
            last_static_key: None,
            last_frame_had_water: false,
            last_frame_precipitating: false,
        }
    }
}

use crate::assets::env::EvaluatedEnv;

pub(crate) struct FrameInputs<'a> {
    pub(crate) camera: &'a Camera,
    pub(crate) frustum: &'a Frustum,
    pub(crate) use_hiz: bool,
    pub(crate) view: Mat4,
    pub(crate) prev_view: Mat4,
    pub(crate) proj: Mat4,
    pub(crate) vp_mat: Mat4,
    pub(crate) eval_env: &'a EvaluatedEnv,
    pub(crate) level_scale: f32,
    pub(crate) sky_vis: f32,
    pub(crate) elapsed_sec: f32,
    pub(crate) prev_elapsed_sec: f32,
    pub(crate) hdr_scale: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) vp: &'a D3D11_VIEWPORT,
    pub(crate) dt_sec: f32,
    pub(crate) cam_vel_mat: Mat4,
    pub(crate) options: RenderOptions,
}

impl FrameClockAndHistory {
    pub(super) fn reset_view(&mut self) {
        self.prev_view = None;
        self.prev_proj = None;
        self.prev_proj_unjittered = None;
        self.prev_jitter = [0.0, 0.0];
        self.prev_waving_bytes = None;
        self.frame_index = 0;
        self.last_depth_valid = false;
        self.reset_convergence();
    }
    pub(super) fn discard_incomplete_frame(&mut self) {
        self.force_camera_cut = true;
        self.last_depth_valid = false;
        self.reset_convergence();
    }
    pub(super) fn reset_convergence(&mut self) {
        self.converged_static_frames = 0;
        self.last_static_key = None;
    }

    pub(super) fn matching_depth_view_and_proj(
        &self,
        view_proj: Mat4,
        show_furniture: bool,
    ) -> Option<(Mat4, Mat4)> {
        if !self.last_depth_valid || self.last_depth_show_furniture != show_furniture {
            return None;
        }
        let (Some(view), Some(proj), Some(proj_un)) =
            (self.prev_view, self.prev_proj, self.prev_proj_unjittered)
        else {
            return None;
        };
        let rendered_un = proj_un * view;
        if !mat4_cols_close(rendered_un, view_proj, 1e-3) {
            return None;
        }
        Some((view, proj))
    }

    pub(super) fn animation_time(
        &mut self,
        elapsed_sec: f32,
        cam_jumped: bool,
        options: RenderOptions,
    ) -> (f32, bool) {
        let reset_velocity =
            cam_jumped || options.scene.enable_sgb_anim != self.prev_enable_sgb_anim;
        self.prev_enable_sgb_anim = options.scene.enable_sgb_anim;
        let clock = if let Some(synthetic) = self.synthetic_elapsed_sec {
            synthetic * options.scene.sgb_anim_speed
        } else {
            let step = self
                .last_wall_elapsed_sec
                .replace(elapsed_sec)
                .map_or(0.0, |previous| (elapsed_sec - previous).clamp(0.0, 0.1));
            if options.scene.enable_sgb_anim {
                self.anim_time_sec += step * options.scene.sgb_anim_speed;
            }
            self.anim_time_sec
        };
        (
            if options.scene.enable_sgb_anim {
                clock
            } else {
                0.0
            },
            reset_velocity,
        )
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
        self.last_depth_valid = frame.options.scene.debug_mode != 7;
        self.last_depth_show_furniture = frame.options.scene.show_furniture;
    }

    pub(super) fn record_static_frame(&mut self, key: StaticRenderKey) {
        if self.last_static_key == Some(key) {
            self.converged_static_frames = self.converged_static_frames.saturating_add(1);
        } else {
            self.converged_static_frames = 0;
            self.last_static_key = Some(key);
        }
    }
}

fn mat4_cols_close(a: Mat4, b: Mat4, tol: f32) -> bool {
    (a.x_axis - b.x_axis).abs().max_element() <= tol
        && (a.y_axis - b.y_axis).abs().max_element() <= tol
        && (a.z_axis - b.z_axis).abs().max_element() <= tol
        && (a.w_axis - b.w_axis).abs().max_element() <= tol
}
#[cfg(test)]
mod tests {
    use super::*;
    impl crate::tests::logic::core_regressions::FrameHistory {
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
