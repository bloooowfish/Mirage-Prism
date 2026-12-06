use glam::{Mat4, Vec3};

use crate::renderer::omni_shadow::{
    TETRA_FACES, TETRA_FOV_DEG, frustum_reach, perspective_rh_d3d11, shadow_look_at_rh_dir,
};

fn tetra_view_projs(pos: Vec3, near: f32, far: f32) -> Vec<Mat4> {
    let proj = perspective_rh_d3d11(TETRA_FOV_DEG.to_radians(), 1.0, near, far);
    TETRA_FACES
        .iter()
        .map(|&dir| proj * shadow_look_at_rh_dir(pos, dir, Vec3::Y))
        .collect()
}

fn inside(reach: (Vec3, Vec3), p: Vec3) -> bool {
    p.cmpge(reach.0).all() && p.cmple(reach.1).all()
}

#[test]
fn reach_box_contains_every_point_of_every_face_frustum() {
    let pos = Vec3::new(812.5, -31.25, 1440.0);
    let vps = tetra_view_projs(pos, 0.1, 24.0);
    let reach = frustum_reach(&vps).expect("finite frustums");
    for vp in &vps {
        let inv = vp.inverse();
        for xi in 0..=8 {
            for yi in 0..=8 {
                for zi in 0..=8 {
                    let ndc = Vec3::new(
                        xi as f32 / 4.0 - 1.0,
                        yi as f32 / 4.0 - 1.0,
                        zi as f32 / 8.0,
                    );
                    let p = inv.project_point3(ndc);
                    assert!(inside(reach, p), "{p} outside {reach:?}");
                }
            }
        }
    }
}

#[test]
fn reach_box_stays_near_the_light() {
    let pos = Vec3::new(-200.0, 12.0, 35.0);
    let far = 16.0;
    let (lo, hi) = frustum_reach(&tetra_view_projs(pos, 0.1, far)).expect("finite frustums");
    assert!(inside((lo, hi), pos));
    // The far corners of a wide face reach past `far`, but not unboundedly.
    assert!((hi - lo).max_element() < 8.0 * far, "{lo} {hi}");
    assert!(!inside((lo, hi), pos + Vec3::new(10.0 * far, 0.0, 0.0)));
}

#[test]
fn degenerate_matrix_has_no_reach() {
    assert!(frustum_reach(&[Mat4::ZERO]).is_none());
}
