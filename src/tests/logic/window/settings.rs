use std::fs;
use std::path::{Path, PathBuf};

use super::TempTestDir;
use crate::assets::exd_fast::ExhLang;
use crate::i18n::UiLanguage;
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::settings::{
    AppSettings, CameraSettings, DisplayModeSetting, DisplaySettings, GraphicsSettings,
    InterfaceSettings, SETTINGS_FILE, SETTINGS_SCHEMA_VERSION, WheelMode, load_or_migrate_settings,
    resolve_settings_path, save_settings,
};
use crate::ui::editor::ui_prefs::{FurnitureFavorites, UiPreferences, save_ui_prefs};

#[test]
fn resolve_settings_path_handles_portable_presets_parent_and_temp_dirs() {
    let portable = Path::new(r"C:\MiragePrism\presets");
    assert_eq!(
        resolve_settings_path(portable),
        PathBuf::from(r"C:\MiragePrism").join(SETTINGS_FILE)
    );

    let data_portable = Path::new(r"C:\MiragePrism\data\presets");
    assert_eq!(
        resolve_settings_path(data_portable),
        PathBuf::from(r"C:\MiragePrism\data").join(SETTINGS_FILE)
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
        assert!(
            !default_opts.postfx.enable_dof,
            "{preset:?} should keep Depth of Field off by default"
        );
        assert_eq!(
            GraphicsPreset::detect(&default_opts),
            Some(preset),
            "{preset:?} should detect cleanly after apply"
        );
    }

    // Verify exact FFXIV 7.58 Dawntrail SystemGraphicPreset fidelity.
    GraphicsPreset::Maximum.apply_to_render_options(&mut default_opts, false);
    assert!(default_opts.postfx.enable_taa && !default_opts.postfx.enable_fxaa);
    assert!(default_opts.postfx.enable_vignette && default_opts.scene.enable_lightshafts);
    assert_eq!(
        (
            default_opts.postfx.gtao_quality,
            default_opts.postfx.ssr_quality,
        ),
        (GtaoQuality::High, SsrQuality::High)
    );
    assert_eq!(
        (
            default_opts.shadow.softness,
            default_opts.shadow.resolution,
            default_opts.shadow.cascades,
            default_opts.shadow.light_limit,
            default_opts.postfx.glare_quality,
            default_opts.scene.texture_anisotropy,
            default_opts.atmosphere.enable_wet_surfaces,
            default_opts.postfx.enable_godrays,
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
        (
            default_opts.postfx.gtao_quality,
            default_opts.postfx.ssr_quality,
        ),
        (GtaoQuality::Medium, SsrQuality::High)
    );
    assert!(default_opts.postfx.enable_taa && !default_opts.postfx.enable_fxaa);
    assert_eq!(
        (
            default_opts.shadow.resolution,
            default_opts.shadow.light_limit,
            default_opts.postfx.glare_quality,
            default_opts.scene.texture_anisotropy,
        ),
        (
            ShadowResolution::High,
            ShadowLightLimit::Normal,
            GlareQuality::High,
            TextureAnisotropy::X8,
        )
    );

    GraphicsPreset::HighLaptop.apply_to_render_options(&mut default_opts, false);
    assert!(!default_opts.postfx.enable_taa && default_opts.postfx.enable_fxaa);
    assert!(!default_opts.scene.enable_lightshafts && default_opts.postfx.enable_vignette);
    assert_eq!(
        (
            default_opts.shadow.resolution,
            default_opts.shadow.cascades,
            default_opts.shadow.light_limit,
            default_opts.scene.texture_anisotropy,
        ),
        (
            ShadowResolution::High,
            ShadowCascades::Best,
            ShadowLightLimit::Normal,
            TextureAnisotropy::X8,
        )
    );

    GraphicsPreset::StandardDesktop.apply_to_render_options(&mut default_opts, false);
    assert!(default_opts.postfx.enable_fxaa && !default_opts.postfx.enable_vignette);
    assert!(default_opts.atmosphere.enable_wet_surfaces);
    assert_eq!(
        (
            default_opts.shadow.softness,
            default_opts.shadow.resolution,
            default_opts.shadow.cascades,
            default_opts.shadow.light_limit,
            default_opts.scene.texture_anisotropy,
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
    assert!(
        !default_opts.postfx.enable_fxaa
            && default_opts.postfx.enable_bloom
            && default_opts.shadow.enabled
    );
    assert!(!default_opts.atmosphere.enable_wet_surfaces);
    assert_eq!(
        (
            default_opts.shadow.resolution,
            default_opts.postfx.glare_quality,
            default_opts.scene.texture_anisotropy,
        ),
        (
            ShadowResolution::Low,
            GlareQuality::Normal,
            TextureAnisotropy::X4,
        )
    );

    GraphicsPreset::HighDesktop.apply_to_render_options(&mut default_opts, false);
    default_opts.shadow.softness = ShadowSoftness::Strongest;
    assert_eq!(GraphicsPreset::detect(&default_opts), None);

    GraphicsPreset::HighDesktop.apply_to_render_options(&mut default_opts, false);
    default_opts.postfx.enable_vignette = false;
    assert_eq!(GraphicsPreset::detect(&default_opts), None);

    GraphicsPreset::Maximum.apply_to_render_options(&mut default_opts, false);
    default_opts.postfx.enable_dof = true;
    assert_eq!(GraphicsPreset::detect(&default_opts), None);

    // Non-blocking lock keeps housing_ssao untouched when requested.
    let mut locked_opts = RenderOptions {
        postfx: crate::renderer::PostFxOptions {
            enable_housing_ssao: true,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    GraphicsPreset::StandardDesktop.apply_to_render_options(&mut locked_opts, true);
    assert!(locked_opts.postfx.enable_housing_ssao);
}

#[test]
fn app_settings_legacy_json_defaults() {
    let legacy_display: DisplaySettings =
        serde_json::from_str(r#"{"limit_inactive_fps":false}"#).unwrap();
    assert!(!legacy_display.limit_inactive_fps);
    assert!(legacy_display.limit_idle_fps);

    let old: InterfaceSettings = serde_json::from_str(r#"{"font_size_px":14.0}"#).unwrap();
    assert!(!old.verbose_logging);
    assert!((old.panel_opacity - 0.88).abs() < 1e-6);

    let defaults = AppSettings::default();
    assert!(defaults.display.limit_idle_fps);
    assert!((defaults.interface.panel_opacity - 0.88).abs() < 1e-6);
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
            limit_idle_fps: false,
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
            panel_opacity: 0.92,
            favorite_stains: vec![4, 12],
            favorite_furniture: FurnitureFavorites::from_legacy(vec![101, 202]),
            show_validation_highlights: false,
            auto_attach_wall_mounted: false,
            controls_hint_dismissed: true,
            verbose_logging: true,
        },
        camera: CameraSettings {
            move_speed: 12.5,
            hfov_deg: Some(85.0),
            wheel_mode: WheelMode::Dolly,
            look_sensitivity: 1.75,
            invert_look_y: true,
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
            limit_idle_fps: true,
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
            panel_opacity: 0.1,
            favorite_stains: vec![0, 5, 5, 9],
            favorite_furniture: FurnitureFavorites {
                entries: Vec::new(),
                pending_legacy_ids: vec![0, 77, 77, 88],
            },
            show_validation_highlights: false,
            auto_attach_wall_mounted: true,
            controls_hint_dismissed: false,
            verbose_logging: true,
        },
        camera: CameraSettings {
            move_speed: f32::NAN,
            hfov_deg: Some(200.0),
            wheel_mode: WheelMode::FlySpeed,
            look_sensitivity: 50.0,
            invert_look_y: false,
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
    assert!((dirty.interface.panel_opacity - crate::settings::MIN_PANEL_OPACITY).abs() < 1e-6);
    assert_eq!(dirty.interface.favorite_stains, vec![5, 9]);
    assert_eq!(
        dirty.interface.favorite_furniture.pending_legacy_ids,
        vec![77, 88]
    );
    assert!(!dirty.interface.show_validation_highlights);
    assert!((dirty.camera.move_speed - 6.0).abs() < 1e-6);
    assert_eq!(dirty.camera.hfov_deg, Some(120.0));
    assert!((dirty.camera.look_sensitivity - crate::settings::MAX_LOOK_SENSITIVITY).abs() < 1e-6);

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
    assert!(!opts.postfx.enable_bloom);
    assert_eq!(opts.postfx.glare_quality, GlareQuality::Off);
    assert!(opts.postfx.enable_dof);
    assert!(opts.postfx.enable_godrays);
    assert!((opts.postfx.gamma - 0.85).abs() < 1e-4);
    assert_eq!(opts.postfx.output_lut_mode, OutputLutMode::Protanopia);
    assert!((opts.postfx.output_lut_strength - 0.5).abs() < 1e-4);

    let before = opts;
    let mut after = before;
    after.postfx.gamma = 1.1;
    after.shadow.softness = ShadowSoftness::Weak;
    after.postfx.glare_quality = GlareQuality::Normal;
    after.postfx.enable_bloom = true;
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

#[test]
fn onboarding_default_preset_keeps_dof_disabled() {
    use crate::settings::GraphicsPreset;
    use mirage_ui::onboarding::OnboardingState;

    let mut defaults = AppSettings::default();
    assert!(!defaults.graphics.enable_dof);

    let state = OnboardingState::from_settings(&defaults);
    assert_eq!(state.preset, GraphicsPreset::Maximum);

    state.preset.apply_to_settings(&mut defaults.graphics);
    assert!(!defaults.graphics.enable_dof);
    assert_eq!(
        GraphicsPreset::detect_settings(&defaults.graphics),
        Some(GraphicsPreset::Maximum)
    );

    let mut opts = RenderOptions::default();
    defaults.graphics.apply_to_render_options(&mut opts);
    assert!(!opts.postfx.enable_dof);
}
