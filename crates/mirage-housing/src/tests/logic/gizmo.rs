use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use glam::{Mat4, Quat, Vec3};

use crate::editor::gizmo::{
    AXIS_TIP, GIZMO_SCALE_FACTOR, GIZMO_SCALE_MAX, GIZMO_SCALE_MIN, GizmoBasis, ROTATE_RING_RADIUS,
    ROTATE_TUBE_RADIUS, hit_test_gizmo, hit_test_gizmo_2d, hit_test_gizmo_oriented,
    project_gizmo_2d, project_world_to_viewport, solve_axis_drag, solve_plane_drag, solve_yaw_drag,
};
use crate::editor::modes::{EditTool, GizmoHandle};
use crate::editor::picking::PickRay;
use crate::scene::camera::Camera;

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

    // Quadrant plane quads XY, XZ, YZ (compact [0.19, 0.44] inside the rotation ring).
    let plane_cases = [
        (
            GizmoHandle::PlaneXY,
            PickRay {
                origin: Vec3::new(0.32, 0.32, 4.0),
                dir: -Vec3::Z,
            },
        ),
        (
            GizmoHandle::PlaneXZ,
            PickRay {
                origin: Vec3::new(0.32, 4.0, 0.32),
                dir: -Vec3::Y,
            },
        ),
        (
            GizmoHandle::PlaneYZ,
            PickRay {
                origin: Vec3::new(4.0, 0.32, 0.32),
                dir: -Vec3::X,
            },
        ),
    ];
    for (expected, ray) in plane_cases {
        let hit = hit_test_gizmo(&ray, &basis, EditTool::Move).expect("plane hit");
        assert_eq!(hit.handle, expected);
    }

    // Unified gizmo also hits the horizontal yaw rotation ring directly in EditTool::Move.
    let diag = ROTATE_RING_RADIUS * FRAC_PI_4.cos();
    let ring_cases = [
        PickRay {
            origin: Vec3::new(diag, 5.0, diag),
            dir: -Vec3::Y,
        },
        PickRay {
            origin: Vec3::new(-ROTATE_RING_RADIUS, 5.0, 0.0),
            dir: -Vec3::Y,
        },
        PickRay {
            origin: Vec3::new(0.0, 5.0, -ROTATE_RING_RADIUS),
            dir: -Vec3::Y,
        },
        PickRay {
            origin: Vec3::new(-diag, 0.0, 5.0),
            dir: -Vec3::Z,
        },
    ];
    for ray in ring_cases {
        let hit = hit_test_gizmo(&ray, &basis, EditTool::Move).expect("unified yaw ring hit");
        assert_eq!(hit.handle, GizmoHandle::RotateYaw);
    }

    // Camera-oriented plane quad flips onto -X side when camera is on -X.
    let cam_neg_x = Vec3::new(-4.0, 4.0, 4.0);
    let neg_x_xy_ray = PickRay {
        origin: Vec3::new(-0.32, 0.32, 4.0),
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

    // Looking straight down +X: arrow tip at x=AXIS_TIP is far closer than center sphere -> AxisX wins.
    let down_x = PickRay {
        origin: Vec3::new(5.0, 0.0, 0.0),
        dir: -Vec3::X,
    };
    let tip_hit = hit_test_gizmo(&down_x, &basis, EditTool::Move).expect("hit +X arrow tip");
    assert_eq!(tip_hit.handle, GizmoHandle::AxisX);
    assert!((tip_hit.t - (5.0 - AXIS_TIP)).abs() < 1e-4);

    // Oblique ray grazing both AxisX (slightly closer) and center sphere within close_eps -> center (PlaneXZ) wins.
    let j_origin = Vec3::new(0.18, 0.0, 0.30);
    let junction = PickRay {
        origin: j_origin,
        dir: (Vec3::ZERO - j_origin).normalize(),
    };
    let junction_hit = hit_test_gizmo(&junction, &basis, EditTool::Move).expect("junction hit");
    assert_eq!(junction_hit.handle, GizmoHandle::PlaneXZ);

    // Oblique ray intersecting both PlaneXZ (front) and AxisX (slightly behind within close_eps): AxisX wins.
    let origin = Vec3::new(0.32, 0.04, 0.45);
    let target = Vec3::new(0.32, 0.0, 0.0);
    let oblique = PickRay {
        origin,
        dir: (target - origin).normalize(),
    };
    let axis_over_plane =
        hit_test_gizmo(&oblique, &basis, EditTool::Move).expect("axis beats close plane");
    assert_eq!(axis_over_plane.handle, GizmoHandle::AxisX);

    // Overhead ray right where the yaw ring crosses +X shaft: AxisX wins over RotateYaw!
    let ring_axis_cross = PickRay {
        origin: Vec3::new(ROTATE_RING_RADIUS, 5.0, 0.0),
        dir: -Vec3::Y,
    };
    let axis_over_ring =
        hit_test_gizmo(&ring_axis_cross, &basis, EditTool::Move).expect("axis beats ring");
    assert_eq!(axis_over_ring.handle, GizmoHandle::AxisX);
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

    // Inside tube tolerance hits; just outside misses; center hole misses.
    assert!(
        hit_test_gizmo(
            &PickRay {
                origin: basis.origin + Vec3::new(r + tube * 0.85, 5.0, 0.0),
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
                origin: basis.origin + Vec3::new(r + tube * 1.25, 5.0, 0.0),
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

fn test_camera_vp(cam_pos: Vec3, target: Vec3, size: [f32; 2]) -> (Camera, Mat4) {
    let camera = Camera::look_at(cam_pos, target);
    let aspect = size[0] / size[1];
    let vp = camera.projection_matrix(aspect) * camera.view_matrix();
    (camera, vp)
}

#[test]
fn project_world_to_viewport_maps_screen_axes_and_guards_behind_camera() {
    let size = [1280.0, 720.0];
    let (camera, vp) = test_camera_vp(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, size);

    // Target along forward axis lands at exact viewport center.
    let center = project_world_to_viewport(vp, size, Vec3::ZERO).expect("center projects");
    assert!((center[0] - 640.0).abs() < 1e-2);
    assert!((center[1] - 360.0).abs() < 1e-2);

    // +X is right (larger px_x), +Y is up (smaller px_y in screen coords).
    let right = project_world_to_viewport(vp, size, Vec3::new(1.0, 0.0, 0.0)).expect("+X right");
    assert!(right[0] > center[0] + 10.0);
    assert!((right[1] - center[1]).abs() < 1e-2);

    let up = project_world_to_viewport(vp, size, Vec3::new(0.0, 1.0, 0.0)).expect("+Y up");
    assert!((up[0] - center[0]).abs() < 1e-2);
    assert!(up[1] < center[1] - 10.0);

    // Point behind the camera and invalid inputs return None cleanly.
    let behind = camera.pos - camera.forward() * 2.0;
    assert!(project_world_to_viewport(vp, size, behind).is_none());
    assert!(project_world_to_viewport(vp, [0.0, 720.0], Vec3::ZERO).is_none());
    assert!(project_world_to_viewport(vp, size, Vec3::splat(f32::NAN)).is_none());
}

#[test]
fn project_gizmo_2d_emits_axes_camera_facing_planes_and_yaw_ring() {
    let size = [1280.0, 720.0];
    let origin = Vec3::new(1.0, 0.5, -1.0);
    let cam_pos = origin + Vec3::new(3.5, 2.5, 4.5);
    let (camera, vp) = test_camera_vp(cam_pos, origin, size);
    let basis = GizmoBasis::new(origin, None, camera.pos, camera.fov_y_rad);

    let proj = project_gizmo_2d(&basis, vp, size, camera.pos).expect("gizmo projects");
    assert!((proj.origin_px[0] - 640.0).abs() < 1e-1);
    assert!((proj.origin_px[1] - 360.0).abs() < 1e-1);
    assert_eq!(proj.axes.len(), 3);
    assert_eq!(proj.planes.len(), 3);
    assert_eq!(proj.yaw_ring.len(), 49);
    assert_eq!(proj.yaw_ticks.len(), 8);
    assert!(proj.yaw_ring.iter().all(Option::is_some));

    // All three camera-facing plane quads have substantial non-zero screen area in oblique view.
    for plane in &proj.planes {
        assert!(
            plane.signed_area.abs() > 24.0,
            "expected visible area for {:?}, got {}",
            plane.handle,
            plane.signed_area
        );
    }

    // Ring wraps seamlessly (point 0 == point 48).
    let p0 = proj.yaw_ring[0].expect("ring start");
    let p48 = proj.yaw_ring[48].expect("ring end");
    assert!((p0[0] - p48[0]).abs() < 1e-2 && (p0[1] - p48[1]).abs() < 1e-2);

    // Behind-camera gizmo origin returns None.
    let behind_basis = GizmoBasis::new(
        camera.pos - camera.forward() * 3.0,
        None,
        camera.pos,
        camera.fov_y_rad,
    );
    assert!(project_gizmo_2d(&behind_basis, vp, size, camera.pos).is_none());
}

#[test]
fn hit_test_gizmo_2d_handles_priorities_plane_area_guard_and_dpi_scale() {
    assert_eq!(EditTool::default(), EditTool::Move);
    let size = [1280.0, 720.0];
    let origin = Vec3::new(0.0, 1.0, 0.0);
    let cam_pos = origin + Vec3::new(4.0, 3.2, 5.0);
    let (camera, vp) = test_camera_vp(cam_pos, origin, size);
    let basis = GizmoBasis::new(origin, None, camera.pos, camera.fov_y_rad);
    let proj = project_gizmo_2d(&basis, vp, size, camera.pos).expect("gizmo projects");

    // EditTool::Select never hits even directly on the origin.
    assert!(
        hit_test_gizmo_2d(
            proj.origin_px,
            &basis,
            vp,
            size,
            camera.pos,
            EditTool::Select,
            1.0,
        )
        .is_none()
    );

    // Center pivot maps to PlaneXZ and takes priority over axis starts near origin.
    assert_eq!(
        hit_test_gizmo_2d(
            proj.origin_px,
            &basis,
            vp,
            size,
            camera.pos,
            EditTool::Move,
            1.0,
        ),
        Some(GizmoHandle::PlaneXZ)
    );

    // All three axis tips hit their exact AxisX/Y/Z handles in EditTool::Move.
    for axis in &proj.axes {
        assert_eq!(
            hit_test_gizmo_2d(
                axis.tip_px,
                &basis,
                vp,
                size,
                camera.pos,
                EditTool::Move,
                1.0,
            ),
            Some(axis.handle)
        );
    }

    // All three camera-facing plane quad centers hit their exact PlaneXY/XZ/YZ handles.
    for plane in &proj.planes {
        let cx = plane.corners_px.iter().map(|c| c[0]).sum::<f32>() * 0.25;
        let cy = plane.corners_px.iter().map(|c| c[1]).sum::<f32>() * 0.25;
        assert_eq!(
            hit_test_gizmo_2d([cx, cy], &basis, vp, size, camera.pos, EditTool::Move, 1.0,),
            Some(plane.handle)
        );
    }

    // Yaw ring hits RotateYaw in both EditTool::Move (away from axes) and EditTool::Rotate.
    let ring_pt = proj.yaw_ring[20].expect("ring sample away from +X/+Z axes");
    assert_eq!(
        hit_test_gizmo_2d(ring_pt, &basis, vp, size, camera.pos, EditTool::Move, 1.0),
        Some(GizmoHandle::RotateYaw)
    );
    assert_eq!(
        hit_test_gizmo_2d(ring_pt, &basis, vp, size, camera.pos, EditTool::Rotate, 1.0),
        Some(GizmoHandle::RotateYaw)
    );

    // EditTool::Rotate ignores origin and axis tips (yaw ring only).
    assert!(
        hit_test_gizmo_2d(
            proj.origin_px,
            &basis,
            vp,
            size,
            camera.pos,
            EditTool::Rotate,
            1.0,
        )
        .is_none()
    );
    assert!(
        hit_test_gizmo_2d(
            proj.axes[1].tip_px,
            &basis,
            vp,
            size,
            camera.pos,
            EditTool::Rotate,
            1.0,
        )
        .is_none()
    );

    // DPI hit_scale = 2.0 expands tolerance cleanly (12px off +Y tip misses at 1x, hits at 2x).
    let y_tip = proj.axes[1].tip_px;
    let offset_px = [y_tip[0] + 12.0, y_tip[1]];
    assert!(
        hit_test_gizmo_2d(offset_px, &basis, vp, size, camera.pos, EditTool::Move, 1.0).is_none()
    );
    assert_eq!(
        hit_test_gizmo_2d(offset_px, &basis, vp, size, camera.pos, EditTool::Move, 2.0),
        Some(GizmoHandle::AxisY)
    );

    // Far-away screen corner misses completely.
    assert!(
        hit_test_gizmo_2d(
            [16.0, 16.0],
            &basis,
            vp,
            size,
            camera.pos,
            EditTool::Move,
            1.0,
        )
        .is_none()
    );

    // Edge-on view: XZ plane has ~0 projected area and must be skipped (not picked).
    let (edge_cam, edge_vp) = test_camera_vp(Vec3::new(0.0, 1.0, 5.0), origin, size);
    let edge_basis = GizmoBasis::new(origin, None, edge_cam.pos, edge_cam.fov_y_rad);
    let edge_proj = project_gizmo_2d(&edge_basis, edge_vp, size, edge_cam.pos).expect("edge proj");
    let xz_plane = edge_proj
        .planes
        .iter()
        .find(|p| p.handle == GizmoHandle::PlaneXZ)
        .expect("xz plane");
    assert!(xz_plane.signed_area.abs() < 1.0);
    let xz_cx = xz_plane.corners_px.iter().map(|c| c[0]).sum::<f32>() * 0.25;
    let xz_cy = xz_plane.corners_px.iter().map(|c| c[1]).sum::<f32>() * 0.25;
    assert_ne!(
        hit_test_gizmo_2d(
            [xz_cx, xz_cy],
            &edge_basis,
            edge_vp,
            size,
            edge_cam.pos,
            EditTool::Move,
            1.0,
        ),
        Some(GizmoHandle::PlaneXZ)
    );
}

fn snap_drag(
    initial: &[(
        crate::housing_scene::ids::ObjectId,
        crate::editor::document::Transform3D,
    )],
    handle: GizmoHandle,
    target: Vec3,
    grid: f32,
) -> Vec<[f32; 3]> {
    use crate::editor::gizmo::{GizmoDragInput, solve_gizmo_drag_entries};
    use crate::editor::transforms::SnapSettings;

    let centroid = initial
        .iter()
        .map(|(_, tf)| Vec3::from_array(tf.pos))
        .sum::<Vec3>()
        / initial.len() as f32;
    let basis = unit_basis(centroid);
    let cam_pos = centroid + Vec3::new(0.3, 6.0, 7.0);
    let ray = PickRay {
        origin: cam_pos,
        dir: (target - cam_pos).normalize(),
    };
    let input = GizmoDragInput {
        basis: &basis,
        initial_transforms: initial,
        anchor_scalar: 0.0,
        anchor_plane_pt: centroid,
        anchor_yaw_vec: Vec3::X,
    };
    let snap = SnapSettings {
        grid_step: Some(grid),
        angle_step_deg: None,
        free_float: false,
    };
    solve_gizmo_drag_entries(&input, handle, &ray, snap)
        .expect("drag solution")
        .entries
        .into_iter()
        .map(|(_, tf)| tf.pos)
        .collect()
}

fn assert_close(actual: [f32; 3], expected: [f32; 3]) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i]).abs() < 1e-3,
            "axis {i}: expected {expected:?}, got {actual:?}"
        );
    }
}

#[test]
fn gizmo_grid_snap_moves_only_the_dragged_axes_and_keeps_spacing() {
    use crate::editor::document::Transform3D;
    use crate::housing_scene::ids::ObjectId;

    let tf = |pos: [f32; 3]| Transform3D {
        pos,
        rotation_rad: 0.0,
    };
    let id = |n: u64| ObjectId::new(n).expect("non-zero id");

    // Single object off-grid on every axis: an X drag lands X on the 0.5 grid
    // and must not touch Y (no sinking into the floor) or Z.
    let single = [(id(1), tf([0.13, 0.27, 0.41]))];
    let origin = Vec3::new(0.13, 0.27, 0.41);
    let moved = snap_drag(&single, GizmoHandle::AxisX, origin + Vec3::X * 0.6, 0.5);
    assert_close(moved[0], [0.5, 0.27, 0.41]);

    // Plane drag snaps both in-plane axes and leaves the normal axis alone.
    let moved = snap_drag(
        &single,
        GizmoHandle::PlaneXZ,
        origin + Vec3::new(0.6, 0.0, 0.3),
        0.5,
    );
    assert_close(moved[0], [0.5, 0.27, 0.5]);

    // Multi-selection moves as a rigid block: same offset for every object,
    // so the spacing between them survives the snap.
    let multi = [(id(1), tf([0.1, 0.0, 0.0])), (id(2), tf([0.33, 1.2, 0.2]))];
    let centroid = Vec3::new(0.215, 0.6, 0.1);
    let moved = snap_drag(&multi, GizmoHandle::AxisX, centroid + Vec3::X * 0.4, 0.5);
    assert_close(moved[0], [0.385, 0.0, 0.0]);
    assert_close(moved[1], [0.615, 1.2, 0.2]);
}

#[test]
fn local_oblique_axis_drag_snaps_in_clean_grid_increments() {
    use std::f32::consts::FRAC_PI_4;

    use crate::editor::document::Transform3D;
    use crate::editor::gizmo::{GizmoDragInput, solve_gizmo_drag_entries};
    use crate::editor::transforms::SnapSettings;
    use crate::housing_scene::ids::ObjectId;

    let origin = Vec3::new(0.13, 0.27, 0.41);
    let basis = GizmoBasis::new(
        origin,
        Some(FRAC_PI_4),
        origin + Vec3::new(0.0, 5.0, 6.0),
        1.0,
    );
    let initial = [(
        ObjectId::new(1).expect("non-zero id"),
        Transform3D {
            pos: origin.to_array(),
            rotation_rad: FRAC_PI_4,
        },
    )];
    let target = origin + basis.axes[0] * 0.62;
    let cam_pos = origin + Vec3::new(0.3, 6.0, 7.0);
    let ray = PickRay {
        origin: cam_pos,
        dir: (target - cam_pos).normalize(),
    };
    let input = GizmoDragInput {
        basis: &basis,
        initial_transforms: &initial,
        anchor_scalar: 0.0,
        anchor_plane_pt: origin,
        anchor_yaw_vec: Vec3::X,
    };
    let snap = SnapSettings {
        grid_step: Some(0.5),
        angle_step_deg: None,
        free_float: false,
    };
    let sol =
        solve_gizmo_drag_entries(&input, GizmoHandle::AxisX, &ray, snap).expect("drag solution");
    let moved = Vec3::from_array(sol.entries[0].1.pos);
    let expected = origin + basis.axes[0] * 0.5;
    assert_close(moved.to_array(), expected.to_array());
}
