//! Pure `egui` editor workspace, panels, drawers, theme and ViewModels.
//!
//! Zero Win32, Direct3D 11, `ffxiv-renderer`, or `debug-compare` dependencies.

use crate as ui;
use ffxiv_assets as assets;
use ffxiv_scene as scene;
use mirage_housing::{catalog, game_path, housing_scene, i18n, keybinds, model, settings};

pub mod editor;
pub mod icon_atlas;
pub mod input;
pub mod onboarding;
pub mod panels;

#[cfg(test)]
use mirage_housing::housing_assets;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use egui::{
    Color32, Context as EguiContext, CursorIcon, FontData, FontDefinitions, FontFamily, Rect,
    Stroke,
};

use self::editor::EditorUiCommand;
use self::panels::{RenderDrawerArgs, draw_render_drawer};
use crate::i18n::UiLanguage;
use crate::scene::camera::Camera;
use crate::scene::render_types::RenderOptions;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowCommand {
    ToggleBorderlessFullscreen,
    SetBorderlessFullscreen(bool),
    SetWindowedResolution(u32, u32),
    FitWindowedAspect(f32),
}

#[derive(Clone, Debug, Default)]
pub struct UiPlatformSync {
    pub ime: Option<egui::output::IMEOutput>,
    pub copy_text: Option<String>,
    pub cursor_icon: CursorIcon,
}

/// Snapshot at the actual settings or scene widget. Comparison tools can update the same
/// camera/options during this UI pass without authoring a preference or preset.
#[derive(Clone, Copy, PartialEq)]
pub struct RenderControlState {
    pub options: RenderOptions,
    pub hfov: Option<f32>,
    pub raw_hfov_deg: f32,
    pub move_speed: f32,
}

impl RenderControlState {
    pub fn capture(camera: &Camera, options: RenderOptions) -> Self {
        Self {
            options,
            hfov: (!camera.is_retail_default_fov()).then(|| camera.hfov_deg()),
            raw_hfov_deg: camera.hfov_deg(),
            move_speed: camera.move_speed,
        }
    }

    pub fn finish(self, camera: &Camera, options: RenderOptions, edits: &mut Vec<(Self, Self)>) {
        let after = Self::capture(camera, options);
        if after != self {
            edits.push((self, after));
        }
    }
}

pub fn draw_render_drawer_with_edits(
    ui: &mut egui::Ui,
    args: &mut RenderDrawerArgs<'_>,
    camera: &Camera,
    edits: &mut Vec<(RenderControlState, RenderControlState)>,
) {
    let before = RenderControlState::capture(camera, *args.options);
    draw_render_drawer(ui, args);
    before.finish(camera, *args.options, edits);
}

pub struct UiActions {
    pub render_edits: Vec<(RenderControlState, RenderControlState)>,
    pub window_cmd: Option<WindowCommand>,
    pub platform: UiPlatformSync,
    pub editor_commands: Vec<EditorUiCommand>,
    pub viewport_rect: Rect,
}

impl Default for UiActions {
    fn default() -> Self {
        Self {
            render_edits: Vec::new(),
            window_cmd: None,
            platform: UiPlatformSync::default(),
            editor_commands: Vec::new(),
            viewport_rect: Rect::NOTHING,
        }
    }
}

// Use Windows UI-metric faces (`Yu Gothic UI Regular` at TTC index 1, `Meiryo UI` at TTC
// index 2) so Japanese glyphs share Malgun Gothic's ~1.08em ascender and don't float upward.
const WINDOWS_JP_FALLBACK_FONTS: [(&str, u32); 4] = [
    ("YuGothM.ttc", 1),
    ("meiryo.ttc", 2),
    ("YuGothR.ttc", 1),
    ("msgothic.ttc", 0),
];
const MAX_CUSTOM_FONTS: usize = 4;
const MAX_CUSTOM_FONT_BYTES: u64 = 40 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiFontStatus {
    pub has_korean_system_font: bool,
    pub has_japanese_system_font: bool,
    pub custom_font_count: usize,
}

impl UiFontStatus {
    pub fn missing_for_language(self, lang: UiLanguage) -> bool {
        if self.custom_font_count > 0 {
            return false;
        }
        match lang {
            UiLanguage::Ko => !self.has_korean_system_font,
            UiLanguage::Ja => !self.has_japanese_system_font,
            UiLanguage::En | UiLanguage::External(_) => false,
        }
    }
}

pub(crate) struct CachedSystemFonts {
    pub malgun: Option<Arc<FontData>>,
    pub jp_ui: Option<Arc<FontData>>,
    pub seguisym: Option<Arc<FontData>>,
    pub custom: Vec<(String, Arc<FontData>)>,
}

impl CachedSystemFonts {
    pub(crate) fn status(&self) -> UiFontStatus {
        UiFontStatus {
            has_korean_system_font: self.malgun.is_some(),
            has_japanese_system_font: self.jp_ui.is_some(),
            custom_font_count: self.custom.len(),
        }
    }
}

static CUSTOM_FONTS_DIR: OnceLock<PathBuf> = OnceLock::new();
static SYSTEM_FONTS_CACHE: OnceLock<CachedSystemFonts> = OnceLock::new();

pub fn set_custom_fonts_dir(dir: PathBuf) {
    let _ = CUSTOM_FONTS_DIR.set(dir);
}

pub fn custom_fonts_dir() -> PathBuf {
    if let Some(dir) = CUSTOM_FONTS_DIR.get() {
        return dir.clone();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        return dir.join("data").join("fonts");
    }
    PathBuf::from("data").join("fonts")
}

fn push_unique_dir(out: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dir.as_os_str().is_empty() && !out.iter().any(|p| p == &dir) {
        out.push(dir);
    }
}

fn default_system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(win_dir) = std::env::var_os("WINDIR").filter(|v| !v.is_empty()) {
        push_unique_dir(&mut dirs, PathBuf::from(win_dir).join("Fonts"));
    }
    push_unique_dir(&mut dirs, PathBuf::from(r"C:\Windows\Fonts"));
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        push_unique_dir(
            &mut dirs,
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    dirs
}

fn default_custom_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    push_unique_dir(&mut dirs, custom_fonts_dir());
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        push_unique_dir(&mut dirs, dir.join("fonts"));
    }
    dirs
}

fn read_system_font_face(
    system_dirs: &[PathBuf],
    file_name: &str,
    index: u32,
) -> Option<Arc<FontData>> {
    for dir in system_dirs {
        let path = dir.join(file_name);
        if let Ok(bytes) = std::fs::read(&path) {
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            return Some(Arc::new(data));
        }
    }
    None
}

fn is_supported_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
        })
}

pub(crate) fn discover_fonts_from_dirs(
    system_dirs: &[PathBuf],
    custom_dirs: &[PathBuf],
) -> CachedSystemFonts {
    let malgun = read_system_font_face(system_dirs, "malgun.ttf", 0);
    let jp_ui = WINDOWS_JP_FALLBACK_FONTS
        .iter()
        .find_map(|&(file, index)| read_system_font_face(system_dirs, file, index));
    let seguisym = read_system_font_face(system_dirs, "seguisym.ttf", 0);

    let mut custom = Vec::new();
    for dir in custom_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|item| item.path()))
            .filter(|p| p.is_file() && is_supported_font_file(p))
            .collect();
        paths.sort();
        for path in paths {
            if custom.len() >= MAX_CUSTOM_FONTS {
                break;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() == 0 || meta.len() > MAX_CUSTOM_FONT_BYTES {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                let id = format!("custom_{}", custom.len());
                custom.push((id, Arc::new(FontData::from_owned(bytes))));
            }
        }
    }

    CachedSystemFonts {
        malgun,
        jp_ui,
        seguisym,
        custom,
    }
}

fn cached_system_fonts() -> &'static CachedSystemFonts {
    SYSTEM_FONTS_CACHE.get_or_init(|| {
        discover_fonts_from_dirs(&default_system_font_dirs(), &default_custom_font_dirs())
    })
}

pub fn ui_font_status() -> UiFontStatus {
    cached_system_fonts().status()
}

fn insert_priority_font(
    fonts: &mut FontDefinitions,
    next_idx: &mut usize,
    name: &str,
    data: Arc<FontData>,
) {
    fonts.font_data.insert(name.to_owned(), data);
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(*next_idx, name.to_owned());
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        // Keep the primary UI font (`malgun.ttf` / `YuGothM.ttc[1]`) first so numeric readouts
        // stay typographically unified; both faces already have tabular (`0`-`9` equal-width) digits.
        list.insert(*next_idx, name.to_owned());
    }
    *next_idx += 1;
}

pub fn build_ui_font_definitions_for_lang(ui_lang: UiLanguage) -> FontDefinitions {
    // Prioritize `jp_ui` when Japanese UI is active so JP kanji/kana/Latin stay on one face;
    // otherwise load `malgun` first for crisp Korean/Latin, followed by `jp_ui`, `seguisym`,
    // and any user-provided fallback fonts from `fonts/`.
    let cached = cached_system_fonts();
    let mut fonts = FontDefinitions::default();
    let mut next_idx = 0usize;
    let push_malgun = |fonts: &mut FontDefinitions, next_idx: &mut usize| {
        if let Some(data) = &cached.malgun {
            insert_priority_font(fonts, next_idx, "malgun", Arc::clone(data));
        }
    };
    let push_jp_ui = |fonts: &mut FontDefinitions, next_idx: &mut usize| {
        if let Some(data) = &cached.jp_ui {
            insert_priority_font(fonts, next_idx, "jp_ui", Arc::clone(data));
        }
    };
    if ui_lang == UiLanguage::Ja {
        push_jp_ui(&mut fonts, &mut next_idx);
        push_malgun(&mut fonts, &mut next_idx);
    } else {
        push_malgun(&mut fonts, &mut next_idx);
        push_jp_ui(&mut fonts, &mut next_idx);
    }
    if let Some(data) = &cached.seguisym {
        insert_priority_font(&mut fonts, &mut next_idx, "seguisym", Arc::clone(data));
    }
    for (name, data) in &cached.custom {
        insert_priority_font(&mut fonts, &mut next_idx, name, Arc::clone(data));
    }
    fonts
}

pub fn build_ui_font_definitions() -> FontDefinitions {
    build_ui_font_definitions_for_lang(UiLanguage::Ko)
}

pub fn configure_fonts_for_lang(ctx: &EguiContext, ui_lang: UiLanguage) {
    ctx.set_fonts(build_ui_font_definitions_for_lang(ui_lang));
}

pub fn ensure_editor_visuals(ctx: &EguiContext) {
    let applied = ctx
        .data(|d| d.get_temp::<bool>(egui::Id::new("mp_visuals_applied")))
        .unwrap_or(false);
    if !applied {
        apply_editor_visuals(ctx);
    }
}

pub fn apply_editor_visuals(ctx: &EguiContext) {
    use editor::theme;

    let ctrl_cr = egui::CornerRadius::same(theme::radius::CTRL);
    let card_cr = egui::CornerRadius::same(theme::radius::CARD);
    let mut visuals = egui::Visuals::dark();
    // Popups / tooltips sit on top of busy panels; keep them nearly opaque so underlying text
    // does not bleed through list rows.
    visuals.window_fill = theme::GLASS_POPUP_BG;
    visuals.panel_fill = theme::GLASS_HUD_BG;
    visuals.faint_bg_color = theme::GLASS_SECTION_BG;
    visuals.extreme_bg_color = theme::GLASS_INPUT_BG;
    visuals.window_stroke = Stroke::new(1.0, theme::GLASS_BORDER);
    visuals.window_corner_radius = card_cr;
    visuals.menu_corner_radius = card_cr;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    // egui also uses this color to tint disabled controls. A transparent tint suppresses
    // their paint altogether, including the Ward entrance and single-room outdoor button.
    visuals.widgets.noninteractive.weak_bg_fill = theme::GLASS_FILL_SUBTLE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme::GLASS_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, theme::GLASS_TEXT);

    visuals.widgets.inactive.bg_fill = theme::GLASS_BTN_BG;
    // Buttons (weak_bg_fill) are borderless fills; bg_fill stays opaque for checkbox / slider
    // wells so they remain visible without an outline.
    visuals.widgets.inactive.weak_bg_fill = theme::GLASS_FILL_SUBTLE;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, theme::GLASS_TEXT);

    visuals.widgets.hovered.bg_fill = theme::GLASS_BTN_HOVER;
    visuals.widgets.hovered.weak_bg_fill = theme::GLASS_FILL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, Color32::WHITE);

    visuals.widgets.active.bg_fill = theme::GLASS_BTN_ACTIVE;
    visuals.widgets.active.weak_bg_fill = theme::GLASS_FILL_PRESSED;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);

    visuals.widgets.open.bg_fill = theme::GLASS_BTN_ACTIVE;
    visuals.widgets.open.weak_bg_fill = theme::GLASS_FILL_PRESSED;
    visuals.widgets.open.bg_stroke = Stroke::NONE;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    // No hover/press growth: an expanded frame gets clipped at card edges (e.g. focused search
    // fields lose their left edge).
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.corner_radius = ctrl_cr;
        w.expansion = 0.0;
    }

    visuals.selection.bg_fill = theme::GLASS_ACCENT_TINT;
    visuals.selection.stroke = Stroke::new(1.0, theme::GLASS_ACCENT_TEXT);

    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.scroll = theme::solid_scroll_style();
    });
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("mp_visuals_applied"), true));
}
