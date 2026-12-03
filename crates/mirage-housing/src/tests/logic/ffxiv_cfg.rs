use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::ffxiv_cfg::{
    FfxivCfgEdition, FfxivCfgNoticeDetail, FfxivCfgNoticeKind, build_ffxiv_cfg_import_plan,
    discover_ffxiv_cfg_files_in, load_ffxiv_cfg, parse_ffxiv_cfg,
};
use crate::scene::render_types::{
    GlareQuality, GtaoQuality, OutputLutMode, ShadowCascades, ShadowLightLimit, ShadowResolution,
    ShadowSoftness, SsrQuality, TextureAnisotropy,
};
use crate::settings::{DisplayModeSetting, DisplaySettings, GraphicsSettings};

static CFG_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempCfgDir(PathBuf);

impl TempCfgDir {
    fn new(tag: &str) -> Self {
        let id = CFG_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mp-ffxiv-cfg-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempCfgDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn parses_bom_crlf_tab_and_space_and_rejects_non_ffxiv_cfg() {
    let raw = "\u{feff}<FINAL FANTASY XIV Config File>\r\n\
        <Display Settings>\r\n\
        ScreenMode\t2\r\n\
        ScreenWidth 2560\r\n\
        ScreenHeight\t1440\r\n\
        <Graphics Settings DX11>\r\n\
        AntiAliasing_DX11\t2\r\n";
    let parsed = parse_ffxiv_cfg(raw).expect("valid config parses");
    assert_eq!(parsed.get("Display Settings", "ScreenMode"), Some("2"));
    assert_eq!(parsed.get("Display Settings", "ScreenWidth"), Some("2560"));
    assert_eq!(
        parsed.get("Graphics Settings DX11", "AntiAliasing_DX11"),
        Some("2")
    );

    let err = parse_ffxiv_cfg("[General]\nFoo=Bar\n").expect_err("non-FFXIV config rejected");
    assert!(!err.to_string().is_empty());
}

#[test]
fn discovers_regional_configs_and_deduplicates_dirs() {
    let tmp = TempCfgDir::new("discover");
    let global_cfg = tmp
        .path()
        .join("My Games")
        .join("FINAL FANTASY XIV - A Realm Reborn")
        .join("FFXIV.cfg");
    let korea_cfg = tmp
        .path()
        .join("My Games")
        .join("FINAL FANTASY XIV - KOREA")
        .join("FFXIV.cfg");
    let taiwan_cfg = tmp
        .path()
        .join("My Games")
        .join("FINAL FANTASY XIV - TC")
        .join("FFXIV.cfg");
    let cn_root = tmp.path().join("cn_client");
    let cn_game = cn_root.join("game");
    fs::create_dir_all(cn_game.join("sqpack")).unwrap();
    let china_cfg = cn_game
        .join("My Games")
        .join("FINAL FANTASY XIV - A Realm Reborn")
        .join("FFXIV.cfg");

    for path in [&global_cfg, &korea_cfg, &taiwan_cfg, &china_cfg] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "<FINAL FANTASY XIV Config File>\n").unwrap();
    }

    let docs_dirs = vec![tmp.path().to_path_buf(), tmp.path().to_path_buf()];
    let game_dirs = vec![cn_root.clone(), cn_game.clone()];
    let found = discover_ffxiv_cfg_files_in(&docs_dirs, &game_dirs);

    for (expected_edition, expected_path) in [
        (FfxivCfgEdition::Global, &global_cfg),
        (FfxivCfgEdition::Korea, &korea_cfg),
        (FfxivCfgEdition::Taiwan, &taiwan_cfg),
        (FfxivCfgEdition::China, &china_cfg),
    ] {
        assert!(
            found
                .iter()
                .any(|d| d.edition == expected_edition && &d.path == expected_path),
            "missing {expected_edition:?} at {}",
            expected_path.display()
        );
        assert_eq!(
            found.iter().filter(|d| &d.path == expected_path).count(),
            1,
            "duplicate entry for {}",
            expected_path.display()
        );
        assert_eq!(FfxivCfgEdition::from_path(expected_path), expected_edition);
    }

    assert_eq!(
        FfxivCfgEdition::from_path(Path::new(r"D:\Backups\FFXIV.cfg")),
        FfxivCfgEdition::Custom
    );

    let loaded = load_ffxiv_cfg(&korea_cfg).expect("load_ffxiv_cfg reads file");
    assert!(loaded.get("Display Settings", "ScreenMode").is_none());
}

const FULL_CLIENT_CFG_SAMPLE: &str = "<FINAL FANTASY XIV Config File>\n\
    <Display Settings>\n\
    ScreenMode\t1\n\
    ScreenWidth\t1920\n\
    ScreenHeight\t1080\n\
    Fps\t1\n\
    Refreshrate\t144\n\
    FPSInActive\t0\n\
    Gamma\t100\n\
    <Graphics Settings>\n\
    ShadowSoftShadowType\t0\n\
    DepthOfField\t1\n\
    <Graphics Settings DX11>\n\
    AntiAliasing_DX11\t2\n\
    TextureAnisotropicQuality_DX11\t1\n\
    SSAO_DX11\t3\n\
    ReflectionType_DX11\t1\n\
    WaterWet_DX11\t0\n\
    ShadowTextureSizeType_DX11\t1\n\
    ShadowCascadeCountType_DX11\t0\n\
    ShadowLightValidType\t1\n\
    Glare_DX11\t1\n\
    RadialBlur_DX11\t1\n\
    Vignetting_DX11\t0\n\
    AccessibilityColorBlindFilterEnable\t1\n\
    AccessibilityColorBlindFilterType\t1\n\
    AccessibilityColorBlindFilterStrength\t75\n\
    GraphicsRezoUpscaleType\t1\n\
    GraphicsRezoScale\t85\n\
    <UI Settings>\n\
    DynamicRezoType\t1\n";

#[test]
fn maps_full_client_config_display_and_graphics() {
    let cfg = parse_ffxiv_cfg(FULL_CLIENT_CFG_SAMPLE).unwrap();
    let plan = build_ffxiv_cfg_import_plan(
        Path::new("C:\\Users\\Test\\FFXIV.cfg"),
        FfxivCfgEdition::Custom,
        &cfg,
        DisplaySettings::default(),
        GraphicsSettings::default(),
    );

    assert_eq!(
        plan.target_display.mode,
        DisplayModeSetting::BorderlessWindowed
    );
    assert_eq!(plan.target_display.windowed_width, 1920);
    assert_eq!(plan.target_display.windowed_height, 1080);
    assert_eq!(plan.target_display.max_fps, 144);
    assert!(!plan.target_display.limit_inactive_fps);

    assert!(plan.target_graphics.enable_taa);
    assert!(!plan.target_graphics.enable_fxaa);
    assert_eq!(
        plan.target_graphics.texture_anisotropy,
        TextureAnisotropy::X8
    );
    assert!(plan.target_graphics.enable_gtao);
    assert_eq!(plan.target_graphics.gtao_quality, GtaoQuality::Medium);
    assert_eq!(plan.target_graphics.ssr_quality, SsrQuality::Low);
    assert!(!plan.target_graphics.enable_wet_surfaces);
    assert_eq!(plan.target_graphics.shadow_softness, ShadowSoftness::Weak);
    assert_eq!(
        plan.target_graphics.shadow_resolution,
        ShadowResolution::Normal
    );
    assert_eq!(plan.target_graphics.shadow_cascades, ShadowCascades::Off);
    assert_eq!(
        plan.target_graphics.shadow_light_limit,
        ShadowLightLimit::Normal
    );
    assert!(plan.target_graphics.enable_bloom);
    assert_eq!(plan.target_graphics.glare_quality, GlareQuality::Normal);
    assert!(plan.target_graphics.enable_dof);
    assert!(plan.target_graphics.enable_godrays);
    assert!(!plan.target_graphics.enable_vignette);
    assert!((plan.target_graphics.gamma - 0.8).abs() < 1e-4);
    assert_eq!(
        plan.target_graphics.output_lut_mode,
        OutputLutMode::Deuteranopia
    );
    assert!((plan.target_graphics.output_lut_strength - 0.75).abs() < 1e-4);
}

#[test]
fn maps_upscaler_notices_and_omits_unchanged_fields() {
    let cfg = parse_ffxiv_cfg(FULL_CLIENT_CFG_SAMPLE).unwrap();
    let plan = build_ffxiv_cfg_import_plan(
        Path::new("C:\\Users\\Test\\FFXIV.cfg"),
        FfxivCfgEdition::Custom,
        &cfg,
        DisplaySettings::default(),
        GraphicsSettings::default(),
    );

    assert!(plan.notices.iter().any(|n| {
        n.kind == FfxivCfgNoticeKind::Approximate
            && n.detail
                == FfxivCfgNoticeDetail::FpsDivider {
                    refresh: 144,
                    fps: 144,
                }
    }));
    assert!(plan.notices.iter().any(|n| {
        n.kind == FfxivCfgNoticeKind::Unsupported
            && n.detail
                == FfxivCfgNoticeDetail::UpscalerNative {
                    upscaler: "NVIDIA DLSS",
                    scale: 85,
                    dynamic: true,
                }
    }));
    assert!(plan.unchanged_count >= 1);

    let second = build_ffxiv_cfg_import_plan(
        Path::new("C:\\Users\\Test\\FFXIV.cfg"),
        FfxivCfgEdition::Custom,
        &cfg,
        plan.target_display,
        plan.target_graphics,
    );
    assert!(second.display_changes.is_empty());
    assert!(second.graphics_changes.is_empty());
    assert!(second.unchanged_count >= 18);
}

#[test]
fn maps_colorblind_types_explicitly_without_cast_swap_and_fsr_divider_modes() {
    for (raw_type, expected_mode) in [
        (0u32, OutputLutMode::Protanopia),
        (1u32, OutputLutMode::Deuteranopia),
        (2u32, OutputLutMode::Tritanopia),
    ] {
        let txt = format!(
            "<FINAL FANTASY XIV Config File>\n\
             <Graphics Settings DX11>\n\
             AccessibilityColorBlindFilterEnable\t1\n\
             AccessibilityColorBlindFilterType\t{raw_type}\n\
             GraphicsRezoUpscaleType\t0\n"
        );
        let cfg = parse_ffxiv_cfg(&txt).unwrap();
        let plan = build_ffxiv_cfg_import_plan(
            Path::new("FFXIV.cfg"),
            FfxivCfgEdition::Global,
            &cfg,
            DisplaySettings::default(),
            GraphicsSettings::default(),
        );
        assert_eq!(plan.target_graphics.output_lut_mode, expected_mode);
        assert!(plan.notices.iter().any(|n| {
            matches!(
                n.detail,
                FfxivCfgNoticeDetail::UpscalerNative {
                    upscaler: "AMD FSR",
                    ..
                }
            )
        }));
    }

    let div_txt = "<FINAL FANTASY XIV Config File>\n\
        <Display Settings>\n\
        ScreenMode\t0\n\
        Fps\t2\n\
        Refreshrate\t60\n";
    let cfg = parse_ffxiv_cfg(div_txt).unwrap();
    let plan = build_ffxiv_cfg_import_plan(
        Path::new("FFXIV.cfg"),
        FfxivCfgEdition::Global,
        &cfg,
        DisplaySettings::default(),
        GraphicsSettings::default(),
    );
    assert_eq!(plan.target_display.mode, DisplayModeSetting::Windowed);
    assert_eq!(plan.target_display.max_fps, 30);
}
