use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};

use crate::renderer::camera::{Camera, write_mat4_rows};
use crate::renderer::types::DIR_SHADOW_CASCADE_COUNT;

pub(crate) fn pack_directional_shadow_param(shadow_from_view: Mat4) -> [u8; 128] {
    let mut rows = [[0.0f32; 4]; 8];
    write_mat4_rows(&mut rows, 0, shadow_from_view, 4);
    rows[4] = [0.0, 0.0, 0.0, 0.0];
    rows[5] = [0.0, 0.0, 0.0, 1.0];
    let mut out = [0u8; 128];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(crate) fn pack_csm_resolve_param(
    shadow_from_view: &[Mat4; DIR_SHADOW_CASCADE_COUNT],
    count: usize,
    fade_start: f32,
    fade_end: f32,
    map_size: u32,
    softness: crate::renderer::types::ShadowSoftness,
) -> [u8; 224] {
    let mut rows = [[0.0f32; 4]; 14];
    for (ci, &mat) in shadow_from_view.iter().enumerate() {
        write_mat4_rows(&mut rows, ci * 4, mat, 4);
    }
    let inv_span = if fade_end > fade_start {
        1.0 / (fade_end - fade_start)
    } else {
        0.0
    };
    rows[12] = [fade_start, inv_span, count as f32, 0.06];
    let inv_size = 1.0 / map_size.max(1) as f32;
    rows[13] = [inv_size, inv_size, softness.index() as f32, 0.0];
    let mut out = [0u8; 224];
    out.copy_from_slice(cast_slice(&rows));
    out
}

pub(crate) struct DirShadowContext<'a> {
    pub camera: &'a Camera,
    pub aspect: f32,
    pub key_dir: Vec3,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub territory_id: u16,
    pub is_indoor_housing: bool,
    pub map_size: u32,
    pub max_cascades: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CascadeSpec {
    pub focus: Vec3,
    pub ext: f32,
    pub eye_dist: f32,
    pub far_z: f32,
    pub cache_tol_center: f32,
    pub cache_tol_ext: f32,
}

impl Default for CascadeSpec {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            ext: 20.0,
            eye_dist: 24.0,
            far_z: 56.0,
            cache_tol_center: 1.25,
            cache_tol_ext: 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DirShadowPlan {
    pub count: usize,
    pub cascades: [CascadeSpec; DIR_SHADOW_CASCADE_COUNT],
    pub fade_start: f32,
    pub fade_end: f32,
}

fn shadow_light_basis(key_dir: Vec3) -> (Vec3, Vec3, Vec3) {
    let f = (-key_dir).normalize_or(Vec3::NEG_Y);
    let ref_up = if f.cross(Vec3::Z).length_squared() < 1e-6 {
        Vec3::X
    } else {
        Vec3::Z
    };
    let s = f.cross(ref_up).normalize();
    let u = s.cross(f);
    (s, u, f)
}

fn snap_focus_to_texels(world_center: Vec3, ext: f32, key_dir: Vec3, map_size: u32) -> Vec3 {
    let texel_world = (2.0 * ext) / map_size.max(1) as f32;
    let (s, u, f) = shadow_light_basis(key_dir);
    let lx = (world_center.dot(s) / texel_world).floor() * texel_world;
    let ly = (world_center.dot(u) / texel_world).floor() * texel_world;
    let lz = world_center.dot(f);
    s * lx + u * ly + f * lz
}

pub(crate) fn compute_directional_shadow_plan(ctx: &DirShadowContext<'_>) -> DirShadowPlan {
    let mut cascades = [CascadeSpec::default(); DIR_SHADOW_CASCADE_COUNT];
    if ctx.territory_id == 0 {
        let center = 0.5 * (ctx.bounds_min + ctx.bounds_max);
        let radius = ((ctx.bounds_max - ctx.bounds_min).length() * 0.65).clamp(1.2, 16.0);
        cascades[0] = CascadeSpec {
            focus: center,
            ext: radius,
            eye_dist: 8.0,
            far_z: 20.0,
            cache_tol_center: 1.25,
            cache_tol_ext: 0.25,
        };
        return DirShadowPlan {
            count: 1,
            cascades,
            fade_start: 10_000.0,
            fade_end: 10_000.0,
        };
    }
    if ctx.is_indoor_housing {
        let focus = snap_focus_to_texels(
            ctx.camera.pos + ctx.camera.forward() * 8.0,
            20.0,
            ctx.key_dir,
            ctx.map_size,
        );
        cascades[0] = CascadeSpec {
            focus,
            ext: 20.0,
            eye_dist: 24.0,
            far_z: 56.0,
            cache_tol_center: 1.25,
            cache_tol_ext: 0.25,
        };
        return DirShadowPlan {
            count: 1,
            cascades,
            fade_start: 10_000.0,
            fade_end: 10_000.0,
        };
    }

    let tan_y = (ctx.camera.fov_y_rad * 0.5).tan();
    let tan_x = tan_y * ctx.aspect.max(0.01);
    let k2 = tan_x * tan_x + tan_y * tan_y;
    let active_count = ctx.max_cascades.clamp(1, DIR_SHADOW_CASCADE_COUNT);
    let slices = [
        (ctx.camera.near.max(0.1), 22.0f32, 1.0f32, 0.35f32, 0.25f32),
        (18.0, 62.0, 2.5, 1.0, 0.5),
        (54.0, 150.0, 5.0, 2.0, 1.0),
    ];
    for (ci, (zn, zf, pad, tol_c, tol_e)) in slices.into_iter().take(active_count).enumerate() {
        let z_c = (0.5 * (zn + zf) * (1.0 + k2)).clamp(zn, zf);
        let r2_n = (z_c - zn).powi(2) + zn * zn * k2;
        let r2_f = (zf - z_c).powi(2) + zf * zf * k2;
        let raw_radius = r2_n.max(r2_f).sqrt();
        let ext = ((raw_radius + pad) * 16.0).ceil() / 16.0;
        let world_center = ctx.camera.pos + ctx.camera.forward() * z_c;
        let focus = snap_focus_to_texels(world_center, ext, ctx.key_dir, ctx.map_size);
        let eye_dist = (ext + 120.0).max(120.0);
        let far_z = eye_dist + ext + 120.0;
        cascades[ci] = CascadeSpec {
            focus,
            ext,
            eye_dist,
            far_z,
            cache_tol_center: tol_c,
            cache_tol_ext: tol_e,
        };
    }
    let (fade_start, fade_end) = match active_count {
        1 => (18.0, 22.0),
        2 => (52.0, 62.0),
        _ => (130.0, 150.0),
    };
    DirShadowPlan {
        count: active_count,
        cascades,
        fade_start,
        fade_end,
    }
}

pub(crate) fn compute_shadow_matrices_from_focus(
    focus: Vec3,
    ext: f32,
    eye_dist: f32,
    far_z: f32,
    key_dir: Vec3,
) -> (Mat4, Mat4) {
    let eye = focus + key_dir * eye_dist;
    let shadow_view = shadow_look_at_rh(eye, focus, key_dir);
    let shadow_proj = shadow_ortho_rh(-ext, ext, -ext, ext, 0.25, far_z);
    (shadow_view, shadow_proj)
}

fn shadow_look_at_rh(eye: Vec3, focus: Vec3, key_dir: Vec3) -> Mat4 {
    let dir = (focus - eye).normalize_or(-key_dir);
    let (s, u, f) = shadow_light_basis(-dir);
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

    fn frustum_sample_world(cam: &Camera, aspect: f32, dist: f32, ndc_x: f32, ndc_y: f32) -> Vec3 {
        let tan_y = (cam.fov_y_rad * 0.5).tan();
        let tan_x = tan_y * aspect;
        let f = cam.forward();
        let s = f.cross(Vec3::Y).normalize();
        let u = s.cross(f);
        cam.pos + f * dist + s * (ndc_x * dist * tan_x) + u * (ndc_y * dist * tan_y)
    }

    #[test]
    fn outdoor_csm_covers_full_frustum_at_closeup_medium_and_aerial_views() {
        let bmin = Vec3::new(-18.0, -1.0, -18.0);
        let bmax = Vec3::new(18.0, 14.0, 18.0);
        let key = Vec3::new(0.3, 0.9, 0.3).normalize();
        let aspect = 16.0 / 9.0;
        let tex_bias = Mat4::from_cols(
            Vec4::new(0.5, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.5, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.5, 0.5, 0.0, 1.0),
        );

        let cameras = [
            Camera::look_at(Vec3::new(0.0, 2.5, 16.0), Vec3::new(0.0, 2.5, 0.0)),
            Camera::look_at(Vec3::new(0.0, 14.0, 32.0), Vec3::new(0.0, 2.0, 0.0)),
            Camera::look_at(Vec3::new(0.0, 48.0, 48.0), Vec3::new(0.0, 0.0, 0.0)),
        ];
        for cam in &cameras {
            let plan = compute_directional_shadow_plan(&DirShadowContext {
                camera: cam,
                aspect,
                key_dir: key,
                bounds_min: bmin,
                bounds_max: bmax,
                territory_id: 339,
                is_indoor_housing: false,
                map_size: 2048,
                max_cascades: DIR_SHADOW_CASCADE_COUNT,
            });
            assert_eq!(plan.count, DIR_SHADOW_CASCADE_COUNT);
            let mats: Vec<Mat4> = plan.cascades[..plan.count]
                .iter()
                .map(|c| {
                    let (sv, sp) = compute_shadow_matrices_from_focus(
                        c.focus, c.ext, c.eye_dist, c.far_z, key,
                    );
                    tex_bias * sp * sv
                })
                .collect();

            for dist in [0.5f32, 5.0, 19.0, 25.0, 58.0, 80.0, 120.0, 145.0] {
                for ndc_x in [-0.95f32, 0.0, 0.95] {
                    for ndc_y in [-0.95f32, 0.0, 0.95] {
                        let p = frustum_sample_world(cam, aspect, dist, ndc_x, ndc_y);
                        let covered = mats.iter().any(|&m| {
                            let uvw = m.project_point3(p);
                            (0.005..=0.995).contains(&uvw.x)
                                && (0.005..=0.995).contains(&uvw.y)
                                && (0.005..=0.995).contains(&uvw.z)
                        });
                        assert!(
                            covered,
                            "point {p:?} at dist={dist} ndc=({ndc_x},{ndc_y}) outside all cascades"
                        );
                    }
                }
            }
        }

        // Verify a background tree at x=40m in front of the camera stays covered across smooth zoom 10m..90m.
        let tree = Vec3::new(40.0, 2.0, 0.0);
        for d in [10.0f32, 22.0, 35.0, 55.0, 75.0, 90.0] {
            let cam = Camera::look_at(Vec3::new(40.0 - d, 4.0, 0.0), tree);
            let plan = compute_directional_shadow_plan(&DirShadowContext {
                camera: &cam,
                aspect,
                key_dir: key,
                bounds_min: bmin,
                bounds_max: bmax,
                territory_id: 339,
                is_indoor_housing: false,
                map_size: 2048,
                max_cascades: DIR_SHADOW_CASCADE_COUNT,
            });
            let covered = plan.cascades[..plan.count].iter().any(|c| {
                let (sv, sp) =
                    compute_shadow_matrices_from_focus(c.focus, c.ext, c.eye_dist, c.far_z, key);
                let uvw = (tex_bias * sp * sv).project_point3(tree);
                (0.005..=0.995).contains(&uvw.x)
                    && (0.005..=0.995).contains(&uvw.y)
                    && (0.005..=0.995).contains(&uvw.z)
            });
            assert!(
                covered,
                "background tree popped out of CSM at zoom dist={d}"
            );
        }
    }

    #[test]
    fn outdoor_csm_extents_are_invariant_to_camera_rotation_and_translation() {
        let bmin = Vec3::new(-18.0, -1.0, -18.0);
        let bmax = Vec3::new(18.0, 14.0, 18.0);
        let key = Vec3::new(0.3, 0.9, 0.3).normalize();
        let aspect = 16.0 / 9.0;

        let base = Camera::look_at(Vec3::new(0.0, 3.0, 10.0), Vec3::ZERO);
        let base_plan = compute_directional_shadow_plan(&DirShadowContext {
            camera: &base,
            aspect,
            key_dir: key,
            bounds_min: bmin,
            bounds_max: bmax,
            territory_id: 339,
            is_indoor_housing: false,
            map_size: 2048,
            max_cascades: DIR_SHADOW_CASCADE_COUNT,
        });

        let rotated = Camera::look_at(Vec3::new(25.0, 42.0, -18.0), Vec3::new(-4.0, 0.0, 12.0));
        let rot_plan = compute_directional_shadow_plan(&DirShadowContext {
            camera: &rotated,
            aspect,
            key_dir: key,
            bounds_min: bmin,
            bounds_max: bmax,
            territory_id: 339,
            is_indoor_housing: false,
            map_size: 2048,
            max_cascades: DIR_SHADOW_CASCADE_COUNT,
        });
        for i in 0..DIR_SHADOW_CASCADE_COUNT {
            assert_eq!(base_plan.cascades[i].ext, rot_plan.cascades[i].ext);
        }
    }

    #[test]
    fn texel_snapping_moves_focus_by_integer_light_texels() {
        let key = Vec3::new(0.3, 0.9, 0.3).normalize();
        let (s, u, _) = shadow_light_basis(key);
        let ext = 32.0;
        let map_size = 2048;
        let texel_world = (2.0 * ext) / map_size as f32;
        let snapped = snap_focus_to_texels(Vec3::new(12.345, 6.789, -4.321), ext, key, map_size);
        let sx = snapped.dot(s) / texel_world;
        let sy = snapped.dot(u) / texel_world;
        assert!((sx - sx.round()).abs() < 1e-4, "sx={sx} not integer texel");
        assert!((sy - sy.round()).abs() < 1e-4, "sy={sy} not integer texel");
    }

    #[test]
    fn studio_territory_zero_uses_single_cascade_without_distance_fade() {
        let cam = Camera::default();
        let plan = compute_directional_shadow_plan(&DirShadowContext {
            camera: &cam,
            aspect: 16.0 / 9.0,
            key_dir: Vec3::Y,
            bounds_min: Vec3::splat(-4.0),
            bounds_max: Vec3::splat(4.0),
            territory_id: 0,
            is_indoor_housing: false,
            map_size: 2048,
            max_cascades: DIR_SHADOW_CASCADE_COUNT,
        });
        assert_eq!(plan.count, 1);
        assert!(plan.fade_end <= plan.fade_start);
    }

    #[test]
    fn outdoor_csm_honors_cascade_count_limit() {
        let cam = Camera::look_at(Vec3::new(0.0, 3.0, 10.0), Vec3::ZERO);
        for max_cascades in [1usize, 2, 3] {
            let plan = compute_directional_shadow_plan(&DirShadowContext {
                camera: &cam,
                aspect: 16.0 / 9.0,
                key_dir: Vec3::new(0.3, 0.9, 0.3).normalize(),
                bounds_min: Vec3::splat(-18.0),
                bounds_max: Vec3::splat(18.0),
                territory_id: 339,
                is_indoor_housing: false,
                map_size: 1024,
                max_cascades,
            });
            assert_eq!(plan.count, max_cascades);
        }
    }
}
