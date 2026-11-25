use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::assets::exd_fast::ExhLang;
use crate::i18n::{UiLanguage, detect_system_ui_language};
use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::ui::editor::ui_prefs::{
    load_ui_prefs, sanitize_favorite_furniture, sanitize_favorite_stains,
};
use crate::ui::editor::{DEFAULT_FONT_SIZE_PX, clamp_font_size};

pub const SETTINGS_SCHEMA_VERSION: u32 = 1;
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
    pub ui_language: Option<UiLanguage>,
    #[serde(with = "opt_exh_lang_serde")]
    pub game_language: Option<ExhLang>,
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: Vec<u16>,
    pub show_validation_highlights: bool,
    pub strict_vanilla_validation: bool,
    pub auto_attach_wall_mounted: bool,
}

impl Default for InterfaceSettings {
    fn default() -> Self {
        Self {
            ui_language: None,
            game_language: None,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: None,
            favorite_stains: Vec::new(),
            favorite_furniture: Vec::new(),
            show_validation_highlights: true,
            strict_vanilla_validation: false,
            auto_attach_wall_mounted: true,
        }
    }
}

impl InterfaceSettings {
    fn sanitized(self) -> Self {
        Self {
            ui_language: self.ui_language,
            game_language: self.game_language.filter(|&lang| lang != ExhLang::None),
            font_size_px: clamp_font_size(self.font_size_px),
            ui_scale_override: self
                .ui_scale_override
                .filter(|s| s.is_finite())
                .map(|s| s.clamp(MIN_UI_SCALE, MAX_UI_SCALE)),
            favorite_stains: sanitize_favorite_stains(self.favorite_stains),
            favorite_furniture: sanitize_favorite_furniture(self.favorite_furniture),
            show_validation_highlights: self.show_validation_highlights,
            strict_vanilla_validation: self.strict_vanilla_validation,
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
    pub display: DisplaySettings,
    pub graphics: GraphicsSettings,
    pub interface: InterfaceSettings,
    pub camera: CameraSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            display: DisplaySettings::default(),
            graphics: GraphicsSettings::default(),
            interface: InterfaceSettings::default(),
            camera: CameraSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn sanitized(self) -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            display: self.display.sanitized(),
            graphics: self.graphics.sanitized(),
            interface: self.interface.sanitized(),
            camera: self.camera.sanitized(),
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

pub fn load_or_migrate_settings(presets_root: &Path) -> AppSettings {
    let path = resolve_settings_path(presets_root);
    if let Ok(text) = fs::read_to_string(&path) {
        return serde_json::from_str::<AppSettings>(&text)
            .map(AppSettings::sanitized)
            .unwrap_or_default();
    }
    if let Some(legacy) = load_ui_prefs(presets_root) {
        let mut migrated = AppSettings::default();
        migrated.interface.font_size_px = legacy.font_size_px;
        migrated.interface.ui_scale_override = None;
        migrated.interface.favorite_stains = legacy.favorite_stains;
        migrated.interface.favorite_furniture = legacy.favorite_furniture;
        return migrated.sanitized();
    }
    AppSettings::default()
}

pub fn save_settings(presets_root: &Path, settings: &AppSettings) {
    let sanitized = settings.clone().sanitized();
    let Ok(json) = serde_json::to_string_pretty(&sanitized) else {
        return;
    };
    let target = resolve_settings_path(presets_root);
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let pid = std::process::id();
    let seq = SETTINGS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{SETTINGS_FILE}.tmp.{pid}.{seq}"));
    let written = File::create(&tmp).and_then(|mut f| {
        f.write_all(json.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}
