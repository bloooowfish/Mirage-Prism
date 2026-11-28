use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::assets::exd_fast::ExhLang;
use crate::i18n::{UiLanguage, detect_system_ui_language};
use crate::keybinds::KeyBindings;
use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::ui::editor::ui_prefs::{
    FurnitureFavorites, UiPreferences, prefs_path, sanitize_favorite_stains,
};
use crate::ui::editor::{DEFAULT_FONT_SIZE_PX, clamp_font_size};

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;
pub const SETTINGS_FILE: &str = "settings.json";

const DEFAULT_WINDOWED_WIDTH: u32 = 1600;
const DEFAULT_WINDOWED_HEIGHT: u32 = 900;
const MIN_WINDOWED_WIDTH: u32 = 640;
const MAX_WINDOWED_WIDTH: u32 = 7680;
const MIN_WINDOWED_HEIGHT: u32 = 480;
const MAX_WINDOWED_HEIGHT: u32 = 4320;
const MAX_FPS_LIMIT: u32 = 1000;
const MIN_UI_SCALE: f32 = 0.75;
const MAX_UI_SCALE: f32 = 2.5;
const MIN_OS_DPI_SCALE: f32 = 0.75;
const MAX_OS_DPI_SCALE: f32 = 4.0;
const MIN_MOVE_SPEED: f32 = 0.5;
const MAX_MOVE_SPEED: f32 = 40.0;
const MIN_SGB_ANIM_SPEED: f32 = 0.0;
const MAX_SGB_ANIM_SPEED: f32 = 3.0;

static SETTINGS_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayModeSetting {
    #[default]
    BorderlessWindowed,
    Windowed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelMode {
    #[default]
    FlySpeed,
    Dolly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub mode: DisplayModeSetting,
    pub windowed_width: u32,
    pub windowed_height: u32,
    pub max_fps: u32,
    pub limit_inactive_fps: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            mode: DisplayModeSetting::BorderlessWindowed,
            windowed_width: DEFAULT_WINDOWED_WIDTH,
            windowed_height: DEFAULT_WINDOWED_HEIGHT,
            max_fps: 0,
            limit_inactive_fps: true,
        }
    }
}

impl DisplaySettings {
    fn sanitized(self) -> Self {
        Self {
            mode: self.mode,
            windowed_width: self
                .windowed_width
                .clamp(MIN_WINDOWED_WIDTH, MAX_WINDOWED_WIDTH),
            windowed_height: self
                .windowed_height
                .clamp(MIN_WINDOWED_HEIGHT, MAX_WINDOWED_HEIGHT),
            max_fps: self.max_fps.min(MAX_FPS_LIMIT),
            limit_inactive_fps: self.limit_inactive_fps,
        }
    }
}

mod gtao_quality_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::renderer::GtaoQuality;

    pub fn serialize<S: Serializer>(val: &GtaoQuality, s: S) -> Result<S::Ok, S::Error> {
        let tag = match val {
            GtaoQuality::High => "high",
            GtaoQuality::Medium => "medium",
            GtaoQuality::Off => "off",
        };
        s.serialize_str(tag)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<GtaoQuality, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(match raw.to_ascii_lowercase().as_str() {
            "high" => GtaoQuality::High,
            "medium" => GtaoQuality::Medium,
            "off" => GtaoQuality::Off,
            _ => GtaoQuality::default(),
        })
    }
}

mod ssr_quality_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::renderer::SsrQuality;

    pub fn serialize<S: Serializer>(val: &SsrQuality, s: S) -> Result<S::Ok, S::Error> {
        let tag = match val {
            SsrQuality::Off => "off",
            SsrQuality::Low => "low",
            SsrQuality::High => "high",
        };
        s.serialize_str(tag)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SsrQuality, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(match raw.to_ascii_lowercase().as_str() {
            "off" => SsrQuality::Off,
            "low" => SsrQuality::Low,
            "high" => SsrQuality::High,
            _ => SsrQuality::default(),
        })
    }
}

mod opt_exh_lang_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::assets::exd_fast::ExhLang;

    pub fn serialize<S: Serializer>(val: &Option<ExhLang>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(lang) if *lang != ExhLang::None => s.serialize_str(lang.code()),
            _ => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ExhLang>, D::Error> {
        let Some(code) = Option::<String>::deserialize(d)? else {
            return Ok(None);
        };
        Ok(match code.to_ascii_lowercase().as_str() {
            "ja" => Some(ExhLang::Ja),
            "en" => Some(ExhLang::En),
            "de" => Some(ExhLang::De),
            "fr" => Some(ExhLang::Fr),
            "ko" => Some(ExhLang::Ko),
            "chs" => Some(ExhLang::Chs),
            "tc" => Some(ExhLang::Tc),
            _ => None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsSettings {
    pub show_furniture: bool,
    pub enable_point_lights: bool,
    pub enable_omni_shadows: bool,
    pub enable_shadows: bool,
    pub enable_gtao: bool,
    #[serde(with = "gtao_quality_serde")]
    pub gtao_quality: GtaoQuality,
    #[serde(with = "ssr_quality_serde")]
    pub ssr_quality: SsrQuality,
    pub enable_taa: bool,
    pub enable_fxaa: bool,
    pub enable_bloom: bool,
    pub enable_housing_ssao: bool,
    pub enable_vignette: bool,
    pub enable_vfx: bool,
    pub enable_lightshafts: bool,
    pub enable_sgb_anim: bool,
    pub sgb_anim_speed: f32,
    pub enable_light_flicker: bool,
    pub legacy_vfx_hlsl: bool,
}

impl Default for GraphicsSettings {
    fn default() -> Self {
        Self::from_render_options(&RenderOptions::default())
    }
}

/// Retail FFXIV Dawntrail graphics quality presets matching client `Addon` presets (`4060`, `16300..16311`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsPreset {
    Maximum,
    HighDesktop,
    HighLaptop,
    StandardDesktop,
    StandardLaptop,
}

impl GraphicsPreset {
    pub const ALL: [Self; 5] = [
        Self::Maximum,
        Self::HighDesktop,
        Self::HighLaptop,
        Self::StandardDesktop,
        Self::StandardLaptop,
    ];

    pub const fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Maximum => lang.pick("최고 품질", "Maximum", "最高品質"),
            Self::HighDesktop => lang.pick(
                "고품질(데스크톱 PC)",
                "High (Desktop)",
                "高品質（デスクトップPC）",
            ),
            Self::HighLaptop => {
                lang.pick("고품질(노트북 PC)", "High (Laptop)", "高品質（ノートPC）")
            }
            Self::StandardDesktop => lang.pick(
                "표준품질(데스크톱 PC)",
                "Standard (Desktop)",
                "標準品質（デスクトップPC）",
            ),
            Self::StandardLaptop => lang.pick(
                "표준품질(노트북 PC)",
                "Standard (Laptop)",
                "標準品質（ノートPC）",
            ),
        }
    }

    pub const fn description(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Maximum => lang.pick(
                "최고 한도의 품질로 영상을 표현합니다. (높은 시스템 사양 필요)",
                "The highest possible graphical settings. Recommended for high-end PCs.",
                "本作で設定できる最高の映像表現が可能になる設定です。（高いスペックの環境が必要）",
            ),
            Self::HighDesktop => lang.pick(
                "권장 사양 데스크톱 PC에서 고품질로 영상을 표현합니다.",
                "Settings optimized for desktop PCs meeting recommended specifications.",
                "推奨環境のデスクトップPCで、快適に美しい映像になる設定です。",
            ),
            Self::HighLaptop => lang.pick(
                "권장 사양 노트북 PC에서 균형 잡힌 고품질로 표현합니다.",
                "Settings optimized for laptop PCs meeting recommended specifications.",
                "推奨環境のノートPCで、快適に美しい映像になる設定です。",
            ),
            Self::StandardDesktop => lang.pick(
                "최소 사양 데스크톱 PC에서 안정적인 성능으로 표현합니다.",
                "Settings ensuring optimal performance on desktop PCs.",
                "動作を保証するデスクトップPC環境でバランスの良い設定です。",
            ),
            Self::StandardLaptop => lang.pick(
                "최소 사양 노트북 PC에서 쾌적하게 동작하도록 최적화합니다.",
                "Settings ensuring balanced performance on laptop PCs.",
                "動作を保証するノートPC環境で快適に動作する設定です。",
            ),
        }
    }

    pub const fn custom_label(lang: UiLanguage) -> &'static str {
        lang.pick("사용자 정의", "Custom", "カスタム")
    }

    pub const fn custom_description(lang: UiLanguage) -> &'static str {
        lang.pick(
            "사용자가 정의한 설정입니다.",
            "Settings have been customized.",
            "プレイヤーによって設定がカスタマイズされています。",
        )
    }

    /// Exact retail `SystemGraphicPreset` Row 2 (`ClientPlatform == 3` Windows DX11) mapping.
    ///
    /// Retail `Addon` mapping per subrow:
    /// - `Maximum` (sub 0): `SSAO=6(GTAO:Quality)`, `Glare=2(Normal)`, `Vignetting=1`,
    ///   `AntiAliasing=3(TSCMAA)`, `Reflection=3(Max)`, `ShadowSoft=2(PCSS)`, `ShadowTex=2(2048p)`,
    ///   `ShadowCascades=2(Best)`, `ShadowLightValidType=1`, `ShadowBgLOD=0`
    /// - `HighDesktop` (sub 1): `SSAO=5(GTAO:Standard)`, `Glare=2`, `Vignetting=1`,
    ///   `AntiAliasing=3(TSCMAA)`, `Reflection=3(Max)`, `ShadowSoft=1(5x5)`, `ShadowTex=2`,
    ///   `ShadowCascades=2`, `ShadowLightValidType=1`, `ShadowBgLOD=0`
    /// - `HighLaptop` (sub 2): `SSAO=5(GTAO:Standard)`, `Glare=2`, `Vignetting=1`,
    ///   `AntiAliasing=1(FXAA)`, `Reflection=0(Off)`, `ShadowSoft=0(1x1)`, `ShadowTex=2`,
    ///   `ShadowCascades=2`, `ShadowLightValidType=1`, `ShadowBgLOD=1(Lo)`
    /// - `StandardDesktop` (sub 3): `SSAO=3(HBAO+:Standard → GTAO Medium)`, `Glare=2`,
    ///   `Vignetting=0`, `AntiAliasing=1(FXAA)`, `Reflection=0(Off)`, `ShadowSoft=0`,
    ///   `ShadowTex=1(1024p)`, `ShadowCascades=1`, `ShadowLightValidType=0`, `ShadowBgLOD=1`
    /// - `StandardLaptop` (sub 4): `SSAO=3(HBAO+:Standard → GTAO Medium)`, `Glare=2`,
    ///   `Vignetting=0`, `AntiAliasing=0(Off)`, `Reflection=0(Off)`, `ShadowSoft=0`,
    ///   `ShadowTex=0(512p)`, `ShadowCascades=0`, `ShadowLightValidType=0`, `ShadowBgLOD=1`
    ///
    /// Note: Mirage Prism does not expose separate toggles for shadow resolution/cascade count,
    /// `HBAO+` vs `GTAO`, or `ShadowLightValidType`; those are approximated via our closest
    /// quality/pass toggles (`HBAO+:Standard` -> `GtaoQuality::Medium`), keeping all 5 distinct.
    fn target_profile(self) -> PresetProfile {
        match self {
            Self::Maximum => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                gtao: true,
                gtao_quality: GtaoQuality::High,
                ssr: SsrQuality::High,
                taa: true,
                fxaa: false,
                bloom: true,
                housing_ssao: true,
                vignette: true,
                lightshafts: true,
                vfx: true,
                sgb_anim: true,
            },
            Self::HighDesktop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::High,
                taa: true,
                fxaa: false,
                bloom: true,
                housing_ssao: true,
                vignette: true,
                lightshafts: true,
                vfx: true,
                sgb_anim: true,
            },
            Self::HighLaptop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: true,
                bloom: true,
                housing_ssao: true,
                vignette: true,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
            Self::StandardDesktop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: true,
                bloom: true,
                housing_ssao: true,
                vignette: false,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
            Self::StandardLaptop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: false,
                bloom: true,
                housing_ssao: true,
                vignette: false,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
        }
    }

    pub fn apply_to_render_options(self, opts: &mut RenderOptions, lock_housing_ssao: bool) {
        let p = self.target_profile();
        opts.enable_point_lights = p.point_lights;
        opts.enable_shadows = p.shadows;
        opts.enable_omni_shadows = p.omni_shadows;
        opts.enable_gtao = p.gtao;
        opts.gtao_quality = p.gtao_quality;
        opts.ssr_quality = p.ssr;
        opts.enable_taa = p.taa;
        opts.enable_fxaa = p.fxaa;
        opts.enable_bloom = p.bloom;
        if !lock_housing_ssao {
            opts.enable_housing_ssao = p.housing_ssao;
        }
        opts.enable_vignette = p.vignette;
        opts.enable_lightshafts = p.lightshafts;
        opts.enable_vfx = p.vfx;
        opts.enable_sgb_anim = p.sgb_anim;
    }

    pub fn apply_to_settings(self, g: &mut GraphicsSettings) {
        let p = self.target_profile();
        g.enable_point_lights = p.point_lights;
        g.enable_shadows = p.shadows;
        g.enable_omni_shadows = p.omni_shadows;
        g.enable_gtao = p.gtao;
        g.gtao_quality = p.gtao_quality;
        g.ssr_quality = p.ssr;
        g.enable_taa = p.taa;
        g.enable_fxaa = p.fxaa;
        g.enable_bloom = p.bloom;
        g.enable_housing_ssao = p.housing_ssao;
        g.enable_vignette = p.vignette;
        g.enable_lightshafts = p.lightshafts;
        g.enable_vfx = p.vfx;
        g.enable_sgb_anim = p.sgb_anim;
    }

    pub fn detect(opts: &RenderOptions) -> Option<Self> {
        Self::ALL.into_iter().find(|&preset| {
            let p = preset.target_profile();
            let gtao_quality_matches = !p.gtao || opts.gtao_quality == p.gtao_quality;
            opts.enable_point_lights == p.point_lights
                && opts.enable_shadows == p.shadows
                && opts.enable_omni_shadows == p.omni_shadows
                && opts.enable_gtao == p.gtao
                && gtao_quality_matches
                && opts.ssr_quality == p.ssr
                && opts.enable_taa == p.taa
                && opts.enable_fxaa == p.fxaa
                && opts.enable_bloom == p.bloom
                && opts.enable_housing_ssao == p.housing_ssao
                && opts.enable_vignette == p.vignette
                && opts.enable_lightshafts == p.lightshafts
                && opts.enable_vfx == p.vfx
                && opts.enable_sgb_anim == p.sgb_anim
        })
    }

    pub fn detect_settings(g: &GraphicsSettings) -> Option<Self> {
        let mut opts = RenderOptions::default();
        g.apply_to_render_options(&mut opts);
        Self::detect(&opts)
    }
}

#[derive(Clone, Copy)]
struct PresetProfile {
    point_lights: bool,
    shadows: bool,
    omni_shadows: bool,
    gtao: bool,
    gtao_quality: GtaoQuality,
    ssr: SsrQuality,
    taa: bool,
    fxaa: bool,
    bloom: bool,
    housing_ssao: bool,
    vignette: bool,
    lightshafts: bool,
    vfx: bool,
    sgb_anim: bool,
}

impl GraphicsSettings {
    pub fn from_render_options(opts: &RenderOptions) -> Self {
        Self {
            show_furniture: opts.show_furniture,
            enable_point_lights: opts.enable_point_lights,
            enable_omni_shadows: opts.enable_omni_shadows,
            enable_shadows: opts.enable_shadows,
            enable_gtao: opts.enable_gtao,
            gtao_quality: opts.gtao_quality,
            ssr_quality: opts.ssr_quality,
            enable_taa: opts.enable_taa,
            enable_fxaa: opts.enable_fxaa,
            enable_bloom: opts.enable_bloom,
            enable_housing_ssao: opts.enable_housing_ssao,
            enable_vignette: opts.enable_vignette,
            enable_vfx: opts.enable_vfx,
            enable_lightshafts: opts.enable_lightshafts,
            enable_sgb_anim: opts.enable_sgb_anim,
            sgb_anim_speed: opts.sgb_anim_speed,
            enable_light_flicker: opts.enable_light_flicker,
            legacy_vfx_hlsl: opts.legacy_vfx_hlsl,
        }
        .sanitized()
    }

    pub fn apply_to_render_options(&self, opts: &mut RenderOptions) {
        let clean = self.sanitized();
        opts.show_furniture = clean.show_furniture;
        opts.enable_point_lights = clean.enable_point_lights;
        opts.enable_omni_shadows = clean.enable_omni_shadows;
        opts.enable_shadows = clean.enable_shadows;
        opts.enable_gtao = clean.enable_gtao;
        opts.gtao_quality = clean.gtao_quality;
        opts.ssr_quality = clean.ssr_quality;
        opts.enable_taa = clean.enable_taa;
        opts.enable_fxaa = clean.enable_fxaa;
        opts.enable_bloom = clean.enable_bloom;
        opts.enable_housing_ssao = clean.enable_housing_ssao;
        opts.enable_vignette = clean.enable_vignette;
        opts.enable_vfx = clean.enable_vfx;
        opts.enable_lightshafts = clean.enable_lightshafts;
        opts.enable_sgb_anim = clean.enable_sgb_anim;
        opts.sgb_anim_speed = clean.sgb_anim_speed;
        opts.enable_light_flicker = clean.enable_light_flicker;
        opts.legacy_vfx_hlsl = clean.legacy_vfx_hlsl;
    }

    fn sanitized(mut self) -> Self {
        self.sgb_anim_speed = if self.sgb_anim_speed.is_finite() {
            self.sgb_anim_speed
                .clamp(MIN_SGB_ANIM_SPEED, MAX_SGB_ANIM_SPEED)
        } else {
            1.0
        };
        if self.gtao_quality == GtaoQuality::Off {
            self.enable_gtao = false;
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceSettings {
    pub verbose_logging: bool,
    pub ui_language: Option<UiLanguage>,
    #[serde(with = "opt_exh_lang_serde")]
    pub game_language: Option<ExhLang>,
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: FurnitureFavorites,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
}

impl Default for InterfaceSettings {
    fn default() -> Self {
        Self {
            verbose_logging: false,
            ui_language: None,
            game_language: None,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: None,
            favorite_stains: Vec::new(),
            favorite_furniture: FurnitureFavorites::default(),
            show_validation_highlights: true,
            auto_attach_wall_mounted: true,
        }
    }
}

impl InterfaceSettings {
    fn sanitized(self) -> Self {
        Self {
            verbose_logging: self.verbose_logging,
            ui_language: self.ui_language,
            game_language: self.game_language.filter(|&lang| lang != ExhLang::None),
            font_size_px: clamp_font_size(self.font_size_px),
            ui_scale_override: self
                .ui_scale_override
                .filter(|s| s.is_finite())
                .map(|s| s.clamp(MIN_UI_SCALE, MAX_UI_SCALE)),
            favorite_stains: sanitize_favorite_stains(self.favorite_stains),
            favorite_furniture: self.favorite_furniture.sanitized(),
            show_validation_highlights: self.show_validation_highlights,
            auto_attach_wall_mounted: self.auto_attach_wall_mounted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub move_speed: f32,
    pub hfov_deg: Option<f32>,
    pub wheel_mode: WheelMode,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            move_speed: Camera::default().move_speed,
            hfov_deg: None,
            wheel_mode: WheelMode::FlySpeed,
        }
    }
}

impl CameraSettings {
    fn sanitized(self) -> Self {
        let default_speed = Camera::default().move_speed;
        let move_speed = if self.move_speed.is_finite() {
            self.move_speed.clamp(MIN_MOVE_SPEED, MAX_MOVE_SPEED)
        } else {
            default_speed
        };
        let hfov_deg = self
            .hfov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(HFOV_MIN_DEG, HFOV_MAX_DEG));
        Self {
            move_speed,
            hfov_deg,
            wheel_mode: self.wheel_mode,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub game_dir: Option<PathBuf>,
    pub extra_game_dirs: Vec<PathBuf>,
    pub onboarding_completed: bool,
    pub display: DisplaySettings,
    pub graphics: GraphicsSettings,
    pub interface: InterfaceSettings,
    pub camera: CameraSettings,
    pub keybinds: KeyBindings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            game_dir: None,
            extra_game_dirs: Vec::new(),
            onboarding_completed: false,
            display: DisplaySettings::default(),
            graphics: GraphicsSettings::default(),
            interface: InterfaceSettings::default(),
            camera: CameraSettings::default(),
            keybinds: KeyBindings::default(),
        }
    }
}

impl AppSettings {
    pub fn sanitized(self) -> Self {
        let primary = self.game_dir.filter(|p| !p.as_os_str().is_empty());
        let mut extra_game_dirs: Vec<PathBuf> = Vec::new();
        for raw in self.extra_game_dirs {
            if raw.as_os_str().is_empty() {
                continue;
            }
            let norm = crate::game_path::normalize_game_dir(&raw);
            if primary
                .as_ref()
                .is_some_and(|p| crate::game_path::paths_same(p, &norm))
            {
                continue;
            }
            if !extra_game_dirs
                .iter()
                .any(|existing| crate::game_path::paths_same(existing, &norm))
            {
                extra_game_dirs.push(norm);
            }
        }
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            game_dir: primary,
            extra_game_dirs,
            onboarding_completed: self.onboarding_completed,
            display: self.display.sanitized(),
            graphics: self.graphics.sanitized(),
            interface: self.interface.sanitized(),
            camera: self.camera.sanitized(),
            keybinds: self.keybinds.sanitized(),
        }
    }

    pub fn resolved_ui_language(&self) -> UiLanguage {
        self.interface
            .ui_language
            .unwrap_or_else(detect_system_ui_language)
    }
}

/// Piecewise-linear Auto scale by viewport height: 1080p = 1.0 (desktop standard), 1440p = 1.5
/// (QHD overlay text legibility, esp. Hangul), 2160p = 2.0; clamped to `1.0..=2.0`.
fn auto_scale_for_height(h: f32) -> f32 {
    const ANCHORS: [(f32, f32); 3] = [(1080.0, 1.0), (1440.0, 1.5), (2160.0, 2.0)];
    if h <= ANCHORS[0].0 {
        return ANCHORS[0].1;
    }
    for pair in ANCHORS.windows(2) {
        let ((h0, s0), (h1, s1)) = (pair[0], pair[1]);
        if h <= h1 {
            return s0 + (s1 - s0) * (h - h0) / (h1 - h0);
        }
    }
    ANCHORS[ANCHORS.len() - 1].1
}
/// Computes the effective egui pixels-per-point scale without double-multiplying OS DPI.
///
/// - When `user_override` is `Some`, it is treated as an explicit absolute UI scale clamped to
///   `0.75..=2.5`.
/// - When `user_override` is `None` (Auto), follows viewport height through the anchors
///   1080p = 100%, 1440p = 150%, 2160p = 200% (see [`auto_scale_for_height`]), bounded by
///   width (`w / 1160`) so narrow viewports stay usable, and
///   floored by `os_dpi_scale` so Windows display scaling is respected without stacking.
pub fn compute_effective_ppp(
    physical_w: u32,
    physical_h: u32,
    os_dpi_scale: f32,
    user_override: Option<f32>,
) -> f32 {
    let os_dpi = if os_dpi_scale.is_finite() {
        os_dpi_scale.clamp(MIN_OS_DPI_SCALE, MAX_OS_DPI_SCALE)
    } else {
        1.0
    };
    if let Some(explicit) = user_override.filter(|s| s.is_finite()) {
        return explicit.clamp(MIN_UI_SCALE, MAX_UI_SCALE);
    }
    let w = physical_w.max(640) as f32;
    let h = physical_h.max(480) as f32;
    let res_auto = auto_scale_for_height(h);
    let max_for_w = (w / 1160.0).max(1.0);
    res_auto
        .min(max_for_w)
        .max(os_dpi)
        .clamp(MIN_UI_SCALE, MAX_UI_SCALE)
}

pub fn resolve_settings_path(presets_root: &Path) -> PathBuf {
    if presets_root.file_name().and_then(|n| n.to_str()) == Some("presets")
        && let Some(parent) = presets_root.parent()
    {
        return parent.join(SETTINGS_FILE);
    }
    presets_root.join(SETTINGS_FILE)
}

struct LoadedSettings {
    settings: AppSettings,
    migration_backup: Option<(PathBuf, Vec<u8>)>,
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

fn decode_settings(bytes: &[u8]) -> Result<(AppSettings, bool)> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
    let object = value
        .as_object()
        .context("Settings must be a JSON object")?;
    let version = match object.get("schema_version") {
        Some(version) => version
            .as_u64()
            .context("Invalid settings schema_version")?,
        None => 1,
    };
    match version {
        1 => {
            if let Some(favorites) = value.pointer_mut("/interface/favorite_furniture") {
                let ids: Vec<u16> = serde_json::from_value(favorites.take())?;
                *favorites = serde_json::to_value(FurnitureFavorites::from_legacy(ids))?;
            }
        }
        v if v == u64::from(SETTINGS_SCHEMA_VERSION) => {}
        _ => bail!("Unsupported settings schema version {version}"),
    }
    let settings: AppSettings = serde_json::from_value(value)?;
    Ok((settings.sanitized(), version == 1))
}

fn read_settings(presets_root: &Path) -> Result<LoadedSettings> {
    let target = resolve_settings_path(presets_root);
    if let Some(bytes) = read_optional(&target)? {
        let (settings, migrating) =
            decode_settings(&bytes).with_context(|| format!("Decoding {}", target.display()))?;
        return Ok(LoadedSettings {
            settings,
            migration_backup: migrating.then_some((target, bytes)),
        });
    }
    let mut settings = AppSettings::default();
    let legacy_path = prefs_path(presets_root);
    let Some(bytes) = read_optional(&legacy_path)? else {
        return Ok(LoadedSettings {
            settings,
            migration_backup: None,
        });
    };
    let legacy = serde_json::from_slice::<UiPreferences>(&bytes)
        .with_context(|| format!("Decoding {}", legacy_path.display()))?
        .sanitized();
    settings.interface.font_size_px = legacy.font_size_px;
    settings.interface.favorite_stains = legacy.favorite_stains;
    settings.interface.favorite_furniture =
        FurnitureFavorites::from_legacy(legacy.favorite_furniture);
    Ok(LoadedSettings {
        settings,
        migration_backup: Some((legacy_path, bytes)),
    })
}

pub struct StartupSettings {
    pub settings: AppSettings,
    /// Only a successfully decoded legacy source needs a write without a user edit.
    pub migration_pending: bool,
}

pub fn load_or_migrate_settings(presets_root: &Path) -> StartupSettings {
    match read_settings(presets_root) {
        Ok(loaded) => StartupSettings {
            settings: loaded.settings,
            migration_pending: loaded.migration_backup.is_some(),
        },
        Err(error) => {
            tracing::warn!(target: "mirage_prism::startup", operation = "settings_read", error_kind = crate::logging::error_kind(&error), "Settings unavailable; using defaults");
            StartupSettings {
                settings: AppSettings::default(),
                migration_pending: false,
            }
        }
    }
}

fn write_synced_temp(target: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let seq = SETTINGS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_added_extension(format!("tmp.{}.{seq}", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("Staging {}", target.display()));
    }
    Ok(tmp)
}

fn preserve_original(source: &Path, bytes: &[u8]) -> Result<()> {
    // Serialize cooperating migrations before checking or publishing their first backup.
    let mut original = File::open(source)?;
    original
        .try_lock()
        .with_context(|| format!("Locking {}", source.display()))?;
    let mut current = Vec::new();
    original.read_to_end(&mut current)?;
    if current != bytes {
        bail!("Settings changed during migration: {}", source.display());
    }
    let backup = source.with_extension("json.bak");
    if let Some(previous) = read_optional(&backup)? {
        if previous != bytes {
            bail!("Existing settings backup differs from {}", source.display());
        }
        return Ok(());
    }
    let tmp = write_synced_temp(&backup, bytes)?;
    if let Err(error) = fs::rename(&tmp, &backup) {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("Publishing {}", backup.display()));
    }
    Ok(())
}

/// Recheck the source before writing so an unknown version, corrupted file, or
/// failed read cannot be replaced by in-memory defaults on shutdown.
pub fn save_settings(presets_root: &Path, settings: &AppSettings) -> Result<()> {
    let loaded = read_settings(presets_root)?;
    let json = serde_json::to_vec_pretty(&settings.clone().sanitized())?;
    let target = resolve_settings_path(presets_root);
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = write_synced_temp(&target, &json)?;
    let replaced = (|| -> Result<()> {
        if let Some((source, bytes)) = loaded.migration_backup {
            preserve_original(&source, &bytes)?;
        }
        fs::rename(&tmp, &target)?;
        Ok(())
    })();
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced.with_context(|| format!("Saving {}", target.display()))
}
