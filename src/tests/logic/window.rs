#[path = "favorite_settings.rs"]
mod favorite_settings;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::assets::exd_fast::ExhLang;
use crate::i18n::UiLanguage;
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::settings::{
    AppSettings, CameraSettings, DisplayModeSetting, DisplaySettings, GraphicsSettings,
    InterfaceSettings, SETTINGS_FILE, SETTINGS_SCHEMA_VERSION, WheelMode, compute_effective_ppp,
    load_or_migrate_settings, resolve_settings_path, save_settings,
};
use crate::ui::editor::ui_prefs::{FurnitureFavorites, UiPreferences, save_ui_prefs};
use crate::window::layout::{ScreenRect, fit_centered_aspect_rect, fit_windowed_client_rect};

struct TempTestDir(PathBuf);

impl TempTestDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mirage_prism_window_test_{tag}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn centered_aspect_fit_handles_sub_monitor_resolutions_and_offsets() {
    let fhd = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    assert_eq!(fit_centered_aspect_rect(fhd, 16.0 / 9.0), fhd);

    let ultrawide_on_fhd = fit_centered_aspect_rect(fhd, 3440.0 / 1440.0);
    assert_eq!(ultrawide_on_fhd.width(), 1920);
    assert_eq!(ultrawide_on_fhd.height(), 804);
    assert_eq!(ultrawide_on_fhd.top, 138);
    assert_eq!(ultrawide_on_fhd.bottom, 942);

    let wuxga = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1200,
    };
    let sixteen_nine_on_16_10 = fit_centered_aspect_rect(wuxga, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_16_10.width(), 1920);
    assert_eq!(sixteen_nine_on_16_10.height(), 1080);
    assert_eq!(sixteen_nine_on_16_10.top, 60);
    assert_eq!(sixteen_nine_on_16_10.bottom, 1140);

    let portrait = ScreenRect {
        left: 0,
        top: 0,
        right: 1080,
        bottom: 1920,
    };
    let sixteen_nine_on_portrait = fit_centered_aspect_rect(portrait, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_portrait.width(), 1080);
    assert_eq!(sixteen_nine_on_portrait.height(), 608);
    assert_eq!(sixteen_nine_on_portrait.top, 656);
    assert_eq!(sixteen_nine_on_portrait.bottom, 1264);

    let ultrawide = ScreenRect {
        left: 0,
        top: 0,
        right: 3440,
        bottom: 1440,
    };
    let sixteen_nine_on_uw = fit_centered_aspect_rect(ultrawide, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_uw.width(), 2560);
    assert_eq!(sixteen_nine_on_uw.height(), 1440);
    assert_eq!(sixteen_nine_on_uw.left, 440);
    assert_eq!(sixteen_nine_on_uw.right, 3000);

    let left_sub = ScreenRect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let uw_on_left_sub = fit_centered_aspect_rect(left_sub, 3440.0 / 1440.0);
    assert_eq!(uw_on_left_sub.left, -1920);
    assert_eq!(uw_on_left_sub.right, 0);
    assert_eq!(uw_on_left_sub.top, 138);
    assert_eq!(uw_on_left_sub.bottom, 942);

    let narrow_on_left_sub = fit_centered_aspect_rect(left_sub, 16.0 / 10.0);
    assert_eq!(narrow_on_left_sub.width(), 1728);
    assert_eq!(narrow_on_left_sub.height(), 1080);
    assert_eq!(narrow_on_left_sub.left, -1824);
    assert_eq!(narrow_on_left_sub.right, -96);
}

#[test]
fn windowed_client_aspect_fit_accounts_for_chrome_and_stays_within_work_area() {
    let work_area = ScreenRect {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1032,
    };
    let frame_w = 16;
    let frame_h = 39;

    for target_aspect in [16.0 / 9.0, 3440.0 / 1440.0, 16.0 / 10.0, 0.75] {
        let outer = fit_windowed_client_rect(work_area, frame_w, frame_h, target_aspect);
        assert!(outer.left >= work_area.left);
        assert!(outer.top >= work_area.top);
        assert!(outer.right <= work_area.right);
        assert!(outer.bottom <= work_area.bottom);

        let client_w = outer.width() - frame_w;
        let client_h = outer.height() - frame_h;
        assert!(client_w >= 64 && client_h >= 64);
        let actual_aspect = client_w as f32 / client_h as f32;
        assert!(
            (actual_aspect - target_aspect).abs() < 0.01,
            "aspect mismatch for {target_aspect}: got {actual_aspect} ({client_w}x{client_h})"
        );
    }

    let fallback = fit_windowed_client_rect(work_area, frame_w, frame_h, f32::NAN);
    let client_w = (fallback.width() - frame_w) as f32;
    let client_h = (fallback.height() - frame_h) as f32;
    assert!(((client_w / client_h) - (16.0 / 9.0)).abs() < 0.01);
}

#[test]
fn compute_effective_ppp_resolution_aware_auto_and_override() {
    let cases = [
        (1280, 720, 1.0, None, 1.0),
        (1920, 1080, 1.0, None, 1.0),
        (1920, 1200, 1.0, None, 1.166_667),
        (2560, 1600, 1.0, None, 1.611_111),
        (2560, 1440, 1.0, None, 1.5),
        (2560, 1440, 1.25, None, 1.5),
        (2560, 1440, 1.5, None, 1.5),
        (2560, 1440, 1.75, None, 1.75),
        (3440, 1440, 1.0, None, 1.5),
        (3840, 2160, 1.0, None, 2.0),
        (3840, 2160, 1.5, None, 2.0),
        (1080, 1920, 1.0, None, 1.0),
        (2560, 1440, 1.5, Some(1.25), 1.25),
        (2560, 1440, 1.0, Some(0.25), 0.75),
        (2560, 1440, 1.0, Some(4.0), 2.5),
        (2560, 1440, f32::NAN, None, 1.5),
        (2560, 1440, 1.0, Some(f32::NAN), 1.5),
    ];
    for (w, h, os_dpi, override_scale, expected) in cases {
        let got = compute_effective_ppp(w, h, os_dpi, override_scale);
        assert!(
            (got - expected).abs() < 1e-4,
            "compute_effective_ppp({w}, {h}, {os_dpi}, {override_scale:?}) = {got}, expected {expected}"
        );
    }
}

#[test]
fn resolve_settings_path_handles_portable_presets_parent_and_temp_dirs() {
    let portable = Path::new(r"C:\MiragePrism\presets");
    assert_eq!(
        resolve_settings_path(portable),
        PathBuf::from(r"C:\MiragePrism").join(SETTINGS_FILE)
    );

    let isolated = Path::new(r"C:\Temp\custom_test_dir");
    assert_eq!(
        resolve_settings_path(isolated),
        isolated.join(SETTINGS_FILE)
    );
}

#[test]
fn graphics_presets_roundtrip_and_detect_custom_modifications() {
    use crate::renderer::{
        GlareQuality, GtaoQuality, ShadowCascades, ShadowLightLimit, ShadowResolution,
        ShadowSoftness, SsrQuality, TextureAnisotropy,
    };
    use crate::settings::GraphicsPreset;

    let mut default_opts = RenderOptions::default();
    for preset in GraphicsPreset::ALL {
        preset.apply_to_render_options(&mut default_opts, false);
        assert_eq!(
            GraphicsPreset::detect(&default_opts),
            Some(preset),
            "{preset:?} should detect cleanly after apply"
        );
    }

    // Verify exact FFXIV 7.58 Dawntrail SystemGraphicPreset fidelity.
    GraphicsPreset::Maximum.apply_to_render_options(&mut default_opts, false);
    assert!(default_opts.enable_taa && !default_opts.enable_fxaa);
    assert!(default_opts.enable_vignette && default_opts.enable_lightshafts);
    assert_eq!(
        (default_opts.gtao_quality, default_opts.ssr_quality),
        (GtaoQuality::High, SsrQuality::High)
    );
    assert_eq!(
        (
            default_opts.shadow_softness,
            default_opts.shadow_resolution,
            default_opts.shadow_cascades,
            default_opts.shadow_light_limit,
            default_opts.glare_quality,
            default_opts.texture_anisotropy,
            default_opts.enable_wet_surfaces,
            default_opts.enable_godrays,
        ),
        (
            ShadowSoftness::Strongest,
            ShadowResolution::High,
            ShadowCascades::Best,
            ShadowLightLimit::Normal,
            GlareQuality::High,
            TextureAnisotropy::X16,
            true,
            true,
        )
    );

    GraphicsPreset::HighDesktop.apply_to_render_options(&mut default_opts, false);
    assert_eq!(
        (default_opts.gtao_quality, default_opts.ssr_quality),
        (GtaoQuality::Medium, SsrQuality::High)
    );
    assert!(default_opts.enable_taa && !default_opts.enable_fxaa);
    assert_eq!(
        (
            default_opts.shadow_resolution,
            default_opts.shadow_light_limit,
            default_opts.glare_quality,
            default_opts.texture_anisotropy,
        ),
        (
            ShadowResolution::High,
            ShadowLightLimit::Normal,
            GlareQuality::High,
            TextureAnisotropy::X8,
        )
    );

    GraphicsPreset::HighLaptop.apply_to_render_options(&mut default_opts, false);
    assert!(!default_opts.enable_taa && default_opts.enable_fxaa);
    assert!(!default_opts.enable_lightshafts && default_opts.enable_vignette);
    assert_eq!(
        (
            default_opts.shadow_resolution,
            default_opts.shadow_cascades,
            default_opts.shadow_light_limit,
            default_opts.texture_anisotropy,
        ),
        (
            ShadowResolution::High,
            ShadowCascades::Best,
            ShadowLightLimit::Normal,
            TextureAnisotropy::X8,
        )
    );

    GraphicsPreset::StandardDesktop.apply_to_render_options(&mut default_opts, false);
    assert!(default_opts.enable_fxaa && !default_opts.enable_vignette);
    assert!(default_opts.enable_wet_surfaces);
    assert_eq!(
        (
            default_opts.shadow_softness,
            default_opts.shadow_resolution,
            default_opts.shadow_cascades,
            default_opts.shadow_light_limit,
            default_opts.texture_anisotropy,
        ),
        (
            ShadowSoftness::Weak,
            ShadowResolution::Normal,
            ShadowCascades::Normal,
            ShadowLightLimit::Low,
            TextureAnisotropy::X4,
        )
    );

    GraphicsPreset::StandardLaptop.apply_to_render_options(&mut default_opts, false);
    assert!(!default_opts.enable_fxaa && default_opts.enable_bloom && default_opts.enable_shadows);
    assert!(!default_opts.enable_wet_surfaces);
    assert_eq!(
        (
            default_opts.shadow_resolution,
            default_opts.glare_quality,
            default_opts.texture_anisotropy,
        ),
        (
            ShadowResolution::Low,
            GlareQuality::Normal,
            TextureAnisotropy::X4,
        )
    );

    GraphicsPreset::HighDesktop.apply_to_render_options(&mut default_opts, false);
    default_opts.shadow_softness = ShadowSoftness::Strongest;
    assert_eq!(GraphicsPreset::detect(&default_opts), None);

    GraphicsPreset::HighDesktop.apply_to_render_options(&mut default_opts, false);
    default_opts.enable_vignette = false;
    assert_eq!(GraphicsPreset::detect(&default_opts), None);

    // Non-blocking lock keeps housing_ssao untouched when requested.
    let mut locked_opts = RenderOptions {
        enable_housing_ssao: true,
        ..RenderOptions::default()
    };
    GraphicsPreset::StandardDesktop.apply_to_render_options(&mut locked_opts, true);
    assert!(locked_opts.enable_housing_ssao);
}

#[test]
fn segmented_control_fits_ko_en_ja_text_without_vertical_clipping() {
    use crate::ui::editor::{apply_font_size_to_context, theme};

    for font_px in [14.0_f32, 18.0] {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::ui::build_ui_font_definitions_for_lang(
            UiLanguage::Ko,
        ));
        apply_font_size_to_context(&ctx, font_px);
        let mut allocated = egui::Vec2::ZERO;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = 18.0;
                let mut current = UiLanguage::Ko;
                let items = [
                    (UiLanguage::Ko, UiLanguage::Ko.display_label(), ""),
                    (UiLanguage::En, UiLanguage::En.display_label(), ""),
                    (UiLanguage::Ja, UiLanguage::Ja.display_label(), ""),
                ];
                let before = ui.cursor().top();
                theme::segmented(ui, &mut current, &items);
                allocated.y = ui.cursor().top() - before;
            });
        });
        assert!(
            allocated.y >= font_px + 8.0,
            "segmented control height {:.1} too short for {font_px}px text",
            allocated.y
        );
    }
}

#[test]
fn app_settings_defaults_and_json_roundtrip() {
    let tmp = TempTestDir::new("roundtrip");
    let defaults = AppSettings::default();
    assert_eq!(defaults.schema_version, SETTINGS_SCHEMA_VERSION);
    assert_eq!(
        defaults.display.mode,
        DisplayModeSetting::BorderlessWindowed
    );
    assert_eq!(defaults.display.windowed_width, 1600);
    assert_eq!(defaults.display.windowed_height, 900);
    assert_eq!(defaults.display.max_fps, 0);
    assert!(defaults.display.limit_inactive_fps);
    assert_eq!(defaults.interface.ui_language, None);
    assert_eq!(defaults.interface.game_language, None);
    assert_eq!(defaults.interface.ui_scale_override, None);
    assert!(defaults.interface.show_validation_highlights);
    assert!(!defaults.interface.verbose_logging);
    let old: InterfaceSettings = serde_json::from_str(r#"{"font_size_px":14.0}"#).unwrap();
    assert!(!old.verbose_logging);
    assert_eq!(defaults.camera.wheel_mode, WheelMode::FlySpeed);
    assert_eq!(defaults.camera.hfov_deg, None);
    assert_eq!(
        defaults.graphics,
        GraphicsSettings::from_render_options(&RenderOptions::default())
    );

    let custom = AppSettings {
        schema_version: 99,
        game_dir: Some(PathBuf::from(r"C:\Games\FFXIV\game")),
        extra_game_dirs: vec![PathBuf::from(r"D:\FFXIV-KR\game")],
        onboarding_completed: true,
        display: DisplaySettings {
            mode: DisplayModeSetting::Windowed,
            windowed_width: 1920,
            windowed_height: 1080,
            max_fps: 144,
            limit_inactive_fps: false,
        },
        graphics: GraphicsSettings {
            show_furniture: false,
            enable_point_lights: false,
            enable_omni_shadows: false,
            enable_shadows: false,
            shadow_softness: crate::renderer::ShadowSoftness::Weak,
            shadow_resolution: crate::renderer::ShadowResolution::Low,
            shadow_cascades: crate::renderer::ShadowCascades::Off,
            shadow_light_limit: crate::renderer::ShadowLightLimit::Low,
            enable_gtao: true,
            gtao_quality: GtaoQuality::Medium,
            ssr_quality: SsrQuality::Low,
            texture_anisotropy: crate::renderer::TextureAnisotropy::X4,
            enable_wet_surfaces: false,
            enable_taa: false,
            enable_fxaa: false,
            enable_bloom: false,
            glare_quality: crate::renderer::GlareQuality::Off,
            enable_housing_ssao: false,
            enable_vignette: true,
            enable_dof: true,
            enable_godrays: true,
            enable_vfx: false,
            enable_lightshafts: false,
            enable_sgb_anim: false,
            sgb_anim_speed: 1.75,
            enable_light_flicker: true,
            legacy_vfx_hlsl: true,
            gamma: 0.9,
            output_lut_mode: crate::renderer::OutputLutMode::Protanopia,
            output_lut_strength: 0.6,
        },
        interface: InterfaceSettings {
            ui_language: Some(UiLanguage::Ja),
            game_language: Some(ExhLang::De),
            font_size_px: 16.0,
            ui_scale_override: Some(1.25),
            favorite_stains: vec![4, 12],
            favorite_furniture: FurnitureFavorites::from_legacy(vec![101, 202]),
            show_validation_highlights: false,
            auto_attach_wall_mounted: false,
            verbose_logging: true,
        },
        camera: CameraSettings {
            move_speed: 12.5,
            hfov_deg: Some(85.0),
            wheel_mode: WheelMode::Dolly,
        },
        keybinds: {
            let mut kb = crate::keybinds::KeyBindings::default();
            kb.assign(
                crate::keybinds::ShortcutAction::SavePreset,
                crate::keybinds::KeyCombo::ctrl(b'K' as u16),
            );
            kb
        },
    };
    save_settings(&tmp.0, &custom).unwrap();
    let loaded = load_or_migrate_settings(&tmp.0).settings;
    assert_eq!(loaded.schema_version, SETTINGS_SCHEMA_VERSION);
    assert_eq!(loaded.game_dir, custom.game_dir);
    assert_eq!(loaded.extra_game_dirs, custom.extra_game_dirs);
    assert!(loaded.onboarding_completed);
    assert_eq!(loaded.display, custom.display);
    assert_eq!(loaded.graphics, custom.graphics);
    assert_eq!(loaded.interface, custom.interface);
    assert_eq!(loaded.camera, custom.camera);
    assert_eq!(loaded.keybinds, custom.keybinds);
    assert_eq!(loaded.resolved_ui_language(), UiLanguage::Ja);

    let mut render_opts = RenderOptions::default();
    loaded.graphics.apply_to_render_options(&mut render_opts);
    assert_eq!(
        GraphicsSettings::from_render_options(&render_opts),
        loaded.graphics
    );
}

#[test]
fn app_settings_sanitizes_out_of_bounds_nan_and_duplicate_values() {
    let dirty = AppSettings {
        schema_version: 0,
        game_dir: Some(PathBuf::new()),
        extra_game_dirs: vec![
            PathBuf::new(),
            PathBuf::from(r"E:\KR\game"),
            PathBuf::from(r"e:\kr\game"),
        ],
        onboarding_completed: false,
        display: DisplaySettings {
            mode: DisplayModeSetting::Windowed,
            windowed_width: 100,
            windowed_height: 99_999,
            max_fps: 9_999,
            limit_inactive_fps: true,
        },
        graphics: GraphicsSettings {
            gtao_quality: GtaoQuality::Off,
            enable_gtao: true,
            sgb_anim_speed: f32::NAN,
            ..GraphicsSettings::default()
        },
        interface: InterfaceSettings {
            ui_language: None,
            game_language: Some(ExhLang::None),
            font_size_px: 99.0,
            ui_scale_override: Some(9.0),
            favorite_stains: vec![0, 5, 5, 9],
            favorite_furniture: FurnitureFavorites {
                entries: Vec::new(),
                pending_legacy_ids: vec![0, 77, 77, 88],
            },
            show_validation_highlights: false,
            auto_attach_wall_mounted: true,
            verbose_logging: true,
        },
        camera: CameraSettings {
            move_speed: f32::NAN,
            hfov_deg: Some(200.0),
            wheel_mode: WheelMode::FlySpeed,
        },
        keybinds: crate::keybinds::KeyBindings::default(),
    }
    .sanitized();
    assert_eq!(dirty.display.windowed_width, 640);
    assert_eq!(dirty.extra_game_dirs, vec![PathBuf::from(r"E:\KR\game")]);
    assert_eq!(dirty.display.windowed_height, 4320);
    assert_eq!(dirty.display.max_fps, 1000);
    assert!(!dirty.graphics.enable_gtao);
    assert!((dirty.graphics.sgb_anim_speed - 1.0).abs() < 1e-6);
    assert_eq!(dirty.interface.game_language, None);
    assert!((dirty.interface.font_size_px - 20.0).abs() < 1e-6);
    assert_eq!(dirty.interface.ui_scale_override, Some(2.5));
    assert_eq!(dirty.interface.favorite_stains, vec![5, 9]);
    assert_eq!(
        dirty.interface.favorite_furniture.pending_legacy_ids,
        vec![77, 88]
    );
    assert!(!dirty.interface.show_validation_highlights);
    assert!((dirty.camera.move_speed - 6.0).abs() < 1e-6);
    assert_eq!(dirty.camera.hfov_deg, Some(120.0));

    let low_speed = AppSettings {
        camera: CameraSettings {
            move_speed: 0.5,
            ..CameraSettings::default()
        },
        ..AppSettings::default()
    }
    .sanitized();
    assert_eq!(low_speed.camera.move_speed, 1.0);

    let high_speed = AppSettings {
        camera: CameraSettings {
            move_speed: 99.0,
            ..CameraSettings::default()
        },
        ..AppSettings::default()
    }
    .sanitized();
    assert_eq!(high_speed.camera.move_speed, 40.0);
}

#[test]
fn app_settings_migrates_legacy_ui_prefs_and_falls_back_on_corrupt_json() {
    let tmp = TempTestDir::new("migrate");
    let presets_dir = tmp.0.join("presets");
    fs::create_dir_all(&presets_dir).expect("create presets dir");

    let legacy = UiPreferences {
        font_size_px: 16.0,
        ui_scale_override: Some(1.5),
        favorite_stains: vec![3, 8, 3, 0],
        favorite_furniture: vec![50, 60, 50, 0],
    };
    save_ui_prefs(&presets_dir, &legacy);

    let settings_file = tmp.0.join(SETTINGS_FILE);
    assert!(!settings_file.exists());

    let migrated = load_or_migrate_settings(&presets_dir).settings;
    assert_eq!(
        migrated.display.mode,
        DisplayModeSetting::BorderlessWindowed
    );
    assert_eq!(migrated.camera.wheel_mode, WheelMode::FlySpeed);
    assert!((migrated.interface.font_size_px - 16.0).abs() < 1e-6);
    assert_eq!(migrated.interface.ui_scale_override, None);
    assert_eq!(migrated.interface.favorite_stains, vec![3, 8]);
    assert_eq!(
        migrated.interface.favorite_furniture.pending_legacy_ids,
        vec![50, 60]
    );

    save_settings(&presets_dir, &migrated).unwrap();
    assert!(settings_file.is_file());
    assert!(!presets_dir.join(SETTINGS_FILE).exists());
    assert_eq!(load_or_migrate_settings(&presets_dir).settings, migrated);

    fs::write(&settings_file, "{ invalid json").expect("write corrupt settings");
    assert_eq!(
        load_or_migrate_settings(&presets_dir).settings,
        AppSettings::default()
    );

    fs::write(
        &settings_file,
        r#"{"schema_version":2,"interface":{"strict_vanilla_validation":true,"show_validation_highlights":false}}"#,
    )
    .expect("write legacy strict_vanilla settings");
    let parsed = load_or_migrate_settings(&presets_dir);
    assert!(!parsed.migration_pending);
    assert!(!parsed.settings.interface.show_validation_highlights);
}

#[test]
fn format_save_toast_flags_over_limit_across_languages() {
    use crate::editor::BudgetStatus;
    use crate::window::format_save_toast;

    let ok_budget = BudgetStatus {
        used: 300,
        limit: 300,
        hidden_count: 0,
        near_limit: true,
        over_limit: false,
    };
    let over_int = BudgetStatus {
        used: 305,
        limit: 300,
        hidden_count: 0,
        near_limit: true,
        over_limit: true,
    };
    let over_ext = BudgetStatus {
        used: 45,
        limit: 40,
        hidden_count: 0,
        near_limit: true,
        over_limit: true,
    };

    let (msg_ok, warn_ok) = format_save_toast(UiLanguage::Ko, false, "내 집", ok_budget, ok_budget);
    assert!(!warn_ok);
    assert!(msg_ok.contains("저장 완료: 내 집"));

    for (lang, expect_lbl) in [
        (UiLanguage::Ko, "가구 수 제한 초과"),
        (UiLanguage::En, "Slot limit exceeded"),
        (UiLanguage::Ja, "設置上限超過"),
    ] {
        let (msg, warn) = format_save_toast(lang, true, "Test", over_int, ok_budget);
        assert!(warn);
        assert!(msg.contains(expect_lbl));
        assert!(msg.contains("305 / 300"));
    }

    let (msg_both, warn_both) =
        format_save_toast(UiLanguage::Ko, false, "Both", over_int, over_ext);
    assert!(warn_both);
    assert!(msg_both.contains("실내 305 / 300"));
    assert!(msg_both.contains("실외 45 / 40"));
}

#[test]
fn format_title_clean_release_omits_telemetry_and_preserves_dirty_and_hud_tags() {
    use crate::window::arbitration::WorkspaceMode;
    use crate::window::format_clean_title;

    assert_eq!(
        format_clean_title("My House", false, WorkspaceMode::Edit),
        "Mirage Prism — My House"
    );
    assert_eq!(
        format_clean_title("My House", true, WorkspaceMode::Edit),
        "Mirage Prism — My House*"
    );
    assert_eq!(
        format_clean_title("My House", false, WorkspaceMode::View),
        "Mirage Prism — My House [HUD OFF]"
    );

    let dirty_view = format_clean_title("My House", true, WorkspaceMode::View);
    assert_eq!(dirty_view, "Mirage Prism — My House* [HUD OFF]");
    for forbidden in [
        "FPS",
        "ms)",
        "items",
        "draws=",
        "UI_L=",
        "ET=",
        "cam=(",
        "[BG 15 FPS]",
        "[UNL]",
        "[SPRINT]",
        "[SYNC]",
        "[WRITE]",
        "[REF]",
    ] {
        assert!(
            !dirty_view.contains(forbidden),
            "clean title should not contain {forbidden}: {dirty_view}"
        );
    }
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn format_title_debug_includes_telemetry_and_compare_tags() {
    use crate::window::arbitration::WorkspaceMode;
    use crate::window::{TitleTelemetry, format_debug_title};

    let full = format_debug_title(
        "Test House",
        true,
        WorkspaceMode::View,
        &TitleTelemetry {
            fps: 144.0,
            ms: 6.94,
            items_used: 12,
            items_limit: 300,
            draws: 87,
            light_level: 2,
            eorzea_hour: 17.5,
            debug_mode: 2,
            camera_pos: [1.5, 2.0, -3.5],
            window_active: true,
            limit_inactive_fps: true,
            max_fps: 144,
            sprint_active: true,
            compare_sync_controlling: true,
            compare_sync_enabled: true,
            compare_write_control: true,
            compare_overlay_active: true,
        },
    );
    assert_eq!(
        full,
        "Mirage Prism — Test House* [HUD OFF] | 144.0 FPS (6.94 ms) | 12/300 items | draws=87 | UI_L=3 | ET=17:30 | 2:Albedo | cam=(1.5,2.0,-3.5) [144 FPS] [SPRINT] [SYNC] [WRITE] [REF]"
    );

    let bg = format_debug_title(
        "Quiet",
        false,
        WorkspaceMode::Edit,
        &TitleTelemetry {
            fps: 15.0,
            ms: 66.67,
            items_used: 0,
            items_limit: 400,
            draws: 10,
            light_level: 0,
            eorzea_hour: 0.0,
            debug_mode: 1,
            camera_pos: [0.0, 1.0, 2.0],
            window_active: false,
            limit_inactive_fps: true,
            max_fps: 0,
            sprint_active: false,
            compare_sync_controlling: false,
            compare_sync_enabled: true,
            compare_write_control: false,
            compare_overlay_active: false,
        },
    );
    assert_eq!(
        bg,
        "Mirage Prism — Quiet | 15.0 FPS (66.67 ms) | 0/400 items | draws=10 | UI_L=5 | ET=00:00 | 1:Lit | cam=(0.0,1.0,2.0) [BG 15 FPS] [SYNC-WAIT]"
    );

    let unl = format_debug_title(
        "Unlimited",
        false,
        WorkspaceMode::Edit,
        &TitleTelemetry {
            fps: 240.0,
            ms: 4.17,
            items_used: 5,
            items_limit: 40,
            draws: 22,
            light_level: 5,
            eorzea_hour: 12.0,
            debug_mode: 0,
            camera_pos: [-1.0, 0.5, 4.0],
            window_active: true,
            limit_inactive_fps: true,
            max_fps: 0,
            sprint_active: false,
            compare_sync_controlling: false,
            compare_sync_enabled: false,
            compare_write_control: false,
            compare_overlay_active: false,
        },
    );
    assert!(unl.ends_with("| UI_L=0 | ET=12:00 | Lit | cam=(-1.0,0.5,4.0) [UNL]"));
}

// Moved from editor_ui_vm.rs when pure UI tests extracted to `crates/mirage-ui`.
#[test]
fn fly_speed_wheel_steps_cleanly_by_one() {
    assert_eq!(crate::window::step_fly_speed(5.0, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(6.0, 1.0), 7.0);
    assert_eq!(crate::window::step_fly_speed(6.0, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 2.0), 7.0);
    assert_eq!(crate::window::step_fly_speed(5.0, -2.0), 3.0);
    assert_eq!(crate::window::step_fly_speed(5.5, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.5, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.3, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.3, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 0.25), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.0, -0.25), 4.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 0.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.5, 0.0), 5.5);
    assert_eq!(crate::window::step_fly_speed(1.0, -1.0), 1.0);
    assert_eq!(crate::window::step_fly_speed(1.0, 1.0), 2.0);
    assert_eq!(crate::window::step_fly_speed(0.5, -1.0), 1.0);
    assert_eq!(crate::window::step_fly_speed(0.5, 1.0), 2.0);
    assert_eq!(crate::window::step_fly_speed(40.0, 1.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(39.0, 3.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(39.5, 1.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(39.5, -1.0), 39.0);
}

#[test]
fn shell_or_fixture_click_opens_fixtures_tab_without_hijacking_deselect() {
    use glam::Vec3;

    use crate::housing_scene::ids::{
        ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, SceneOwner,
    };
    use crate::window::{apply_shell_click_to_ui_state, classify_shell_click_hit};

    let bounds = (Vec3::new(-15.0, -2.0, -15.0), Vec3::new(15.0, 12.0, 15.0));

    // Interior: Shell and Fixture hits classify positively.
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::ZERO,
            crate::housing_scene::ids::ZoneScope::Interior,
            ExteriorSurroundings::FlatStudio,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Fixture(FixtureSlot::TopWalls),
            Vec3::new(0.0, 5.0, 0.0),
            crate::housing_scene::ids::ZoneScope::Interior,
            ExteriorSurroundings::FlatStudio,
            bounds,
        ),
        Some(SceneOwner::Fixture(FixtureSlot::TopWalls))
    );

    // Exterior Ward: Fixture hits classify positively, in-bounds plot Shell does, distant terrain Shell does not.
    let ward = ExteriorSurroundings::Ward {
        district: crate::housing_scene::ids::HousingDistrict::LavenderBeds,
        plot_number: 3,
    };
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Fixture(FixtureSlot::Exterior(ExteriorFixtureKind::Roof)),
            Vec3::new(120.0, 30.0, 120.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        Some(SceneOwner::Fixture(FixtureSlot::Exterior(
            ExteriorFixtureKind::Roof
        )))
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(5.0, 0.0, 5.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(80.0, 2.0, -40.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        None
    );

    // MeadowStudio: in-bounds plot Shell opens Fixtures, distant tree/hills Shell does not.
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(5.0, 0.0, 5.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ExteriorSurroundings::MeadowStudio,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(90.0, 8.0, -70.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ExteriorSurroundings::MeadowStudio,
            bounds,
        ),
        None
    );

    // Empty selection + TopWalls click opens Fixtures drawer on Top floor tab.
    let mut ui_state = crate::ui::editor::EditorUiState::new();
    ui_state.bottom_dock_open = false;
    ui_state.bottom_tab = crate::ui::editor::BottomDockTab::Catalog;
    assert!(apply_shell_click_to_ui_state(
        &mut ui_state,
        crate::housing_scene::ids::ZoneScope::Interior,
        crate::housing_scene::ids::HouseSize::Large,
        false,
        Some(SceneOwner::Fixture(FixtureSlot::TopWalls)),
    ));
    assert!(ui_state.bottom_dock_open);
    assert_eq!(
        ui_state.bottom_tab,
        crate::ui::editor::BottomDockTab::Fixtures
    );
    assert_eq!(
        ui_state.fixtures.floor_tab,
        crate::ui::editor::FixtureFloorTab::Top
    );

    // Non-empty previous selection (deselecting furniture) does NOT hijack bottom dock.
    let mut ui_deselect = crate::ui::editor::EditorUiState::new();
    ui_deselect.bottom_dock_open = false;
    ui_deselect.bottom_tab = crate::ui::editor::BottomDockTab::Catalog;
    assert!(!apply_shell_click_to_ui_state(
        &mut ui_deselect,
        crate::housing_scene::ids::ZoneScope::Interior,
        crate::housing_scene::ids::HouseSize::Large,
        true,
        Some(SceneOwner::Shell),
    ));
    assert!(!ui_deselect.bottom_dock_open);
    assert_eq!(
        ui_deselect.bottom_tab,
        crate::ui::editor::BottomDockTab::Catalog
    );

    // Clicking empty sky (None) does NOT open Fixtures drawer.
    assert!(!apply_shell_click_to_ui_state(
        &mut ui_deselect,
        crate::housing_scene::ids::ZoneScope::Exterior,
        crate::housing_scene::ids::HouseSize::Large,
        false,
        None,
    ));
    assert!(!ui_deselect.bottom_dock_open);
}

#[test]
fn has_viewport_highlight_error_excludes_slot_limit_only() {
    use crate::editor::validation::{
        ObjectValidation, SpecialCapKind, ValidationIssueKind, ValidationSeverity,
    };
    use crate::window::has_viewport_highlight_error;

    let mut slot_only = ObjectValidation::default();
    slot_only.push(
        ValidationSeverity::Error,
        ValidationIssueKind::TotalSlotLimitExceeded {
            used: 205,
            limit: 200,
        },
    );
    assert_eq!(slot_only.worst, ValidationSeverity::Error);
    assert!(!has_viewport_highlight_error(&slot_only));

    let mut special_cap = ObjectValidation::default();
    special_cap.push(
        ValidationSeverity::Error,
        ValidationIssueKind::SpecialCategoryCapExceeded {
            kind: SpecialCapKind::Aquarium,
            used: 11,
            limit: 10,
        },
    );
    assert!(has_viewport_highlight_error(&special_cap));

    let mut mixed = slot_only.clone();
    mixed.push(
        ValidationSeverity::Error,
        ValidationIssueKind::SpecialCategoryCapExceeded {
            kind: SpecialCapKind::Aquarium,
            used: 11,
            limit: 10,
        },
    );
    assert!(has_viewport_highlight_error(&mixed));
}

#[test]
fn keybind_vk_constants_match_win32_headers() {
    use crate::keybinds::vk;
    use windows::Win32::UI::Input::KeyboardAndMouse as win_vk;
    let pairs: &[(&str, u16, u16)] = &[
        ("VK_BACK", vk::VK_BACK, win_vk::VK_BACK.0),
        ("VK_TAB", vk::VK_TAB, win_vk::VK_TAB.0),
        ("VK_RETURN", vk::VK_RETURN, win_vk::VK_RETURN.0),
        ("VK_SHIFT", vk::VK_SHIFT, win_vk::VK_SHIFT.0),
        ("VK_CONTROL", vk::VK_CONTROL, win_vk::VK_CONTROL.0),
        ("VK_MENU", vk::VK_MENU, win_vk::VK_MENU.0),
        ("VK_ESCAPE", vk::VK_ESCAPE, win_vk::VK_ESCAPE.0),
        ("VK_SPACE", vk::VK_SPACE, win_vk::VK_SPACE.0),
        ("VK_PRIOR", vk::VK_PRIOR, win_vk::VK_PRIOR.0),
        ("VK_NEXT", vk::VK_NEXT, win_vk::VK_NEXT.0),
        ("VK_END", vk::VK_END, win_vk::VK_END.0),
        ("VK_HOME", vk::VK_HOME, win_vk::VK_HOME.0),
        ("VK_LEFT", vk::VK_LEFT, win_vk::VK_LEFT.0),
        ("VK_UP", vk::VK_UP, win_vk::VK_UP.0),
        ("VK_RIGHT", vk::VK_RIGHT, win_vk::VK_RIGHT.0),
        ("VK_DOWN", vk::VK_DOWN, win_vk::VK_DOWN.0),
        ("VK_INSERT", vk::VK_INSERT, win_vk::VK_INSERT.0),
        ("VK_DELETE", vk::VK_DELETE, win_vk::VK_DELETE.0),
        ("VK_LWIN", vk::VK_LWIN, win_vk::VK_LWIN.0),
        ("VK_RWIN", vk::VK_RWIN, win_vk::VK_RWIN.0),
        ("VK_NUMPAD0", vk::VK_NUMPAD0, win_vk::VK_NUMPAD0.0),
        ("VK_NUMPAD9", vk::VK_NUMPAD9, win_vk::VK_NUMPAD9.0),
        ("VK_MULTIPLY", vk::VK_MULTIPLY, win_vk::VK_MULTIPLY.0),
        ("VK_ADD", vk::VK_ADD, win_vk::VK_ADD.0),
        ("VK_SUBTRACT", vk::VK_SUBTRACT, win_vk::VK_SUBTRACT.0),
        ("VK_DIVIDE", vk::VK_DIVIDE, win_vk::VK_DIVIDE.0),
        ("VK_F1", vk::VK_F1, win_vk::VK_F1.0),
        ("VK_F4", vk::VK_F4, win_vk::VK_F4.0),
        ("VK_F11", vk::VK_F11, win_vk::VK_F11.0),
        ("VK_F12", vk::VK_F12, win_vk::VK_F12.0),
        ("VK_LSHIFT", vk::VK_LSHIFT, win_vk::VK_LSHIFT.0),
        ("VK_RSHIFT", vk::VK_RSHIFT, win_vk::VK_RSHIFT.0),
        ("VK_LCONTROL", vk::VK_LCONTROL, win_vk::VK_LCONTROL.0),
        ("VK_RCONTROL", vk::VK_RCONTROL, win_vk::VK_RCONTROL.0),
        ("VK_LMENU", vk::VK_LMENU, win_vk::VK_LMENU.0),
        ("VK_RMENU", vk::VK_RMENU, win_vk::VK_RMENU.0),
        ("VK_OEM_1", vk::VK_OEM_1, win_vk::VK_OEM_1.0),
        ("VK_OEM_PLUS", vk::VK_OEM_PLUS, win_vk::VK_OEM_PLUS.0),
        ("VK_OEM_COMMA", vk::VK_OEM_COMMA, win_vk::VK_OEM_COMMA.0),
        ("VK_OEM_MINUS", vk::VK_OEM_MINUS, win_vk::VK_OEM_MINUS.0),
        ("VK_OEM_PERIOD", vk::VK_OEM_PERIOD, win_vk::VK_OEM_PERIOD.0),
        ("VK_OEM_2", vk::VK_OEM_2, win_vk::VK_OEM_2.0),
        ("VK_OEM_3", vk::VK_OEM_3, win_vk::VK_OEM_3.0),
        ("VK_OEM_4", vk::VK_OEM_4, win_vk::VK_OEM_4.0),
        ("VK_OEM_5", vk::VK_OEM_5, win_vk::VK_OEM_5.0),
        ("VK_OEM_6", vk::VK_OEM_6, win_vk::VK_OEM_6.0),
        ("VK_OEM_7", vk::VK_OEM_7, win_vk::VK_OEM_7.0),
    ];
    for &(name, actual, expected) in pairs {
        assert_eq!(actual, expected, "{name} mismatch");
    }
}

#[test]
fn legacy_v2_graphics_json_defaults_and_sanitizes_new_fields() {
    use crate::renderer::{
        GlareQuality, OutputLutMode, ShadowCascades, ShadowLightLimit, ShadowResolution,
        ShadowSoftness, TextureAnisotropy,
    };

    let legacy_json = r#"{
        "schema_version": 2,
        "graphics": {
            "enable_bloom": true,
            "enable_shadows": false
        }
    }"#;
    let parsed: AppSettings = serde_json::from_str(legacy_json).expect("legacy v2 parses");
    assert_eq!(parsed.graphics.shadow_softness, ShadowSoftness::Strong);
    assert_eq!(parsed.graphics.shadow_resolution, ShadowResolution::High);
    assert_eq!(parsed.graphics.shadow_cascades, ShadowCascades::Best);
    assert_eq!(
        parsed.graphics.shadow_light_limit,
        ShadowLightLimit::Maximum
    );
    assert_eq!(parsed.graphics.glare_quality, GlareQuality::High);
    assert_eq!(parsed.graphics.texture_anisotropy, TextureAnisotropy::X16);
    assert!(parsed.graphics.enable_wet_surfaces);
    assert!(!parsed.graphics.enable_dof);
    assert!(!parsed.graphics.enable_godrays);
    assert!((parsed.graphics.gamma - 1.0).abs() < 1e-6);
    assert_eq!(parsed.graphics.output_lut_mode, OutputLutMode::Off);

    // Sanitize clamps gamma & LUT strength and reconciles bloom <-> glare_quality.
    let mut dirty = GraphicsSettings {
        enable_bloom: true,
        glare_quality: GlareQuality::Off,
        gamma: 5.0,
        output_lut_strength: -0.5,
        ..GraphicsSettings::default()
    }
    .sanitized();
    assert!(!dirty.enable_bloom);
    assert_eq!(dirty.glare_quality, GlareQuality::Off);
    assert!((dirty.gamma - 1.2).abs() < 1e-6);
    assert!((dirty.output_lut_strength - 0.0).abs() < 1e-6);

    dirty = GraphicsSettings {
        enable_bloom: false,
        glare_quality: GlareQuality::Normal,
        gamma: f32::NAN,
        output_lut_strength: 2.0,
        ..GraphicsSettings::default()
    }
    .sanitized();
    assert!(!dirty.enable_bloom);
    assert_eq!(dirty.glare_quality, GlareQuality::Off);
    assert!((dirty.gamma - 1.0).abs() < 1e-6);
    assert!((dirty.output_lut_strength - 1.0).abs() < 1e-6);
}

#[test]
fn launch_overrides_and_record_graphics_edit_handle_new_client_settings() {
    use crate::cli::parse_args;
    use crate::launch::{LaunchRenderOverrides, record_graphics_edit};
    use crate::renderer::{GlareQuality, OutputLutMode, ShadowSoftness};

    let cli = parse_args(
        [
            "--gamma",
            "0.85",
            "--dof",
            "--godrays",
            "--output-lut",
            "p",
            "--output-lut-strength",
            "0.5",
            "--no-bloom",
        ]
        .into_iter()
        .map(str::to_owned),
    )
    .unwrap();
    let mut ov = LaunchRenderOverrides::from_cli(&cli);
    let mut opts = RenderOptions::default();
    ov.apply_to_options(&mut opts, true);
    assert!(!opts.enable_bloom);
    assert_eq!(opts.glare_quality, GlareQuality::Off);
    assert!(opts.enable_dof);
    assert!(opts.enable_godrays);
    assert!((opts.gamma - 0.85).abs() < 1e-4);
    assert_eq!(opts.output_lut_mode, OutputLutMode::Protanopia);
    assert!((opts.output_lut_strength - 0.5).abs() < 1e-4);

    let before = opts;
    let mut after = before;
    after.gamma = 1.1;
    after.shadow_softness = ShadowSoftness::Weak;
    after.glare_quality = GlareQuality::Normal;
    after.enable_bloom = true;
    ov.release_edited_options(before, after);
    assert_eq!(ov.gamma, None);
    assert!(!ov.no_bloom);

    let mut settings = AppSettings::default();
    record_graphics_edit(&mut settings, before, after);
    assert!((settings.graphics.gamma - 1.1).abs() < 1e-4);
    assert_eq!(settings.graphics.shadow_softness, ShadowSoftness::Weak);
    assert_eq!(settings.graphics.glare_quality, GlareQuality::Normal);
    assert!(settings.graphics.enable_bloom);
}
