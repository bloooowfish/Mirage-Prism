#[test]
fn sprint_toggle_auto_stops_when_movement_ends() {
    use crate::window::SprintState;

    let mut s = SprintState::default();
    assert!(!s.active);
    assert_eq!(s.step(false), 1.0);
    assert_eq!(s.step(true), 1.0);

    // Activate sprint while moving -> stays 3x until movement stops
    s.toggle();
    assert!(s.active);
    assert_eq!(s.step(true), 3.0);
    assert_eq!(s.step(true), 3.0);
    assert_eq!(s.step(false), 1.0);
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);

    // Toggle off manually while moving
    s.toggle();
    assert_eq!(s.step(true), 3.0);
    s.toggle();
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);
    assert_eq!(s.step(false), 1.0);

    // Arm sprint while stationary -> applies once movement starts -> clears when movement ends
    s.toggle();
    assert!(s.active);
    assert_eq!(s.step(false), 1.0);
    assert!(s.active);
    assert_eq!(s.step(true), 3.0);
    assert!(s.active);
    assert_eq!(s.step(false), 1.0);
    assert!(!s.active);

    // Explicit reset clears primed state
    s.toggle();
    assert!(s.active);
    s.reset();
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);
}

#[test]
fn camera_fov_helpers_and_projection() {
    use crate::renderer::camera::{Camera, RETAIL_DEFAULT_FOV_Y_RAD};
    use glam::Vec3;

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.5, -2.0));
    assert!((cam.fov_y_rad - RETAIL_DEFAULT_FOV_Y_RAD).abs() < 1e-6);
    assert!(cam.is_retail_default_fov());
    assert!((cam.fov_y_deg() - 44.6907).abs() < 1e-2);
    assert!((cam.hfov_deg() - 72.3160).abs() < 1e-2);

    cam.set_hfov_deg(10.0);
    assert!((cam.hfov_deg() - 50.0).abs() < 1e-3);

    cam.set_hfov_deg(200.0);
    assert!((cam.hfov_deg() - 120.0).abs() < 1e-3);

    cam.set_hfov_deg(90.0);
    assert!(!cam.is_retail_default_fov());
    assert!((cam.hfov_deg() - 90.0).abs() < 1e-3);
    let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();
    // At horizontal FOV = 90° and 16:9 aspect, proj[0] = f / (16/9) == 1 / tan(45°) == 1.0.
    assert!((proj[0] - 1.0).abs() < 1e-5);

    cam.reset_retail_fov();
    assert!((cam.fov_y_rad - RETAIL_DEFAULT_FOV_Y_RAD).abs() < 1e-6);
    assert!(cam.is_retail_default_fov());

    let target = cam.look_target(10.0);
    assert!(((target - cam.pos).length() - 10.0).abs() < 1e-4);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_camera_matrix_roundtrip() {
    use crate::debug_compare::ffxiv_sync::extract_camera_from_ffxiv_matrices;
    use crate::renderer::camera::Camera;
    use glam::Vec3;

    for test_hfov in [None, Some(90.0f32)] {
        let mut cam = Camera::look_at(Vec3::new(1.5, 3.2, 8.75), Vec3::new(-2.0, 1.8, -4.5));
        if let Some(hf) = test_hfov {
            cam.set_hfov_deg(hf);
        }
        let view = cam.view_matrix().to_cols_array();
        let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();

        let sample = extract_camera_from_ffxiv_matrices(view, proj, 16.0 / 9.0, 0.1, 1000.0, 0)
            .expect("extract camera from valid matrices");
        assert!((sample.pos - cam.pos).length() < 1e-4, "pos mismatch");
        assert!((sample.yaw - cam.yaw).abs() < 1e-4, "yaw mismatch");
        assert!((sample.pitch - cam.pitch).abs() < 1e-4, "pitch mismatch");
        assert!(
            (sample.fov_y_rad - cam.fov_y_rad).abs() < 1e-4,
            "fov mismatch"
        );
        assert!((sample.aspect - 16.0 / 9.0).abs() < 1e-4, "aspect mismatch");
        assert!(sample.roll_deg.abs() < 1e-3, "expected ~0 roll");
    }

    let cam = Camera::look_at(Vec3::new(1.5, 3.2, 8.75), Vec3::new(-2.0, 1.8, -4.5));
    let view = cam.view_matrix().to_cols_array();
    let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();
    assert!(extract_camera_from_ffxiv_matrices([0.0; 16], proj, 1.77, 0.1, 100.0, 0).is_none());
    let mut nan_view = view;
    nan_view[0] = f32::NAN;
    assert!(extract_camera_from_ffxiv_matrices(nan_view, proj, 1.77, 0.1, 100.0, 0).is_none());
    let mut ortho_proj = proj;
    ortho_proj[11] = 0.0;
    assert!(extract_camera_from_ffxiv_matrices(view, ortho_proj, 1.77, 0.1, 100.0, 0).is_none());

    // Live-captured FFXIV 7.58 Scene::Camera.ViewMatrix stores 0.0 in column 3 ([3,7,11,15]).
    let live_ffxiv_view: [f32; 16] = [
        0.6270, -0.2420, 0.7405, 0.0, 0.0000, 0.9505, 0.3107, 0.0, -0.7790, -0.1948, 0.5959, 0.0,
        3.0748, -2.9869, 0.9180, 0.0,
    ];
    let live_ffxiv_proj: [f32; 16] = [
        1.3684, 0.0, 0.0, 0.0, 0.0, 2.4328, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.1, 0.0,
    ];
    let live = extract_camera_from_ffxiv_matrices(
        live_ffxiv_view,
        live_ffxiv_proj,
        16.0 / 9.0,
        0.1,
        1000.0,
        0,
    )
    .expect("extract camera from zero-padded FFXIV 4x3 ViewMatrix");
    let expected_pos = Vec3::new(-3.3305, 2.5539, 1.2665);
    assert!(
        (live.pos - expected_pos).length() < 1e-2,
        "live pos mismatch: {:?} vs {:?}",
        live.pos,
        expected_pos
    );
    assert!(
        (live.fov_y_rad - 0.78).abs() < 1e-3,
        "live fov mismatch: {}",
        live.fov_y_rad
    );
    assert!(
        (live.aspect - 16.0 / 9.0).abs() < 1e-2,
        "live aspect mismatch: {}",
        live.aspect
    );
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_state_decoding_and_capture_formatting() {
    use glam::Vec3;

    use crate::debug_compare::ffxiv_sync::decode_client_time_eorzea_hour;
    use crate::debug_compare::{format_compare_cli_args, format_debug_capture_filename};
    use crate::renderer::RenderOptions;
    use crate::renderer::camera::Camera;

    assert!((decode_client_time_eorzea_hour(67_500, 0, false) - 18.75).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(10_000, 43_200, true) - 12.0).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(86_400 + 3600, 0, false) - 1.0).abs() < 1e-5);

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, -7.0));
    cam.set_hfov_deg(90.0);
    let mut opts = RenderOptions {
        eorzea_hour: 18.75,
        light_level: 4, // UI brightness 1
        enable_housing_ssao: true,
        ..RenderOptions::default()
    };
    let cli = format_compare_cli_args(&cam, &opts);
    assert_eq!(
        cli,
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00 --eorzea-time 18.75 --light-level 4"
    );
    let fname = format_debug_capture_filename(&cam, &opts, 123456);
    assert_eq!(fname, "shot-et1845-b1-ssao1-fov90.0-123456.png");

    opts.enable_housing_ssao = false;
    opts.eorzea_hour = 24.0;
    let fname_wrap = format_debug_capture_filename(&cam, &opts, 999);
    assert_eq!(fname_wrap, "shot-et0000-b1-ssao0-fov90.0-999.png");
    assert!(format_compare_cli_args(&cam, &opts).ends_with(" --no-housing-ssao"));
}
