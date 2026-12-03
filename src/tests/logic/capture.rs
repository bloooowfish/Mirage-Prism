use std::collections::BTreeMap;

use crate::assets::env::{WeatherCatalog, WeatherOption};
use crate::debug_compare::capture::{
    CaptureMethod, PairMetadataInput, WindowCandidateMeta, bgra_top_down_to_rgba,
    format_pair_metadata, format_pair_stem, is_better_window_candidate, is_uniform_black_rgba,
    next_pair_sequence, parse_pair_sequence_prefix,
};
use crate::debug_compare::ffxiv_sync::{
    ClientGraphicsSample, ClientUpscalerInfo, SyncedCameraSample,
};
use crate::renderer::camera::Camera;
use crate::renderer::{AtmosphereOptions, PostFxOptions, RenderOptions};

#[test]
fn pair_sequence_prefix_and_next_increment() {
    assert_eq!(
        parse_pair_sequence_prefix("001-et1200-b5-ssao1-fov72.3-app.png"),
        Some(1)
    );
    assert_eq!(
        parse_pair_sequence_prefix("042-et1730-w3-b2-ssao0-fov90.0-game.png"),
        Some(42)
    );
    assert_eq!(
        parse_pair_sequence_prefix("007-et0000-b5-ssao1-fov72.3-meta.txt"),
        Some(7)
    );
    assert_eq!(
        parse_pair_sequence_prefix("000-et1200-b5-ssao1-fov72.3-app.png"),
        None
    );
    assert_eq!(
        parse_pair_sequence_prefix("shot-et1200-b5-ssao1-fov72.3-123.png"),
        None
    );
    assert_eq!(parse_pair_sequence_prefix("005-other-note.txt"), None);

    let empty: Vec<String> = Vec::new();
    assert_eq!(next_pair_sequence(&empty), 1);

    let existing = vec![
        "shot-et1200-b5-ssao1-fov72.3-99999.png".to_string(),
        "001-et1200-b5-ssao1-fov72.3-game.png".to_string(),
        "003-et1730-w2-b4-ssao0-fov90.0-meta.txt".to_string(),
        "012-unrelated.txt".to_string(),
    ];
    assert_eq!(next_pair_sequence(&existing), 4);
}

#[test]
fn pair_stem_format_with_and_without_weather() {
    let mut cam = Camera::default();
    cam.reset_retail_fov();
    let opts = RenderOptions {
        atmosphere: AtmosphereOptions {
            eorzea_hour: 17.5,
            light_level: 1,
            weather_id: 0,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_housing_ssao: true,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let stem_default = format_pair_stem(1, &cam, &opts);
    assert_eq!(stem_default, "001-et1730-b4-ssao1-fov72.3");

    let mut cam90 = cam;
    cam90.set_hfov_deg(90.0);
    let opts_weather = RenderOptions {
        atmosphere: AtmosphereOptions {
            eorzea_hour: 6.25,
            light_level: 5,
            weather_id: 14,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_housing_ssao: false,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let stem_weather = format_pair_stem(12, &cam90, &opts_weather);
    assert_eq!(stem_weather, "012-et0615-w14-b0-ssao0-fov90.0");
}

#[test]
fn bgra_top_down_swizzle_forces_opaque_alpha_and_validates_len() {
    // 2x1 top-down BGRA with alpha=0 (typical GDI DIB result)
    let bgra = [10u8, 20, 30, 0, 200, 150, 100, 0];
    let rgba = bgra_top_down_to_rgba(&bgra, 2, 1).expect("valid BGRA swizzle");
    assert_eq!(rgba, vec![30, 20, 10, 255, 100, 150, 200, 255]);

    assert!(bgra_top_down_to_rgba(&bgra, 0, 1).is_err());
    assert!(bgra_top_down_to_rgba(&bgra, 1, 0).is_err());
    assert!(bgra_top_down_to_rgba(&bgra[..7], 2, 1).is_err());
}

#[test]
fn uniform_black_detection_distinguishes_blank_and_lit_frames() {
    assert!(is_uniform_black_rgba(&[]));
    assert!(is_uniform_black_rgba(&[0, 0, 0, 255, 0, 0, 0, 255]));
    assert!(!is_uniform_black_rgba(&[0, 0, 0, 255, 1, 0, 0, 255]));
}

#[test]
fn window_candidate_selection_prefers_ffxiv_class_then_largest_area() {
    let overlay_popup = WindowCandidateMeta {
        is_ffxiv_class: false,
        width: 3840,
        height: 2160,
    };
    let small_ffxiv = WindowCandidateMeta {
        is_ffxiv_class: true,
        width: 1280,
        height: 720,
    };
    let main_ffxiv = WindowCandidateMeta {
        is_ffxiv_class: true,
        width: 1920,
        height: 1080,
    };
    assert!(is_better_window_candidate(overlay_popup, None));
    assert!(is_better_window_candidate(small_ffxiv, Some(overlay_popup)));
    assert!(!is_better_window_candidate(
        overlay_popup,
        Some(small_ffxiv)
    ));
    assert!(is_better_window_candidate(main_ffxiv, Some(small_ffxiv)));
    assert!(!is_better_window_candidate(small_ffxiv, Some(main_ffxiv)));
}

#[test]
fn pair_metadata_includes_cli_neutral_upscaler_and_parity() {
    let cam = Camera::default();
    let opts = RenderOptions {
        atmosphere: AtmosphereOptions {
            eorzea_hour: 12.0,
            light_level: 0,
            weather_id: 2,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_housing_ssao: true,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let mut all_names = BTreeMap::new();
    all_names.insert(2u16, "Clear Skies".to_string());
    let catalog = WeatherCatalog {
        zone_weathers: vec![WeatherOption {
            id: 2,
            name: "Clear Skies".to_string(),
        }],
        all_names,
    };
    let sample = SyncedCameraSample {
        pos: cam.pos,
        yaw: cam.yaw,
        pitch: cam.pitch,
        fov_y_rad: cam.fov_y_rad,
        aspect: 16.0 / 9.0,
        roll_deg: 0.0,
        camera_index: 0,
        near_plane: 0.1,
        far_plane: 500.0,
        eorzea_hour: Some(12.0),
        weather_id: Some(2),
        light_level: Some(0),
        housing_ssao: Some(true),
        client_time: None,
        env: None,
        weather: None,
        graphics: Some(ClientGraphicsSample {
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
        }),
        indoor: None,
        territory: None,
    };

    let meta = format_pair_metadata(&PairMetadataInput {
        seq: 1,
        stem: "001-et1200-w2-b5-ssao1-fov72.3",
        game_file: "001-et1200-w2-b5-ssao1-fov72.3-game.png",
        app_file: "001-et1200-w2-b5-ssao1-fov72.3-app.png",
        game_dims: [1920, 1080],
        app_dims: [1920, 1080],
        capture_method: CaptureMethod::PrintWindow,
        sync_enabled: true,
        write_control_enabled: false,
        camera: &cam,
        options: &opts,
        weather_catalog: &catalog,
        client_sample: Some(&sample),
        adapted_lum: Some(1.5),
    });

    assert!(meta.contains("PrintWindow(PW_RENDERFULLCONTENT)"));
    assert!(meta.contains("cli=--cam "));
    assert!(meta.contains("upscaler_info_only=NVIDIA DLSS (DLAA / Native"));
    assert!(meta.contains("[INFO] Upscaler (참고)"));
    assert!(meta.contains("parity_diffs="));
    assert!(meta.contains("adapt_lum_r=1.5000000"));
}
