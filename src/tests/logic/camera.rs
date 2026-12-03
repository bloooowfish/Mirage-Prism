#[test]
fn effective_camera_move_speed_scales_outdoors_only() {
    use crate::renderer::camera::{EXTERIOR_CAMERA_SPEED_MULTIPLIER, effective_camera_move_speed};

    assert!((effective_camera_move_speed(6.0, false) - 6.0).abs() < 1e-6);
    assert!(
        (effective_camera_move_speed(6.0, true) - 6.0 * EXTERIOR_CAMERA_SPEED_MULTIPLIER).abs()
            < 1e-6
    );
}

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
    use crate::renderer::camera::Camera;
    use crate::renderer::{AtmosphereOptions, PostFxOptions, RenderOptions};

    assert!((decode_client_time_eorzea_hour(67_500, 0, false) - 18.75).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(10_000, 43_200, true) - 12.0).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(86_400 + 3600, 0, false) - 1.0).abs() < 1e-5);

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, -7.0));
    cam.set_hfov_deg(90.0);
    let mut opts = RenderOptions {
        atmosphere: AtmosphereOptions {
            eorzea_hour: 18.75,
            light_level: 4, // UI brightness 1
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_housing_ssao: true,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let cli = format_compare_cli_args(&cam, &opts);
    assert_eq!(
        cli,
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00 --eorzea-time 18.75 --light-level 4"
    );
    let fname = format_debug_capture_filename(&cam, &opts, 123456);
    assert_eq!(fname, "shot-et1845-b1-ssao1-fov90.0-123456.png");

    opts.postfx.enable_housing_ssao = false;
    opts.atmosphere.eorzea_hour = 24.0;
    let fname_wrap = format_debug_capture_filename(&cam, &opts, 999);
    assert_eq!(fname_wrap, "shot-et0000-b1-ssao0-fov90.0-999.png");
    assert!(format_compare_cli_args(&cam, &opts).ends_with(" --no-housing-ssao"));

    opts.atmosphere.weather_id = 7;
    opts.postfx.enable_housing_ssao = true;
    opts.atmosphere.eorzea_hour = 18.75;
    assert_eq!(
        format_compare_cli_args(&cam, &opts),
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00 --eorzea-time 18.75 --light-level 4 --weather 7"
    );
    assert_eq!(
        format_debug_capture_filename(&cam, &opts, 123456),
        "shot-et1845-w7-b1-ssao1-fov90.0-123456.png"
    );
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_decode_env_weather_graphics_indoor_territory_and_time() {
    use crate::debug_compare::ffxiv_sync::{
        decode_client_time_block, decode_env_manager_block, decode_game_main_territory_block,
        decode_graphics_config_block, decode_indoor_territory_block, decode_weather_manager_block,
    };

    // 1. EnvManager: verify 7.58 Rain (+0x1C8) and ColorFilterOverride (+0x3D0 / +0x428 / +0x45B)
    let mut env_buf = vec![0u8; 0x460];
    env_buf[0x08..0x10].copy_from_slice(&0x0000_7FF6_1234_5678u64.to_le_bytes());
    env_buf[0x10..0x14].copy_from_slice(&43_200.0f32.to_le_bytes()); // 12:00
    env_buf[0x14..0x18].copy_from_slice(&20.0f32.to_le_bytes());
    env_buf[0x18..0x1C].copy_from_slice(&10.0f32.to_le_bytes());
    env_buf[0x1C..0x20].copy_from_slice(&0.5f32.to_le_bytes());
    env_buf[0x27] = 7; // Rain
    env_buf[0x28..0x2C].copy_from_slice(&20.0f32.to_le_bytes());
    // Put stale non-zero decoy at old +0x184 and true rain intensity at 7.58 +0x1C8
    env_buf[0x184..0x188].copy_from_slice(&9.99f32.to_le_bytes());
    env_buf[0x1C8..0x1CC].copy_from_slice(&0.75f32.to_le_bytes());
    // Identity ColorFilter with strength 1.0 + active flag 0x40 -> must still report inactive
    env_buf[0x3D0 + 0x04..0x3D0 + 0x08].copy_from_slice(&1.0f32.to_le_bytes());
    env_buf[0x428..0x42C].copy_from_slice(&1.0f32.to_le_bytes());
    env_buf[0x45B] = 0x40;
    let (env_idle_cf, scene_va) = decode_env_manager_block(&env_buf).expect("decode env");
    assert_eq!(scene_va, 0x0000_7FF6_1234_5678);
    assert!((env_idle_cf.day_time_seconds - 43_200.0).abs() < 1e-4);
    assert_eq!(env_idle_cf.active_weather, 7);
    assert!((env_idle_cf.rain - 0.75).abs() < 1e-5);
    assert!(env_idle_cf.is_weather_transitioning());
    assert!(!env_idle_cf.color_filter_override_active);

    // Non-identity Sepia (+0x30 inside ColorFilterOverride) -> active
    env_buf[0x3D0 + 0x30..0x3D0 + 0x34].copy_from_slice(&0.5f32.to_le_bytes());
    let (env_active_cf, _) = decode_env_manager_block(&env_buf).expect("decode active cf");
    assert!(env_active_cf.color_filter_override_active);
    assert_eq!(env_active_cf.color_filter_override_flag, 0x40);
    // Flag 0 -> inactive even with non-zero Sepia
    env_buf[0x45B] = 0;
    let (env_flag_off, _) = decode_env_manager_block(&env_buf).expect("decode flag off");
    assert!(!env_flag_off.color_filter_override_active);

    // 2. WeatherManager (inline struct 0x6C bytes)
    let mut wm_buf = vec![0u8; 0x6C];
    wm_buf[0x20] = 7;
    wm_buf[0x21] = 7;
    wm_buf[0x60..0x64].copy_from_slice(&0i32.to_le_bytes());
    wm_buf[0x64] = 7;
    wm_buf[0x65] = 2;
    wm_buf[0x67] = 15;
    let wm = decode_weather_manager_block(&wm_buf).expect("decode weather mgr");
    assert_eq!(wm.slot0_next, 7);
    assert_eq!(wm.slot0_current, 7);
    assert_eq!(wm.weather_id, 7);
    assert_eq!(wm.weather_override, 2);
    assert_eq!(wm.individual_weather_id, 15);

    // 3. GraphicsConfig (0x70 bytes)
    let mut gc_buf = vec![0u8; 0x70];
    gc_buf[0x0C] = 50; // Gamma default -> 1.0
    gc_buf[0x17] = 1; // ParallaxOcclusion
    gc_buf[0x20] = 3; // ReflectionType Maximum
    gc_buf[0x23] = 6; // GTAO Quality
    gc_buf[0x24] = 2; // Glare High
    gc_buf[0x25] = 1; // GlareStrong
    gc_buf[0x26] = 1; // DepthOfField
    gc_buf[0x28] = 1; // RadialBlur
    gc_buf[0x29] = 1; // Vignetting
    gc_buf[0x2C..0x30].copy_from_slice(&2u32.to_le_bytes()); // TSCMAA
    gc_buf[0x44] = 0; // DynamicRezoEnable
    gc_buf[0x45] = 0; // DynamicRezoActive
    gc_buf[0x4C..0x50].copy_from_slice(&1.0f32.to_le_bytes());
    gc_buf[0x54] = 2; // NVIDIA DLSS
    gc_buf[0x55] = 1; // DLAA/Ultra
    gc_buf[0x65] = 1; // HousingSSAOEnable
    gc_buf[0x6A] = 1; // IsIndoor
    let gc = decode_graphics_config_block(&gc_buf).expect("decode graphics config");
    assert_eq!(gc.gamma_raw, 50);
    assert_eq!(gc.ssao, 6);
    assert_eq!(gc.reflection_type, 3);
    assert!(gc.glare_strong && gc.depth_of_field && gc.vignetting && gc.housing_ssao_enable);
    assert!(gc.is_indoor && gc.upscaler.upscale_type == 2 && !gc.upscaler.dynamic_rezo_active);

    // 4. IndoorTerritory (+0x128D0, 0x18 bytes)
    let mut it_buf = vec![0u8; 0x18];
    it_buf[0x00] = 3;
    it_buf[0x04..0x08].copy_from_slice(&0.5f32.to_le_bytes());
    it_buf[0x08..0x0C].copy_from_slice(&0.4f32.to_le_bytes());
    it_buf[0x10] = 1;
    it_buf[0x14] = 0;
    let it = decode_indoor_territory_block(&it_buf).expect("decode indoor");
    assert_eq!(it.inverted_brightness, 3);
    assert!(it.is_brightness_transitioning);
    assert!(!it.housing_ssao_enable);

    // 5. GameMain Territory (+0x4100, 0x14 bytes)
    let mut gm_buf = vec![0u8; 0x14];
    gm_buf[0x00..0x04].copy_from_slice(&2u32.to_le_bytes()); // Loaded
    gm_buf[0x08..0x0C].copy_from_slice(&339u32.to_le_bytes()); // Mist
    gm_buf[0x0C] = 13;
    let gm = decode_game_main_territory_block(&gm_buf).expect("decode game main");
    assert_eq!(gm.territory_type_id, Some(339));
    gm_buf[0x00..0x04].copy_from_slice(&1u32.to_le_bytes()); // Loading -> None
    assert_eq!(
        decode_game_main_territory_block(&gm_buf)
            .expect("decode loading")
            .territory_type_id,
        None
    );

    // 6. ClientTime 3-layer evaluation (including additive delta when flag==0 && override!=0)
    let mut ct_buf = vec![0u8; 0x40];
    ct_buf[0x08..0x10].copy_from_slice(&36_000i64.to_le_bytes()); // 10:00
    ct_buf[0x18..0x20].copy_from_slice(&7_200i64.to_le_bytes()); // +2h offset -> 12:00
    ct_buf[0x30..0x38].copy_from_slice(&3_600i64.to_le_bytes()); // +1h delta when flag==0
    ct_buf[0x38] = 0;
    let ct = decode_client_time_block(&ct_buf).expect("decode client time");
    assert!((ct.effective_eorzea_hour(false) - 13.0).abs() < 1e-4);
    ct_buf[0x38] = 1; // override replaces entire time with 3600 (01:00)
    let ct_ovr = decode_client_time_block(&ct_buf).expect("decode overridden time");
    assert!((ct_ovr.effective_eorzea_hour(false) - 1.0).abs() < 1e-4);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_upscaler_info_only_and_one_click_match() {
    use std::collections::BTreeMap;

    use crate::assets::env::{WeatherCatalog, WeatherOption};
    use crate::debug_compare::ffxiv_sync::options::{
        OptionParityState, apply_client_options_to_app, decode_ffxiv_gamma, evaluate_option_parity,
        format_upscaler_metadata,
    };
    use crate::debug_compare::ffxiv_sync::{
        ClientGraphicsSample, ClientIndoorSample, ClientUpscalerInfo,
        extract_camera_from_ffxiv_matrices,
    };
    use crate::renderer::camera::Camera;
    use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
    use glam::Vec3;

    // Retail 7.58 Gamma callback (0x14025eea0): 0 -> 1.2, 50 -> 1.0, 100 -> 0.8
    assert!((decode_ffxiv_gamma(0) - 1.2).abs() < 1e-5);
    assert!((decode_ffxiv_gamma(50) - 1.0).abs() < 1e-5);
    assert!((decode_ffxiv_gamma(100) - 0.8).abs() < 1e-5);

    let cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.5, -2.0));
    let mut sample = extract_camera_from_ffxiv_matrices(
        cam.view_matrix().to_cols_array(),
        cam.projection_matrix(16.0 / 9.0).to_cols_array(),
        16.0 / 9.0,
        0.1,
        1000.0,
        0,
    )
    .expect("base sample");
    sample.eorzea_hour = Some(15.5);
    sample.weather_id = Some(7);
    sample.light_level = Some(2);
    sample.housing_ssao = Some(false);
    sample.indoor = Some(ClientIndoorSample {
        inverted_brightness: 2,
        brightness_current: 0.6,
        brightness_target: 0.6,
        is_brightness_transitioning: false,
        housing_ssao_enable: false,
    });

    let catalog = WeatherCatalog {
        zone_weathers: vec![WeatherOption {
            id: 2,
            name: "Fair Skies".to_string(),
        }],
        all_names: BTreeMap::from([(2, "Fair Skies".to_string()), (7, "Rain".to_string())]),
    };

    // Test across modded DLSS+DLAA, DLSS Quality, and AMD FSR: upscaler MUST ALWAYS be InfoOnly
    for upscaler in [
        ClientUpscalerInfo {
            dynamic_rezo_enable: 0,
            dynamic_rezo_active: false,
            graphics_rezo_scale: 1.0,
            upscale_type: 2,
            dlss_quality: 1,
        },
        ClientUpscalerInfo {
            dynamic_rezo_enable: 1,
            dynamic_rezo_active: true,
            graphics_rezo_scale: 0.75,
            upscale_type: 2,
            dlss_quality: 3,
        },
        ClientUpscalerInfo {
            dynamic_rezo_enable: 0,
            dynamic_rezo_active: false,
            graphics_rezo_scale: 1.0,
            upscale_type: 1,
            dlss_quality: 0,
        },
    ] {
        sample.graphics = Some(ClientGraphicsSample {
            update_flags: 0,
            gamma_raw: 75, // 0.90
            parallax_occlusion: true,
            reflection_type: 1, // Low
            ssao: 5,            // GTAO Standard -> Medium
            glare: 0,           // Bloom OFF
            glare_strong: false,
            depth_of_field: true,
            radial_blur: true,
            vignetting: true,
            anti_aliasing: 2,
            housing_ssao_enable: false,
            is_indoor: true,
            upscaler,
        });

        assert!(!format_upscaler_metadata(&upscaler).is_empty());
        let mut opts = RenderOptions {
            atmosphere: crate::renderer::AtmosphereOptions {
                weather_id: 2,
                ..Default::default()
            },
            postfx: crate::renderer::PostFxOptions {
                enable_taa: true,
                enable_fxaa: false,
                enable_godrays: true,
                ..Default::default()
            },
            ..RenderOptions::default()
        };
        let pre = evaluate_option_parity(&sample, &opts, &catalog);
        let upscaler_row = pre
            .rows
            .iter()
            .find(|r| r.label.contains("Upscaler"))
            .expect("upscaler row present");
        assert_eq!(upscaler_row.state, OptionParityState::InfoOnly);
        assert!(pre.diff_count > 0);

        let applied = apply_client_options_to_app(&sample, &mut opts, &catalog);
        assert_eq!(applied.weather_skipped_unsupported, Some(7));
        assert_eq!(opts.atmosphere.weather_id, 2); // Preserved unsupported zone weather
        assert!((opts.postfx.gamma - 0.90).abs() < 1e-4);
        assert!(opts.postfx.enable_gtao && opts.postfx.gtao_quality == GtaoQuality::Medium);
        assert_eq!(opts.postfx.ssr_quality, SsrQuality::Low);
        assert!(!opts.postfx.enable_bloom && opts.postfx.enable_dof && opts.postfx.enable_vignette);
        assert!(!opts.postfx.enable_housing_ssao);
        assert!((opts.atmosphere.eorzea_hour - 15.5).abs() < 1e-4);
        assert_eq!(opts.atmosphere.light_level, 2);
        // TAA / FXAA / Godrays MUST remain untouched
        assert!(opts.postfx.enable_taa && !opts.postfx.enable_fxaa && opts.postfx.enable_godrays);

        let post = evaluate_option_parity(&sample, &opts, &catalog);
        assert_eq!(post.diff_count, 0);
        let post_up = post
            .rows
            .iter()
            .find(|r| r.label.contains("Upscaler"))
            .expect("upscaler row present after match");
        assert_eq!(post_up.state, OptionParityState::InfoOnly);
    }
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_time_and_weather_write_recipes() {
    use crate::debug_compare::ffxiv_sync::write_plan::{
        WriteTarget, build_time_apply_ops, build_time_restore_ops, build_weather_apply_ops,
        build_weather_restore_ops, encode_eorzea_time_override_val,
    };

    let day3 = 3 * 86_400;
    let encoded = encode_eorzea_time_override_val(day3 + 12_345, 18.5);
    assert_eq!(encoded, day3 + 66_600);
    assert!(encode_eorzea_time_override_val(-500, 24.0) >= 0);

    let time_ops = build_time_apply_ops(encoded, false);
    assert_eq!(time_ops.len(), 1);
    assert_eq!(time_ops[0].target, WriteTarget::Framework);
    assert_eq!(time_ops[0].offset, 0x17A0);
    assert_eq!(time_ops[0].bytes.len(), 9);
    assert_eq!(time_ops[0].bytes[8], 1);

    let time_restore = build_time_restore_ops([0u8; 9]);
    assert_eq!(time_restore.len(), 1);
    assert_eq!(time_restore[0].offset, 0x17A0);
    assert_eq!(time_restore[0].bytes, vec![0u8; 9]);

    let w_ops = build_weather_apply_ops(7);
    assert_eq!(w_ops.len(), 2);
    assert_eq!(w_ops[0].target, WriteTarget::WeatherManager);
    assert_eq!(w_ops[0].offset, 0x20);
    assert_eq!(w_ops[0].bytes, vec![7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(w_ops[1].offset, 0x69);
    assert_eq!(w_ops[1].bytes, vec![1, 1]);

    let w_restore = build_weather_restore_ops([0u8; 12]);
    assert_eq!(w_restore[0].bytes, vec![0u8; 12]);
    assert_eq!(w_restore[1].offset, 0x69);
    assert_eq!(w_restore[1].bytes, vec![1, 1]);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_indoor_brightness_and_ssao_write_recipes() {
    use crate::debug_compare::ffxiv_sync::write_plan::{
        WriteTarget, build_housing_ssao_ops, build_indoor_brightness_ops,
    };
    use crate::renderer::light_level_scale;

    for level in 0u8..=5 {
        let b_ops = build_indoor_brightness_ops(level);
        assert_eq!(b_ops.len(), 3);
        assert_eq!(b_ops[0].offset, 0x128D0);
        assert_eq!(b_ops[0].bytes, vec![level]);
        assert_eq!(b_ops[1].offset, 0x128D4);
        assert_eq!(b_ops[1].bytes.len(), 12);
        let cur = f32::from_le_bytes(b_ops[1].bytes[0..4].try_into().unwrap());
        let tgt = f32::from_le_bytes(b_ops[1].bytes[4..8].try_into().unwrap());
        let spd = f32::from_le_bytes(b_ops[1].bytes[8..12].try_into().unwrap());
        assert!((tgt - light_level_scale(level)).abs() < 1e-6);
        assert_ne!(cur, tgt);
        assert!((0.0..=1.0).contains(&cur));
        assert!(if level == 5 {
            spd < -100.0 && cur > 0.0
        } else {
            spd > 100.0 && cur < tgt
        });
        assert_eq!(b_ops[2].offset, 0x128E0);
        assert_eq!(b_ops[2].bytes, vec![1]);
    }

    let ssao_ops = build_housing_ssao_ops(false, true);
    assert_eq!(ssao_ops.len(), 2);
    assert_eq!(ssao_ops[0].target, WriteTarget::GraphicsConfig);
    assert_eq!(ssao_ops[0].offset, 0x65);
    assert_eq!(ssao_ops[0].bytes, vec![0]);
    assert_eq!(ssao_ops[1].target, WriteTarget::IndoorTerritory);
    assert_eq!(ssao_ops[1].offset, 0x128E4);
    assert_eq!(ssao_ops[1].bytes, vec![0]);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_write_planner_snapshot_diff_and_restore_lifecycle() {
    use crate::debug_compare::ffxiv_sync::write_plan::{
        ClientWritePlanner, WriteChannel, WriteTarget,
    };
    use crate::debug_compare::ffxiv_sync::{
        ClientGraphicsSample, ClientIndoorSample, ClientTimeSample, ClientUpscalerInfo,
        ClientWeatherSample, extract_camera_from_ffxiv_matrices,
    };
    use crate::renderer::camera::Camera;
    use crate::renderer::{AtmosphereOptions, PostFxOptions, RenderOptions};
    use glam::Vec3;

    let day3 = 3 * 86_400;
    let cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.5, -2.0));
    let mut sample = extract_camera_from_ffxiv_matrices(
        cam.view_matrix().to_cols_array(),
        cam.projection_matrix(16.0 / 9.0).to_cols_array(),
        16.0 / 9.0,
        0.1,
        1000.0,
        0,
    )
    .expect("sample");
    sample.client_time = Some(ClientTimeSample {
        eorzea_time: day3 + 36_000,
        eorzea_time_offset: 0,
        territory_fixed_time: 0,
        is_territory_time_fixed: false,
        eorzea_time_override: 0,
        is_eorzea_time_overridden: false,
        raw_override_9b: [0u8; 9],
    });
    sample.weather = Some(ClientWeatherSample {
        slot0_next: 0,
        slot0_current: 0,
        slot0_fade_left: 0.0,
        slot0_fade_len: 0.0,
        slot0_raw_12b: [0u8; 12],
        weather_index: 2,
        weather_id: 2,
        weather_override: 0,
        individual_weather_id: 0,
        high_precision_time: false,
    });
    sample.indoor = Some(ClientIndoorSample {
        inverted_brightness: 1,
        brightness_current: 0.8,
        brightness_target: 0.8,
        is_brightness_transitioning: false,
        housing_ssao_enable: true,
    });
    sample.graphics = Some(ClientGraphicsSample {
        update_flags: 0,
        gamma_raw: 50,
        parallax_occlusion: true,
        reflection_type: 2,
        ssao: 6,
        glare: 1,
        glare_strong: false,
        depth_of_field: false,
        radial_blur: false,
        vignetting: false,
        anti_aliasing: 2,
        housing_ssao_enable: true,
        is_indoor: true,
        upscaler: ClientUpscalerInfo {
            dynamic_rezo_enable: 0,
            dynamic_rezo_active: false,
            graphics_rezo_scale: 1.0,
            upscale_type: 2,
            dlss_quality: 1,
        },
    });

    let mut planner = ClientWritePlanner::default();
    let opts = RenderOptions {
        atmosphere: AtmosphereOptions {
            eorzea_hour: 18.0,
            weather_id: 7,
            light_level: 5,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_housing_ssao: false,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    assert!(!planner.state.enabled);
    assert!(!planner.is_channel_write_owned(WriteChannel::Time));
    assert!(planner.plan_frame_writes(&sample, &opts).is_empty());

    // Enable write control -> first frame captures snapshots and emits writes for all 4 channels
    planner.state.enabled = true;
    assert!(planner.is_channel_write_owned(WriteChannel::Time));
    assert!(planner.is_channel_write_owned(WriteChannel::Weather));
    let first_ops = planner.plan_frame_writes(&sample, &opts);
    assert!(!first_ops.is_empty());
    assert!(planner.has_pending_overrides());
    assert_eq!(planner.snapshot.time_raw_9b, Some([0u8; 9]));
    assert_eq!(planner.snapshot.weather_slot0_12b, Some([0u8; 12]));
    assert_eq!(planner.snapshot.indoor_light_level, Some(1));
    assert_eq!(planner.snapshot.graphics_housing_ssao, Some(1));
    assert_eq!(planner.snapshot.indoor_housing_ssao, Some(1));

    // Steady-state frame once client reflects override -> zero redundant writes
    if let Some(ct) = &mut sample.client_time {
        ct.is_eorzea_time_overridden = true;
    }
    assert!(planner.plan_frame_writes(&sample, &opts).is_empty());

    // Restore all -> restores all 4 channels cleanly & clears snapshots
    let restore_ops = planner.plan_restore_all(true);
    assert!(
        restore_ops
            .iter()
            .any(|op| op.target == WriteTarget::Framework && op.bytes == vec![0u8; 9])
    );
    assert!(
        restore_ops
            .iter()
            .any(|op| op.target == WriteTarget::WeatherManager && op.offset == 0x20)
    );
    assert!(
        restore_ops
            .iter()
            .any(|op| op.target == WriteTarget::IndoorTerritory
                && op.offset == 0x128D0
                && op.bytes == vec![1])
    );
    assert!(
        restore_ops
            .iter()
            .any(|op| op.target == WriteTarget::GraphicsConfig
                && op.offset == 0x65
                && op.bytes == vec![1])
    );
    assert!(!planner.has_pending_overrides());
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_dlss_presets_and_invalid_env_daytime_fallback() {
    use crate::debug_compare::ffxiv_sync::options::format_upscaler_metadata;
    use crate::debug_compare::ffxiv_sync::{ClientUpscalerInfo, decode_env_manager_block};

    // Retail 7.58 DlssQualityPreset jump table (RVA 0x37451c / GraphicsConfig + 0x55)
    for (preset_id, expected_label) in [
        (0u8, "Automatic"),
        (1, "DLAA"),
        (2, "Ultra Quality"),
        (3, "Quality"),
        (4, "Balanced"),
        (5, "Performance"),
        (6, "Ultra Performance"),
    ] {
        let info = ClientUpscalerInfo {
            dynamic_rezo_enable: 1,
            dynamic_rezo_active: true,
            graphics_rezo_scale: 0.75,
            upscale_type: 2,
            dlss_quality: preset_id,
        };
        let formatted = format_upscaler_metadata(&info);
        assert!(
            formatted.contains(expected_label),
            "preset {preset_id} formatted as `{formatted}`, expected `{expected_label}`"
        );
    }

    // Corrupt/NaN or out-of-range EnvManager.DayTimeSeconds must yield day_time_hour() == None
    let mut env_buf = vec![0u8; 0x460];
    for bad_day_time in [f32::NAN, f32::INFINITY, -1.0, 90_000.0] {
        env_buf[0x10..0x14].copy_from_slice(&bad_day_time.to_le_bytes());
        let (env, _) = decode_env_manager_block(&env_buf).expect("decode env with bad day_time");
        assert_eq!(env.day_time_hour(), None);
    }
}

#[test]
fn luminance_meter_covers_the_initial_iterative_and_final_footprints() {
    use crate::renderer::posteffect::metering::sample_offsets;

    assert_eq!(sample_offsets(None, 16), [1.0 / 64.0, 1.0 / 64.0, 0.0, 0.0]);
    assert_eq!(sample_offsets(None, 1), [0.25, 0.25, 0.0, 0.0]);
    assert_eq!(
        sample_offsets(Some((512, 128)), 64),
        [0.25 / 64.0, 0.125 / 64.0, 0.0, 0.0]
    );
}
