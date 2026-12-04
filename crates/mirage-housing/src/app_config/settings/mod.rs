mod graphics;
mod io;

pub use graphics::{GraphicsPreset, GraphicsSettings};
pub use io::{StartupSettings, load_or_migrate_settings, resolve_settings_path, save_settings};

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::assets::exd_fast::ExhLang;
use crate::i18n::{UiLanguage, detect_system_ui_language};
use crate::keybinds::KeyBindings;
use crate::scene::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG, MOVE_SPEED_MAX, MOVE_SPEED_MIN};
use crate::ui_prefs::{
    DEFAULT_FONT_SIZE_PX, FurnitureFavorites, clamp_font_size, sanitize_favorite_stains,
};

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;
pub const SETTINGS_FILE: &str = "settings.json";
pub const DEFAULT_PANEL_OPACITY: f32 = 0.88;
pub const MIN_PANEL_OPACITY: f32 = 0.65;
pub const MAX_PANEL_OPACITY: f32 = 1.00;

pub fn clamp_panel_opacity(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(MIN_PANEL_OPACITY, MAX_PANEL_OPACITY)
    } else {
        DEFAULT_PANEL_OPACITY
    }
}

pub const MIN_LOOK_SENSITIVITY: f32 = 0.25;
pub const MAX_LOOK_SENSITIVITY: f32 = 3.0;
pub const DEFAULT_LOOK_SENSITIVITY: f32 = 1.0;

pub fn clamp_look_sensitivity(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(MIN_LOOK_SENSITIVITY, MAX_LOOK_SENSITIVITY)
    } else {
        DEFAULT_LOOK_SENSITIVITY
    }
}

/// How mouse-look and orbit drags turn into camera rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookFeel {
    /// Multiplier on the base rotation speed (1.0 = original feel).
    pub sensitivity: f32,
    /// Moving the mouse up looks down (flight-sim style).
    pub invert_y: bool,
}

impl Default for LookFeel {
    fn default() -> Self {
        Self {
            sensitivity: DEFAULT_LOOK_SENSITIVITY,
            invert_y: false,
        }
    }
}

impl LookFeel {
    /// Scales a raw mouse delta (pixels) into the delta passed to
    /// `Camera::rotate`.
    pub fn apply(self, dx: f32, dy: f32) -> (f32, f32) {
        let k = clamp_look_sensitivity(self.sensitivity);
        let dy = if self.invert_y { -dy } else { dy };
        (dx * k, dy * k)
    }
}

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
    pub limit_idle_fps: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            mode: DisplayModeSetting::BorderlessWindowed,
            windowed_width: DEFAULT_WINDOWED_WIDTH,
            windowed_height: DEFAULT_WINDOWED_HEIGHT,
            max_fps: 0,
            limit_inactive_fps: true,
            limit_idle_fps: true,
        }
    }
}

impl DisplaySettings {
    pub fn sanitized(self) -> Self {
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
            limit_idle_fps: self.limit_idle_fps,
        }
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceSettings {
    pub verbose_logging: bool,
    pub ui_language: Option<UiLanguage>,
    #[serde(with = "opt_exh_lang_serde")]
    pub game_language: Option<ExhLang>,
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    pub panel_opacity: f32,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: FurnitureFavorites,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
    /// The first-run "getting around" card was closed.
    pub controls_hint_dismissed: bool,
}

impl Default for InterfaceSettings {
    fn default() -> Self {
        Self {
            verbose_logging: false,
            ui_language: None,
            game_language: None,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: None,
            panel_opacity: DEFAULT_PANEL_OPACITY,
            favorite_stains: Vec::new(),
            favorite_furniture: FurnitureFavorites::default(),
            show_validation_highlights: true,
            auto_attach_wall_mounted: true,
            controls_hint_dismissed: false,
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
            panel_opacity: clamp_panel_opacity(self.panel_opacity),
            favorite_stains: sanitize_favorite_stains(self.favorite_stains),
            favorite_furniture: self.favorite_furniture.sanitized(),
            show_validation_highlights: self.show_validation_highlights,
            auto_attach_wall_mounted: self.auto_attach_wall_mounted,
            controls_hint_dismissed: self.controls_hint_dismissed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub move_speed: f32,
    pub hfov_deg: Option<f32>,
    pub wheel_mode: WheelMode,
    pub look_sensitivity: f32,
    pub invert_look_y: bool,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            move_speed: Camera::default().move_speed,
            hfov_deg: None,
            wheel_mode: WheelMode::FlySpeed,
            look_sensitivity: DEFAULT_LOOK_SENSITIVITY,
            invert_look_y: false,
        }
    }
}

impl CameraSettings {
    pub fn look_feel(&self) -> LookFeel {
        LookFeel {
            sensitivity: clamp_look_sensitivity(self.look_sensitivity),
            invert_y: self.invert_look_y,
        }
    }

    pub fn set_look_feel(&mut self, look: LookFeel) {
        self.look_sensitivity = clamp_look_sensitivity(look.sensitivity);
        self.invert_look_y = look.invert_y;
    }

    fn sanitized(self) -> Self {
        let default_speed = Camera::default().move_speed;
        let move_speed = if self.move_speed.is_finite() {
            self.move_speed.clamp(MOVE_SPEED_MIN, MOVE_SPEED_MAX)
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
            look_sensitivity: clamp_look_sensitivity(self.look_sensitivity),
            invert_look_y: self.invert_look_y,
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
    /// Defaults used by "Reset Defaults": every preference returns to its
    /// default, but the game install paths, the onboarding flag, and the
    /// user's favorites survive so a reset never sends the user back through
    /// first-run setup or drops their curated lists.
    pub fn defaults_preserving_user_data(&self) -> Self {
        let mut defaults = Self {
            game_dir: self.game_dir.clone(),
            extra_game_dirs: self.extra_game_dirs.clone(),
            onboarding_completed: self.onboarding_completed,
            ..Self::default()
        };
        defaults.interface.favorite_stains = self.interface.favorite_stains.clone();
        defaults.interface.favorite_furniture = self.interface.favorite_furniture.clone();
        defaults.interface.controls_hint_dismissed = self.interface.controls_hint_dismissed;
        defaults
    }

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
