use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};

use crate::renderer::camera::{Camera, write_mat4_rows};

pub(in crate::renderer) fn pack_directional_shadow_param(shadow_from_view: Mat4) -> [u8; 128] {
    let mut rows = [[0.0f32; 4]; 8];
    write_mat4_rows(&mut rows, 0, shadow_from_view, 4);
    rows[4] = [0.0, 0.0, 0.0, 0.0];
    rows[5] = [0.0, 0.0, 0.0, 1.0];
    let mut out = [0u8; 128];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(in crate::renderer) fn compute_shadow_focus_and_band(
    camera: &Camera,
    _key_dir: Vec3,
    bounds_min: Vec3,
    bounds_max: Vec3,
    territory_id: u16,
    is_indoor_housing: bool,
) -> (Vec3, f32, f32, f32, u8) {
    if territory_id == 0 {
        let center = 0.5 * (bounds_min + bounds_max);
        let radius = ((bounds_max - bounds_min).length() * 0.65).clamp(1.2, 16.0);
        (center, radius, 8.0, 20.0, 0)
    } else if is_indoor_housing {
        let focus = camera.pos + camera.forward() * 8.0;
        (focus, 20.0, 24.0, 56.0, 0)
    } else {
        let plane_y = if bounds_min.y.is_finite() && bounds_max.y.is_finite() {
            0.5 * (bounds_min.y + bounds_max.y)
        } else {
            0.0
        };
        let fwd = camera.forward();
        let t = if fwd.y < -0.05 {
            ((plane_y - camera.pos.y) / fwd.y).clamp(8.0, 90.0)
        } else {
            24.0
        };
        let focus = camera.pos + fwd * t;
        let ext = (t * 0.85).clamp(28.0, 96.0);
        let eye_dist = (ext * 1.8).max(64.0);
        let far_z = eye_dist + ext * 2.4;
        (focus, ext, eye_dist, far_z, 0)
    }
}

pub(in crate::renderer) fn compute_shadow_matrices_from_focus(
    focus: Vec3,
    ext: f32,
    eye_dist: f32,
    far_z: f32,
    key_dir: Vec3,
) -> (Mat4, Mat4) {
    let eye = focus + key_dir * eye_dist;
    let shadow_view = shadow_look_at_rh(eye, focus, Vec3::Z);
    let shadow_proj = shadow_ortho_rh(-ext, ext, -ext, ext, 0.25, far_z);
    (shadow_view, shadow_proj)
}

fn shadow_look_at_rh(eye: Vec3, focus: Vec3, up: Vec3) -> Mat4 {
    let f = (focus - eye).normalize_or(Vec3::NEG_Y);
    let ref_up = if f.cross(up).length_squared() < 1e-6 {
        Vec3::X
    } else {
        up
    };
    let s = f.cross(ref_up).normalize();
    let u = s.cross(f);
    Mat4::from_rows(
        Vec4::new(s.x, s.y, s.z, -s.dot(eye)),
        Vec4::new(u.x, u.y, u.z, -u.dot(eye)),
        Vec4::new(-f.x, -f.y, -f.z, f.dot(eye)),
        Vec4::new(0.0, 0.0, 0.0, 1.0),
    )
}

fn shadow_ortho_rh(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
    let inv_w = 1.0 / (right - left);
    let inv_h = 1.0 / (top - bottom);
    let inv_d = 1.0 / (far - near);
    Mat4::from_cols(
        Vec4::new(2.0 * inv_w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 * inv_h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -inv_d, 0.0),
        Vec4::new(
            -(right + left) * inv_w,
            -(top + bottom) * inv_h,
            -near * inv_d,
            1.0,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outdoor_shadow_focus_adapts_for_closeup_and_aerial_views() {
        let bmin = Vec3::new(-18.0, -1.0, -18.0);
        let bmax = Vec3::new(18.0, 14.0, 18.0);
        let key = Vec3::new(0.3, 0.9, 0.3).normalize();

        let close_cam = Camera::look_at(Vec3::new(0.0, 6.0, 16.0), Vec3::new(0.0, 3.0, 0.0));
        let (c_focus, c_ext, c_eye, c_far, _) =
            compute_shadow_focus_and_band(&close_cam, key, bmin, bmax, 339, false);
        assert!((28.0..=96.0).contains(&c_ext));
        assert!(c_far > c_eye);
        assert!(c_focus.length() < 40.0);

        let aerial_cam = Camera::look_at(Vec3::new(0.0, 48.0, 48.0), Vec3::new(0.0, 0.0, 0.0));
        let (a_focus, a_ext, a_eye, a_far, _) =
            compute_shadow_focus_and_band(&aerial_cam, key, bmin, bmax, 339, false);
        assert!(
            a_ext > c_ext,
            "aerial shadow extent {a_ext} should expand past closeup {c_ext}"
        );
        assert!(a_far > a_eye);
        assert!(a_focus.y.abs() < 15.0);
    }
}
