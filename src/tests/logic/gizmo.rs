use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use glam::{Quat, Vec3};

use crate::editor::gizmo::{
    GIZMO_SCALE_FACTOR, GIZMO_SCALE_MAX, GIZMO_SCALE_MIN, GizmoBasis, ROTATE_RING_RADIUS,
    ROTATE_TUBE_RADIUS, hit_test_gizmo, hit_test_gizmo_oriented, solve_axis_drag, solve_plane_drag,
    solve_yaw_drag,
};
use crate::editor::picking::PickRay;
use crate::window::arbitration::{EditTool, GizmoHandle};

fn unit_basis(origin: Vec3) -> GizmoBasis {
    GizmoBasis {
        origin,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        scale: 1.0,
    }
}

#[test]
fn gizmo_basis_constant_screen_scale_and_local_yaw_axes() {
    let origin = Vec3::new(1.0, 2.0, -3.0);
    let fov_y = 0.78f32;
    let dist = 10.0f32;
    let basis = GizmoBasis::new(origin, None, origin + Vec3::new(0.0, 0.0, dist), fov_y);
    let expected_scale = dist * (fov_y * 0.5).tan() * GIZMO_SCALE_FACTOR;
    assert!((basis.scale - expected_scale).abs() < 1e-5);
    assert_eq!(basis.axes, [Vec3::X, Vec3::Y, Vec3::Z]);

    // Clamping near and far extremes.
    let near = GizmoBasis::new(origin, None, origin + Vec3::new(0.0, 0.0, 0.01), fov_y);
    assert_eq!(near.scale, GIZMO_SCALE_MIN);
    let far = GizmoBasis::new(origin, None, origin + Vec3::new(0.0, 0.0, 2000.0), fov_y);
    assert_eq!(far.scale, GIZMO_SCALE_MAX);

    // Local right-handed +Y rotation by +90 deg maps +X -> -Z and +Z -> +X.
    let local = GizmoBasis::new(origin, Some(FRAC_PI_2), origin + Vec3::Z * 5.0, fov_y);
    assert!((local.axes[0] + Vec3::Z).length() < 1e-5);
    assert!((local.axes[1] - Vec3::Y).length() < 1e-5);
    assert!((local.axes[2] - Vec3::X).length() < 1e-5);
    assert!((local.axes[0].cross(local.axes[1]) - local.axes[2]).length() < 1e-5);
}

#[test]
fn hit_test_gizmo_select_returns_none_and_move_hits_all_handles() {
    let basis = unit_basis(Vec3::ZERO);

    // Select tool never produces a gizmo hit even directly through the origin.
    let origin_ray = PickRay {
        origin: Vec3::new(0.0, 0.0, 5.0),
        dir: -Vec3::Z,
    };
    assert!(hit_test_gizmo(&origin_ray, &basis, EditTool::Select).is_none());

    // Center sphere maps to horizontal PlaneXZ drag.
    let center_hit = hit_test_gizmo(
        &PickRay {
            origin: Vec3::new(3.0, 3.0, 3.0),
            dir: Vec3::new(-1.0, -1.0, -1.0).normalize(),
        },
        &basis,
        EditTool::Move,
    )
    .expect("center sphere hit");
    assert_eq!(center_hit.handle, GizmoHandle::PlaneXZ);

    // Axis shafts and arrowhead cones for X, Y, Z.
    let axis_cases = [
        (
            GizmoHandle::AxisX,
            PickRay {
                origin: Vec3::new(0.5, 0.0, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::AxisX,
            PickRay {
                origin: Vec3::new(0.92, 0.03, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::AxisY,
            PickRay {
                origin: Vec3::new(0.0, 0.5, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::AxisY,
            PickRay {
                origin: Vec3::new(0.03, 0.92, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::AxisZ,
            PickRay {
                origin: Vec3::new(4.0, 0.0, 0.5),
                dir: -Vec3::X,
            },
        ),
        (
            GizmoHandle::AxisZ,
            PickRay {
                origin: Vec3::new(4.0, 0.03, 0.92),
                dir: -Vec3::X,
            },
        ),
    ];
    for (expected, ray) in axis_cases {
        let hit = hit_test_gizmo(&ray, &basis, EditTool::Move).expect("axis hit");
        assert_eq!(hit.handle, expected);
    }

    // Quadrant plane quads XY, XZ, YZ.
    let plane_cases = [
        (
            GizmoHandle::PlaneXY,
            PickRay {
                origin: Vec3::new(0.37, 0.37, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::PlaneXZ,
            PickRay {
                origin: Vec3::new(0.37, 4.0, 0.37),
                dir: -Vec3::Y,
            },
        ),
        (
            GizmoHandle::PlaneYZ,
            PickRay {
                origin: Vec3::new(4.0, 0.37, 0.37),
                dir: -Vec3::X,
            },
        ),
    ];
    for (expected, ray) in plane_cases {
        let hit = hit_test_gizmo(&ray, &basis, EditTool::Move).expect("plane hit");
        assert_eq!(hit.handle, expected);
    }

    // Camera-oriented plane quad flips onto -X side when camera is on -X.
    let cam_neg_x = Vec3::new(-4.0, 4.0, 4.0);
    let neg_x_xy_ray = PickRay {
        origin: Vec3::new(-0.37, 0.37, 4.0),
        dir: -Vec3::Z,
    };
    assert!(hit_test_gizmo(&neg_x_xy_ray, &basis, EditTool::Move).is_none());
    let oriented = hit_test_gizmo_oriented(&neg_x_xy_ray, &basis, EditTool::Move, Some(cam_neg_x))
        .expect("camera-oriented XY quad hit");
    assert_eq!(oriented.handle, GizmoHandle::PlaneXY);

    // Clear miss outside gizmo.
    let miss_ray = PickRay {
        origin: Vec3::new(2.0, 2.0, 4.0),
        dir: -Vec3::Z,
    };
    assert!(hit_test_gizmo(&miss_ray, &basis, EditTool::Move).is_none());

    // Local yaw-rotated basis (+90 deg: local +X -> world -Z, local +Z -> world +X).
    let rot_basis = GizmoBasis {
        origin: Vec3::ZERO,
        axes: [-Vec3::Z, Vec3::Y, Vec3::X],
        scale: 1.0,
    };
    let hit_local_x = hit_test_gizmo(
        &PickRay {
            origin: Vec3::new(4.0, 0.0, -0.55),
            dir: -Vec3::X,
        },
        &rot_basis,
        EditTool::Move,
    )
    .expect("rotated local AxisX hit");
    assert_eq!(hit_local_x.handle, GizmoHandle::AxisX);
}

#[test]
fn hit_test_gizmo_move_priority_and_depth_override() {
    let basis = unit_basis(Vec3::ZERO);

    // Looking straight down +X: arrow tip at x=1.05 is ~0.91 closer than center sphere -> AxisX wins.
    let down_x = PickRay {
        origin: Vec3::new(5.0, 0.0, 0.0),
        dir: -Vec3::X,
    };
    let tip_hit = hit_test_gizmo(&down_x, &basis, EditTool::Move).expect("hit +X arrow tip");
    assert_eq!(tip_hit.handle, GizmoHandle::AxisX);
    assert!((tip_hit.t - (5.0 - 1.05)).abs() < 1e-4);

    // Ray grazing the center-to-AxisX junction: both hit within close_eps -> center (PlaneXZ) wins.
    let junction = PickRay {
        origin: Vec3::new(0.135, 0.0, 4.0),
        dir: -Vec3::Z,
    };
    let junction_hit = hit_test_gizmo(&junction, &basis, EditTool::Move).expect("junction hit");
    assert_eq!(junction_hit.handle, GizmoHandle::PlaneXZ);

    // Oblique ray intersecting both PlaneXZ (front) and AxisX (slightly behind within close_eps): AxisX wins.
    let origin = Vec3::new(0.4, 0.05, 0.5);
    let target = Vec3::new(0.4, 0.0, 0.0);
    let oblique = PickRay {
        origin,
        dir: (target - origin).normalize(),
    };
    let axis_over_plane =
        hit_test_gizmo(&oblique, &basis, EditTool::Move).expect("axis beats close plane");
    assert_eq!(axis_over_plane.handle, GizmoHandle::AxisX);
}

#[test]
fn hit_test_gizmo_rotate_yaw_ring_overhead_tolerance_and_edge_on() {
    let basis = unit_basis(Vec3::new(1.0, 2.0, 3.0));
    let r = ROTATE_RING_RADIUS * basis.scale;
    let tube = ROTATE_TUBE_RADIUS * basis.scale;

    // Overhead direct hit on ring centerline.
    let top_hit = hit_test_gizmo(
        &PickRay {
            origin: basis.origin + Vec3::new(r, 5.0, 0.0),
            dir: -Vec3::Y,
        },
        &basis,
        EditTool::Rotate,
    )
    .expect("overhead ring hit");
    assert_eq!(top_hit.handle, GizmoHandle::RotateYaw);
    assert!((top_hit.t - (5.0 - tube)).abs() < 1e-3);

    // Inside tube tolerance (r + 0.11) hits; just outside (r + 0.15) misses; center hole misses.
    assert!(
        hit_test_gizmo(
            &PickRay {
                origin: basis.origin + Vec3::new(r + 0.11, 5.0, 0.0),
                dir: -Vec3::Y,
            },
            &basis,
            EditTool::Rotate,
        )
        .is_some()
    );
    assert!(
        hit_test_gizmo(
            &PickRay {
                origin: basis.origin + Vec3::new(r + 0.15, 5.0, 0.0),
                dir: -Vec3::Y,
            },
            &basis,
            EditTool::Rotate,
        )
        .is_none()
    );
    assert!(
        hit_test_gizmo(
            &PickRay {
                origin: basis.origin + Vec3::new(0.0, 5.0, 0.0),
                dir: -Vec3::Y,
            },
            &basis,
            EditTool::Rotate,
        )
        .is_none()
    );

    // 0-degree edge-on ray lying strictly in the ring plane still hits the front rim!
    let edge_on = hit_test_gizmo(
        &PickRay {
            origin: basis.origin + Vec3::new(0.0, 0.0, 5.0),
            dir: -Vec3::Z,
        },
        &basis,
        EditTool::Rotate,
    )
    .expect("edge-on ring hit");
    assert_eq!(edge_on.handle, GizmoHandle::RotateYaw);
    assert!((edge_on.t - (5.0 - (r + tube))).abs() < 1e-3);
}

#[test]
fn solve_axis_drag_and_plane_drag_with_guards() {
    let origin = Vec3::new(1.0, 2.0, -1.0);
    let cam_pos = Vec3::new(1.0, 5.0, 6.0);

    // Exact signed projections along world X and a yaw-rotated local axis.
    let local_x = (Quat::from_rotation_y(FRAC_PI_4) * Vec3::X).normalize();
    for (axis, expected_s) in [(Vec3::X, 2.5f32), (Vec3::X, -3.25), (local_x, 1.75)] {
        let target = origin + axis * expected_s;
        let ray = PickRay {
            origin: cam_pos,
            dir: (target - cam_pos).normalize(),
        };
        let solved = solve_axis_drag(&ray, origin, axis).expect("axis drag solution");
        assert!(
            (solved - expected_s).abs() < 1e-4,
            "expected {expected_s}, got {solved}"
        );
    }

    // Parallel ray and behind-ray guards on solve_axis_drag.
    let parallel_axis_ray = PickRay {
        origin: Vec3::new(0.0, 2.0, 0.0),
        dir: Vec3::X,
    };
    assert!(solve_axis_drag(&parallel_axis_ray, origin, Vec3::X).is_none());
    let behind_axis_ray = PickRay {
        origin: cam_pos,
        dir: (cam_pos - origin).normalize(),
    };
    assert!(solve_axis_drag(&behind_axis_ray, origin, Vec3::X).is_none());

    // Plane drag exact hit + grazing guard (|dot| <= 1e-4) + behind-plane guard.
    let target = Vec3::new(3.5, 2.0, -4.2);
    let plane_ray = PickRay {
        origin: cam_pos,
        dir: (target - cam_pos).normalize(),
    };
    let hit = solve_plane_drag(&plane_ray, origin, Vec3::Y).expect("plane drag hit");
    assert!((hit - target).length() < 1e-4);

    let grazing = PickRay {
        origin: Vec3::new(0.0, 5.0, 0.0),
        dir: Vec3::new(1.0, -5e-5, 0.0).normalize(),
    };
    assert!(solve_plane_drag(&grazing, origin, Vec3::Y).is_none());
    let away = PickRay {
        origin: Vec3::new(0.0, 5.0, 0.0),
        dir: Vec3::Y,
    };
    assert!(solve_plane_drag(&away, origin, Vec3::Y).is_none());
}

#[test]
fn solve_yaw_drag_exact_sign_and_full_quadrant_wrap() {
    let origin = Vec3::new(2.0, 1.0, -3.0);
    let cam = origin + Vec3::new(0.0, 6.0, 0.0);

    let ray_to = |dir_xz: Vec3| PickRay {
        origin: cam,
        dir: (origin + dir_xz.normalize() * 2.0 - cam).normalize(),
    };

    // Right-handed +Y rotation: +Z -> +X is +PI/2; +X -> -Z is +PI/2; +X -> +Z is -PI/2; +Z -> -Z is +PI.
    assert!(
        (solve_yaw_drag(&ray_to(Vec3::X), origin, Vec3::Z).expect("+Z->+X") - FRAC_PI_2).abs()
            < 1e-5
    );
    assert!(
        (solve_yaw_drag(&ray_to(-Vec3::Z), origin, Vec3::X).expect("+X->-Z") - FRAC_PI_2).abs()
            < 1e-5
    );
    assert!(
        (solve_yaw_drag(&ray_to(Vec3::Z), origin, Vec3::X).expect("+X->+Z") + FRAC_PI_2).abs()
            < 1e-5
    );
    assert!(
        (solve_yaw_drag(&ray_to(-Vec3::Z), origin, Vec3::Z).expect("+Z->-Z") - PI).abs() < 1e-5
    );

    // Quadrant wrap across the -X (+/-PI) seam must yield a small signed delta, not a 2*PI jump.
    let start_seam = Vec3::new(-0.95, 0.0, 0.3).normalize();
    let end_seam = Vec3::new(-0.95, 0.0, -0.3).normalize();
    let seam_delta =
        solve_yaw_drag(&ray_to(end_seam), origin, start_seam).expect("seam crossing delta");
    assert!(seam_delta < 0.0 && seam_delta.abs() < 0.7);
    assert!(((Quat::from_rotation_y(seam_delta) * start_seam) - end_seam).length() < 1e-5);

    // Round-trip identity over 16 directions: Quat::from_rotation_y(delta) * start == target.
    for step in 0..16 {
        let a0 = (step as f32) * (2.0 * PI / 16.0);
        let a1 = a0 + 1.17;
        let v0 = Vec3::new(a0.sin(), 0.0, a0.cos());
        let v1 = Vec3::new(a1.sin(), 0.0, a1.cos());
        let delta = solve_yaw_drag(&ray_to(v1), origin, v0).expect("yaw delta");
        assert!(delta > -PI && delta <= PI);
        assert!(((Quat::from_rotation_y(delta) * v0) - v1).length() < 1e-5);
    }

    // Degenerate start vector or horizontal grazing ray returns None.
    assert!(solve_yaw_drag(&ray_to(Vec3::X), origin, Vec3::Y).is_none());
    let grazing = PickRay {
        origin: origin + Vec3::new(0.0, 1.0, 5.0),
        dir: -Vec3::Z,
    };
    assert!(solve_yaw_drag(&grazing, origin, Vec3::Z).is_none());
}
