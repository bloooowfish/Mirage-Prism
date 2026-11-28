pub mod catalog_drawer;
pub mod designs_drawer;
pub mod dye_picker;
pub mod exterior_fixtures;
pub mod fixtures_drawer;
pub(crate) mod floating_hud;
mod gizmo_overlay;
pub mod icons;
pub mod inspector_panel;
pub mod options_modal;
pub mod outliner_drawer;
pub mod presets_drawer;
pub mod theme;
pub mod top_bar;
pub mod ui_prefs;
pub mod validation_text;

pub use self::gizmo_overlay::GizmoOverlayState;

use std::collections::HashMap;

use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Stroke, TextStyle, TextureId, Vec2,
};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::EditorSession;
use crate::editor::designs::DesignSummary;
use crate::editor::document::{PlacedObject, PresetId, Transform3D};
use crate::editor::repo::{PresetRepository, PresetSort, TrashEntry};
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings};
use crate::editor::validation::ValidationReport;
use crate::i18n::{UiLanguage, detect_system_ui_language};
use crate::scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, GroupId, HouseSize,
    HousingDistrict, ObjectId, WardPlotMeta, ZoneScope,
};
use crate::settings::WheelMode;
use crate::ui::icon_atlas::IconAtlasCache;
use crate::window::arbitration::{EditTool, GhostState, WorkspaceMode};

const fn premul_u8(c: u8, a: u8) -> u8 {
    ((c as u16 * a as u16 + 127) / 255) as u8
}

pub(crate) const fn rgba_glass(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(premul_u8(r, a), premul_u8(g, a), premul_u8(b, a), a)
}

pub(crate) use self::theme::{
    GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER, GLASS_BTN_BG, GLASS_BTN_HOVER, GLASS_BTN_STROKE,
    GLASS_DANGER, GLASS_MUTED, GLASS_OK, GLASS_PLACEHOLDER, GLASS_TEXT,
};

pub const DEFAULT_FONT_SIZE_PX: f32 = 14.0;
pub const MIN_FONT_SIZE_PX: f32 = 11.0;
pub const MAX_FONT_SIZE_PX: f32 = 20.0;
pub const PANEL_FONT_SCALE: f32 = 0.86;
pub const FONT_SIZE_PRESETS: [f32; 4] = [12.0, 14.0, 16.0, 18.0];
pub const DEFAULT_UI_SCALE_OVERRIDE: Option<f32> = None;
// `options_modal.rs` replaces the `None` label with the localized `Auto` label at render time;
// keep `(None, "자동")` intact for existing UI VM tests.
pub const UI_SCALE_PRESETS: [(Option<f32>, &str); 6] = [
    (None, "자동"),
    (Some(1.0), "100%"),
    (Some(1.25), "125%"),
    (Some(1.5), "150%"),
    (Some(1.75), "175%"),
    (Some(2.0), "200%"),
];

pub fn clamp_font_size(px: f32) -> f32 {
    if px.is_finite() {
        px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX)
    } else {
        DEFAULT_FONT_SIZE_PX
    }
}

pub fn panel_font_size_px(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * PANEL_FONT_SCALE)
        .round()
        .clamp(10.5, MAX_FONT_SIZE_PX)
}

pub fn small_font_size(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * 0.84).round().max(9.5)
}

pub fn top_bar_height(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * 2.3 + 6.0).max(36.0)
}

pub fn apply_font_size_to_style(style: &mut egui::Style, font_size_px: f32) {
    let px = clamp_font_size(font_size_px);
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(px));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::monospace((px - 1.0).max(10.0)),
    );
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(small_font_size(px)));
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::proportional((px * 1.25).round()),
    );
    style.spacing.icon_width = px.round().clamp(12.0, 20.0);
    style.spacing.icon_width_inner = (px * 0.55).round().clamp(6.0, 12.0);
}

pub fn apply_panel_compact_style(style: &mut egui::Style, font_size_px: f32) {
    let px = panel_font_size_px(font_size_px);
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace((px - 1.0).max(9.5)));
    style.text_styles.insert(
        TextStyle::Small,
        FontId::proportional((px * 0.86).round().max(11.0)),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::proportional((px * 1.18).round()),
    );
    style.spacing.item_spacing = Vec2::new(6.0, 3.0);
    style.spacing.button_padding = Vec2::new(5.0, 2.0);
    style.spacing.interact_size = Vec2::new(34.0, (px + 6.0).round().clamp(18.0, 24.0));
    style.spacing.slider_rail_height = 6.0;
    style.spacing.icon_width = px.round().clamp(11.0, 17.0);
    style.spacing.icon_width_inner = (px * 0.54).round().clamp(6.0, 10.0);
    style.spacing.icon_spacing = 4.0;
    style.spacing.indent = 12.0;
}

pub fn apply_font_size_to_context(ctx: &egui::Context, font_size_px: f32) {
    let clamped = clamp_font_size(font_size_px);
    let prev = ctx.data(|d| d.get_temp::<f32>(egui::Id::new("mp_applied_font_px")));
    if prev.is_some_and(|p| (p - clamped).abs() <= 1e-4) {
        return;
    }
    ctx.style_mut(|style| apply_font_size_to_style(style, clamped));
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("mp_applied_font_px"), clamped));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LeftDrawerTab {
    Presets,
    #[default]
    Catalog,
    Outliner,
    Fixtures,
    RenderCam,
    DebugCompare,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BottomDockTab {
    #[default]
    Catalog,
    Designs,
    Fixtures,
    Presets,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RightDockTab {
    #[default]
    Scene,
    Atmosphere,
    DebugCompare,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlinerFilter {
    #[default]
    All,
    Hidden,
    Locked,
    Issues,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlinerSort {
    #[default]
    PlacementOrder,
    Kind,
    Category,
    HeightDesc,
    HeightAsc,
}

impl OutlinerSort {
    pub const ALL: [Self; 5] = [
        Self::PlacementOrder,
        Self::Kind,
        Self::Category,
        Self::HeightDesc,
        Self::HeightAsc,
    ];

    pub const fn label_for(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::PlacementOrder => lang.pick("배치순", "Placed", "配置順"),
            Self::Kind => lang.pick("종류순", "Kind", "種類順"),
            Self::Category => lang.pick("카테고리순", "Category", "カテゴリ順"),
            Self::HeightDesc => lang.pick("높은순", "High-Low", "高い順"),
            Self::HeightAsc => lang.pick("낮은순", "Low-High", "低い順"),
        }
    }

    #[cfg(test)]
    pub const fn label(self) -> &'static str {
        self.label_for(UiLanguage::Ko)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionsTab {
    #[default]
    Display,
    Graphics,
    Interface,
    CameraControls,
}

impl OptionsTab {
    pub const ALL: [Self; 4] = [
        Self::Display,
        Self::Graphics,
        Self::Interface,
        Self::CameraControls,
    ];

    pub const fn label_for(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Display => lang.pick("화면 설정", "Display", "画面設定"),
            Self::Graphics => lang.pick("그래픽 설정", "Graphics", "グラフィック設定"),
            Self::Interface => lang.pick("인터페이스", "Interface", "インターフェース"),
            Self::CameraControls => lang.pick("카메라 · 조작", "Controls", "カメラ・操作"),
        }
    }

    #[cfg(test)]
    pub const fn label(self) -> &'static str {
        self.label_for(UiLanguage::Ko)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DyeFavMenuState {
    pub popup_salt: String,
    pub stain_id: u8,
    pub pos: Pos2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogFavMenuState {
    pub scope: ZoneScope,
    pub catalog_id: u16,
    pub pos: Pos2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixtureFloorTab {
    #[default]
    Ground,
    Top,
    Cellar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShoppingListFormat {
    Csv,
    Markdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingUnsavedAction {
    RestoreRecovery(PresetId),
    CloseApp,
    NewPreset,
    OpenPreset(PresetId),
    ImportJson,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryPromptState {
    pub preset_id: PresetId,
    pub preset_name: String,
    pub autosaved_at_unix: u64,
    pub object_count: usize,
}

#[derive(Clone, Debug)]
pub struct NewPresetModalState {
    pub open: bool,
    pub name: String,
    pub size: HouseSize,
    pub district: HousingDistrict,
    pub renovation_row_id: u16,
}

impl NewPresetModalState {
    pub fn for_lang(lang: UiLanguage) -> Self {
        Self {
            open: false,
            name: lang
                .pick("새 프리셋", "New Preset", "新規プリセット")
                .to_owned(),
            size: HouseSize::Large,
            district: HousingDistrict::LavenderBeds,
            renovation_row_id: 0,
        }
    }
}

impl Default for NewPresetModalState {
    fn default() -> Self {
        Self::for_lang(UiLanguage::default())
    }
}

#[derive(Clone, Debug, Default)]
pub struct SaveAsModalState {
    pub open: bool,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct PresetsDrawerState {
    pub search: String,
    pub size_filter: Option<HouseSize>,
    pub sort: PresetSort,
    pub renaming_id: Option<PresetId>,
    pub rename_buffer: String,
    pub confirm_delete_id: Option<PresetId>,
    pub trash_open: bool,
    pub trash_needs_refresh: bool,
    pub trash_cache: Vec<TrashEntry>,
    pub confirm_empty_trash: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogFilterKey {
    pub lang: ExhLang,
    pub catalog_len: usize,
    pub scope: ZoneScope,
    pub text: String,
    pub role: Option<CatalogRole>,
    pub category: Option<PlacementCategory>,
    pub special: Option<SpecialFilter>,
    pub sort: CatalogSort,
    pub has_light_only: bool,
    pub interactive_only: bool,
    pub dyeable_only: bool,
    pub favorites_only: bool,
    pub favorite_filter_ids: Vec<ui_prefs::FurnitureFavorite>,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogDrawerState {
    pub search: String,
    pub role: Option<CatalogRole>,
    pub category: Option<PlacementCategory>,
    pub special: Option<SpecialFilter>,
    pub sort: CatalogSort,
    pub has_light_only: bool,
    pub interactive_only: bool,
    pub dyeable_only: bool,
    pub favorites_only: bool,
    pub(crate) cached_key: Option<CatalogFilterKey>,
    pub(crate) cached_indices: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct OutlinerDrawerState {
    pub search: String,
    pub filter: OutlinerFilter,
    pub sort: OutlinerSort,
    pub last_clicked_id: Option<ObjectId>,
    pub(crate) cached_key: Option<outliner_drawer::OutlinerCacheKey>,
    pub(crate) cached_rows: Vec<outliner_drawer::OutlinerRow>,
}

#[derive(Clone, Debug, Default)]
pub struct FixturesDrawerState {
    pub floor_tab: FixtureFloorTab,
    pub picker_search: String,
    pub window_stain_search: String,
    pub door_stain_search: String,
    pub exterior_stain_searches: [String; 8],
}

impl FixturesDrawerState {
    pub fn exterior_stain_search_mut(&mut self, kind: ExteriorFixtureKind) -> &mut String {
        let idx = usize::from(kind.exd_category().saturating_sub(1)).min(7);
        &mut self.exterior_stain_searches[idx]
    }
}

#[derive(Clone, Debug, Default)]
pub struct DesignsDrawerState {
    pub search: String,
    pub new_name: String,
    pub rename_id: Option<PresetId>,
    pub rename_buffer: String,
    pub confirm_delete_id: Option<PresetId>,
    pub focus_new_name: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveSingleDrag {
    pub object_id: ObjectId,
    pub working: Transform3D,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveMultiDrag {
    pub initial: Vec<(ObjectId, Transform3D)>,
    pub pivot: RotationPivot,
    pub space: CoordSpace,
    pub delta_pos: [f32; 3],
    pub delta_yaw_deg: f32,
}

#[derive(Clone, Debug)]
pub struct InspectorPanelState {
    pub dye_search: String,
    pub material_search: String,
    pub fish_search: String,
    pub batch_pivot: RotationPivot,
    pub batch_mirror_rotation: bool,
    pub(crate) active_single_drag: Option<ActiveSingleDrag>,
    pub(crate) active_multi_drag: Option<ActiveMultiDrag>,
}

impl Default for InspectorPanelState {
    fn default() -> Self {
        Self {
            dye_search: String::new(),
            material_search: String::new(),
            fish_search: String::new(),
            batch_pivot: RotationPivot::SelectionCenter,
            batch_mirror_rotation: true,
            active_single_drag: None,
            active_multi_drag: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EditorUiState {
    pub verbose_logging: bool,
    pub ui_lang: UiLanguage,
    pub effective_ui_scale: f32,
    pub wheel_mode: WheelMode,
    pub bottom_tab: BottomDockTab,
    pub bottom_dock_open: bool,
    pub right_tab: RightDockTab,
    pub right_dock_open: bool,
    pub inspector_expanded: bool,
    pub inspector_pinned: bool,
    pub focus_catalog_search: bool,
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    pub keybinds: crate::keybinds::KeyBindings,
    pub capturing_keybind: Option<crate::keybinds::ShortcutAction>,
    pub active_game_dir: std::path::PathBuf,
    pub configured_game_dir: Option<std::path::PathBuf>,
    pub extra_game_dirs: Vec<(std::path::PathBuf, Vec<crate::assets::exd_fast::ExhLang>)>,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: ui_prefs::FurnitureFavorites,
    pub dye_fav_menu: Option<DyeFavMenuState>,
    pub catalog_fav_menu: Option<CatalogFavMenuState>,
    pub options_modal_open: bool,
    pub options_tab: OptionsTab,
    pub quit_confirm_open: bool,
    pub presets: PresetsDrawerState,
    pub catalog: CatalogDrawerState,
    pub designs: DesignsDrawerState,
    pub outliner: OutlinerDrawerState,
    pub fixtures: FixturesDrawerState,
    pub inspector: InspectorPanelState,
    pub new_preset_modal: NewPresetModalState,
    pub save_as_modal: SaveAsModalState,
    pub unsaved_prompt: Option<PendingUnsavedAction>,
    pub recovery_prompt: Option<RecoveryPromptState>,
    pub pending_size_change: Option<(HouseSize, HousingDistrict)>,
    pub ward_plots_cache: HashMap<HousingDistrict, Vec<WardPlotMeta>>,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorUiState {
    pub(crate) fn clear_scene_targets(&mut self) {
        self.outliner.last_clicked_id = None;
        self.outliner.cached_key = None;
        self.outliner.cached_rows.clear();
        self.inspector.active_single_drag = None;
        self.inspector.active_multi_drag = None;
        self.designs.rename_id = None;
        self.designs.confirm_delete_id = None;
        self.pending_size_change = None;
    }

    pub fn new() -> Self {
        let ui_lang = detect_system_ui_language();
        Self {
            verbose_logging: false,
            ui_lang,
            effective_ui_scale: 1.0,
            wheel_mode: WheelMode::FlySpeed,
            keybinds: crate::keybinds::KeyBindings::default(),
            capturing_keybind: None,
            active_game_dir: std::path::PathBuf::new(),
            configured_game_dir: None,
            extra_game_dirs: Vec::new(),
            bottom_tab: BottomDockTab::Catalog,
            bottom_dock_open: false,
            right_tab: RightDockTab::Scene,
            right_dock_open: true,
            inspector_expanded: false,
            inspector_pinned: false,
            focus_catalog_search: false,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: DEFAULT_UI_SCALE_OVERRIDE,
            favorite_stains: Vec::new(),
            favorite_furniture: ui_prefs::FurnitureFavorites::default(),
            dye_fav_menu: None,
            catalog_fav_menu: None,
            options_modal_open: false,
            options_tab: OptionsTab::Display,
            quit_confirm_open: false,
            presets: PresetsDrawerState {
                trash_needs_refresh: true,
                ..PresetsDrawerState::default()
            },
            catalog: CatalogDrawerState::default(),
            designs: DesignsDrawerState::default(),
            outliner: OutlinerDrawerState::default(),
            fixtures: FixturesDrawerState::default(),
            inspector: InspectorPanelState::default(),
            new_preset_modal: NewPresetModalState::for_lang(ui_lang),
            save_as_modal: SaveAsModalState::default(),
            unsaved_prompt: None,
            recovery_prompt: None,
            pending_size_change: None,
            ward_plots_cache: HashMap::new(),
        }
    }

    pub fn set_font_size_px(&mut self, px: f32) {
        self.font_size_px = clamp_font_size(px);
    }

    pub fn toggle_favorite_stain(&mut self, stain_id: u8) {
        if stain_id == 0 {
            return;
        }
        if let Some(pos) = self.favorite_stains.iter().position(|&id| id == stain_id) {
            self.favorite_stains.remove(pos);
        } else {
            self.favorite_stains.push(stain_id);
            self.favorite_stains =
                ui_prefs::sanitize_favorite_stains(std::mem::take(&mut self.favorite_stains));
        }
    }

    pub fn toggle_favorite_furniture(&mut self, scope: ZoneScope, catalog_id: u16) {
        self.favorite_furniture
            .toggle(ui_prefs::FurnitureFavorite { scope, catalog_id });
    }

    pub fn dismiss_context_menus(&mut self) -> bool {
        let dye = self.dye_fav_menu.take().is_some();
        let cat = self.catalog_fav_menu.take().is_some();
        dye || cat
    }

    pub fn select_bottom_tab(&mut self, tab: BottomDockTab) {
        self.bottom_tab = tab;
        self.bottom_dock_open = true;
    }

    pub fn toggle_bottom_tab(&mut self, tab: BottomDockTab) {
        if self.bottom_dock_open && self.bottom_tab == tab {
            self.bottom_dock_open = false;
        } else {
            self.bottom_tab = tab;
            self.bottom_dock_open = true;
        }
    }

    pub fn select_right_tab(&mut self, tab: RightDockTab) {
        self.right_tab = tab;
        self.right_dock_open = true;
    }

    pub fn toggle_right_tab(&mut self, tab: RightDockTab) {
        if self.right_dock_open && self.right_tab == tab {
            self.right_dock_open = false;
        } else {
            self.right_tab = tab;
            self.right_dock_open = true;
        }
    }

    pub fn select_tab(&mut self, tab: LeftDrawerTab) {
        match tab {
            LeftDrawerTab::Presets => self.select_bottom_tab(BottomDockTab::Presets),
            LeftDrawerTab::Catalog => self.select_bottom_tab(BottomDockTab::Catalog),
            LeftDrawerTab::Fixtures => self.select_bottom_tab(BottomDockTab::Fixtures),
            LeftDrawerTab::Outliner => self.select_right_tab(RightDockTab::Scene),
            LeftDrawerTab::RenderCam => self.select_right_tab(RightDockTab::Atmosphere),
            LeftDrawerTab::DebugCompare => self.select_right_tab(RightDockTab::DebugCompare),
        }
    }

    pub fn toggle_tab(&mut self, tab: LeftDrawerTab) {
        match tab {
            LeftDrawerTab::Presets => self.toggle_bottom_tab(BottomDockTab::Presets),
            LeftDrawerTab::Catalog => self.toggle_bottom_tab(BottomDockTab::Catalog),
            LeftDrawerTab::Fixtures => self.toggle_bottom_tab(BottomDockTab::Fixtures),
            LeftDrawerTab::Outliner => self.toggle_right_tab(RightDockTab::Scene),
            LeftDrawerTab::RenderCam => self.toggle_right_tab(RightDockTab::Atmosphere),
            LeftDrawerTab::DebugCompare => self.toggle_right_tab(RightDockTab::DebugCompare),
        }
    }

    pub fn focus_catalog_search(&mut self) {
        self.bottom_tab = BottomDockTab::Catalog;
        self.bottom_dock_open = true;
        self.focus_catalog_search = true;
    }

    pub fn open_save_design_prompt(&mut self) {
        self.bottom_tab = BottomDockTab::Designs;
        self.bottom_dock_open = true;
        self.designs.focus_new_name = true;
        self.designs.rename_id = None;
        self.designs.confirm_delete_id = None;
    }

    pub fn toggle_catalog_favorites(&mut self) {
        let already_favs = self.bottom_dock_open
            && self.bottom_tab == BottomDockTab::Catalog
            && self.catalog.favorites_only
            && self.catalog.role.is_none();
        if already_favs {
            self.bottom_dock_open = false;
            self.catalog_fav_menu = None;
        } else {
            self.bottom_tab = BottomDockTab::Catalog;
            self.bottom_dock_open = true;
            self.catalog.favorites_only = true;
            self.catalog.role = None;
        }
    }

    pub fn toggle_catalog_role(&mut self, role: CatalogRole) {
        let already_active = self.bottom_dock_open
            && self.bottom_tab == BottomDockTab::Catalog
            && !self.catalog.favorites_only
            && self.catalog.role == Some(role);
        if already_active {
            self.bottom_dock_open = false;
            self.catalog_fav_menu = None;
        } else {
            self.bottom_tab = BottomDockTab::Catalog;
            self.bottom_dock_open = true;
            self.catalog.favorites_only = false;
            self.catalog.role = Some(role);
        }
    }

    pub fn dismiss_floating_overlay(&mut self) -> bool {
        if self.bottom_dock_open {
            self.bottom_dock_open = false;
            self.catalog_fav_menu = None;
            return true;
        }
        if self.right_dock_open && self.right_tab != RightDockTab::Scene {
            self.right_tab = RightDockTab::Scene;
            return true;
        }
        false
    }

    pub fn open_new_preset_modal(&mut self, size: HouseSize, district: HousingDistrict) {
        self.new_preset_modal = NewPresetModalState {
            open: true,
            name: self
                .ui_lang
                .pick("새 프리셋", "New Preset", "新規プリセット")
                .to_owned(),
            size,
            district,
            renovation_row_id: 0,
        };
    }

    pub fn open_save_as_modal(&mut self, current_name: &str) {
        let suffix = self.ui_lang.pick("사본", "Copy", "コピー");
        self.save_as_modal = SaveAsModalState {
            open: true,
            name: format!("{current_name} ({suffix})"),
        };
    }

    pub fn prompt_unsaved(&mut self, action: PendingUnsavedAction) {
        self.unsaved_prompt = Some(action);
    }

    pub fn set_recovery_prompt(&mut self, entry: Option<RecoveryPromptState>) {
        self.recovery_prompt = entry;
    }

    pub fn invalidate_trash_cache(&mut self) {
        self.presets.trash_needs_refresh = true;
    }

    pub fn has_open_modal(&self) -> bool {
        self.unsaved_prompt.is_some()
            || self.pending_size_change.is_some()
            || self.quit_confirm_open
            || self.options_modal_open
            || self.new_preset_modal.open
            || self.save_as_modal.open
    }

    pub fn dismiss_top_modal(&mut self) -> bool {
        if self.unsaved_prompt.take().is_some() {
            return true;
        }
        if self.pending_size_change.take().is_some() {
            return true;
        }
        if self.quit_confirm_open {
            self.quit_confirm_open = false;
            return true;
        }
        if self.save_as_modal.open {
            self.save_as_modal.open = false;
            return true;
        }
        if self.new_preset_modal.open {
            self.new_preset_modal.open = false;
            return true;
        }
        if self.capturing_keybind.take().is_some() {
            return true;
        }
        if self.options_modal_open {
            self.options_modal_open = false;
            return true;
        }
        false
    }

    pub fn effective_right_tab(&self, has_debug_tab: bool) -> RightDockTab {
        if self.right_tab == RightDockTab::DebugCompare && !has_debug_tab {
            RightDockTab::Scene
        } else {
            self.right_tab
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusToast<'a> {
    pub message: &'a str,
    pub is_warning: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum PlacementHint<'a> {
    Furniture {
        scope: ZoneScope,
        catalog_id: u16,
    },
    Design {
        id: &'a str,
        name: &'a str,
        count: usize,
    },
}

pub struct EditorUiContext<'a> {
    pub session: &'a EditorSession,
    pub repo: &'a PresetRepository,
    pub designs: &'a [DesignSummary],
    pub placement_hint: Option<PlacementHint<'a>>,
    pub catalog: Option<&'a HousingCatalog>,
    pub catalog_state: &'a CatalogLoadState,
    pub icon_atlas: &'a mut IconAtlasCache,
    pub icon_atlas_texture_id: TextureId,
    pub frame_index: u64,
    pub mode: WorkspaceMode,
    pub tool: EditTool,
    pub coord_space: CoordSpace,
    pub snap: SnapSettings,
    pub active_ghost: Option<GhostState>,
    pub show_light_helpers: bool,
    pub show_snap_grid: bool,
    pub validation: Option<&'a ValidationReport>,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
    pub dpi_scale: f32,
    pub status_toast: Option<StatusToast<'a>>,
    pub gizmo_overlay: Option<GizmoOverlayState>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditorUiCommand {
    // Workspace & Tools
    SetWorkspaceMode(WorkspaceMode),
    SetTool(EditTool),
    SetCoordSpace(CoordSpace),
    SetSnapSettings(SnapSettings),
    SetActiveScope(ZoneScope),
    SetShowLightHelpers(bool),
    SetShowSnapGrid(bool),
    SetShowValidationHighlights(bool),
    SetAutoAttachWallMounted(bool),
    SetUiScale(Option<f32>),
    SetUiLanguage(UiLanguage),
    SetWheelMode(WheelMode),
    SetKeyBinding(crate::keybinds::ShortcutAction, crate::keybinds::KeyCombo),
    ResetKeyBinding(crate::keybinds::ShortcutAction),
    ClearKeyBinding(crate::keybinds::ShortcutAction),
    ResetAllKeyBindings,
    PickGameInstallDir,
    PickExtraGameDir,
    RemoveExtraGameDir(std::path::PathBuf),
    OpenLogsFolder,
    SetVerboseLogging(bool),
    RestartApp,
    ResetAppSettings,
    RequestExitApp,
    ConfirmQuitApp,

    // History
    Undo,
    Redo,
    UndoSteps(usize),
    RedoSteps(usize),

    // Preset Document & CRUD
    CreateBlankPreset {
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        renovation_row_id: u16,
    },
    OpenPreset(PresetId),
    SavePreset,
    SavePresetAs {
        new_name: String,
    },
    DuplicatePreset(PresetId),
    RenamePreset {
        id: PresetId,
        new_name: String,
    },
    SoftDeletePreset(PresetId),
    RestoreTrashEntry {
        size: HouseSize,
        file_name: String,
    },
    PurgeTrashEntry {
        size: HouseSize,
        file_name: String,
    },
    EmptyTrash,
    ImportJsonFile,
    ExportJsonFile {
        preset_id: Option<PresetId>,
    },
    ExportShoppingList {
        format: ShoppingListFormat,
    },
    ResolveUnsaved {
        action: PendingUnsavedAction,
        save_first: bool,
    },
    RestoreRecovery(PresetId),
    DiscardRecovery(PresetId),

    // Catalog & Placement
    SetCatalogLanguage(ExhLang),
    RetryCatalogLoad,
    ArmPlacementGhost {
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    },
    CancelPlacementGhost,

    // Custom Designs (조합 가구)
    SaveCustomDesign {
        name: String,
    },
    OverwriteCustomDesign(PresetId),
    RenameCustomDesign {
        id: PresetId,
        new_name: String,
    },
    DeleteCustomDesign(PresetId),
    ArmDesignGhost(PresetId),

    // Selection & Outliner
    SelectObjects {
        ids: Vec<ObjectId>,
        mode: SelectionMode,
        drill_down: bool,
    },
    ClearSelection,
    FocusSelected,
    FocusObject(ObjectId),
    ToggleObjectHidden {
        id: ObjectId,
        hidden: bool,
    },
    SetObjectsHidden {
        ids: Vec<ObjectId>,
        hidden: bool,
    },
    ToggleObjectLocked {
        id: ObjectId,
        locked: bool,
    },
    SetObjectsLocked {
        ids: Vec<ObjectId>,
        locked: bool,
    },
    UnhideAll,
    DeleteObjects(Vec<ObjectId>),
    DeleteSelected,
    DuplicateSelected,
    GroupSelected {
        name: String,
    },
    UngroupSelected,
    UngroupGroup(GroupId),
    ToggleGroupCollapsed {
        id: GroupId,
        collapsed: bool,
    },
    ToggleGroupHidden {
        id: GroupId,
        hidden: bool,
    },
    ToggleGroupLocked {
        id: GroupId,
        locked: bool,
    },

    // Transform Gestures (coalesced into 1 Undo transaction)
    BeginTransformGesture {
        label: String,
    },
    PreviewTransformGesture {
        entries: Vec<(ObjectId, Transform3D)>,
    },
    CommitTransformGesture,
    CancelTransformGesture,

    // Immediate Transform & Batch Operations
    SetObjectTransform {
        id: ObjectId,
        transform: Transform3D,
    },
    TranslateSelected {
        delta: [f32; 3],
        space: CoordSpace,
        merge: bool,
    },
    RotateSelected {
        delta_rad: f32,
        pivot: RotationPivot,
    },
    DropSelectedToFloor,
    AlignSelected {
        axis: Axis,
        mode: AlignMode,
    },
    DistributeSelected {
        axis: Axis,
    },
    MirrorSelected {
        axis: Axis,
        mirror_rotation: bool,
    },

    // Dye & Special Item Data
    DyeSelected {
        stain: u8,
    },
    SetObjectCustomData {
        id: ObjectId,
        material_item_key: u16,
        sgb_state: u8,
        object_data: Box<FurnitureObjectData>,
    },
    SetObjectsVfxDisabled {
        ids: Vec<ObjectId>,
        vfx_disabled: bool,
    },

    // Fixtures & Shell
    SetRenovation {
        renovation_row_id: u16,
    },
    SetShellSizeDistrict {
        size: HouseSize,
        district: HousingDistrict,
    },
    ConfirmHouseSizeReset {
        size: HouseSize,
        district: HousingDistrict,
    },
    SetInteriorFixtures {
        fixtures: Box<StoredHouseInterior>,
    },
    SetExteriorFixtures {
        fixtures: Box<StoredHouseExterior>,
    },
    SetExteriorEntrance {
        entrance: ExteriorEntrance,
    },
    SetExteriorSurroundings(ExteriorSurroundings),
}

pub type DebugTabDrawer<'a> = Box<dyn FnOnce(&mut egui::Ui) + 'a>;

#[derive(Clone, Debug)]
pub struct EditorUiOutput {
    pub commands: Vec<EditorUiCommand>,
    pub viewport_rect: Rect,
}

pub fn draw_editor_workspace(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) -> EditorUiOutput {
    let viewport_rect = ctx.screen_rect();
    if data.mode == WorkspaceMode::View {
        let mut commands = Vec::new();
        draw_view_mode_overlay(ctx, viewport_rect, state, data, &mut commands);
        return EditorUiOutput {
            commands,
            viewport_rect,
        };
    }

    crate::ui::ensure_editor_visuals(ctx);
    state.font_size_px = clamp_font_size(state.font_size_px);
    apply_font_size_to_context(ctx, state.font_size_px);

    let mut commands = Vec::new();
    if let Some(gizmo) = &data.gizmo_overlay {
        gizmo_overlay::draw_gizmo_overlay(ctx, viewport_rect, gizmo);
    }
    let hud = floating_hud::draw_floating_hud_measured(
        ctx,
        state,
        data,
        &mut commands,
        draw_render_tab,
        draw_debug_tab,
    );

    draw_viewport_overlays(ctx, viewport_rect, &hud, state, data, &mut commands);
    presets_drawer::draw_modals(ctx, state, data, &mut commands);

    EditorUiOutput {
        commands,
        viewport_rect,
    }
}

fn draw_viewport_overlays(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if let Some(recovery) = state.recovery_prompt.clone() {
        draw_recovery_banner(ctx, viewport_rect, hud, &recovery, state, commands);
    }
    if let Some(ghost) = data.active_ghost {
        draw_ghost_hint_pill(ctx, viewport_rect, hud, ghost, state, data, commands);
    }
    if let Some(toast) = data.status_toast
        && !toast.message.is_empty()
    {
        draw_status_toast(ctx, viewport_rect, hud, toast);
    }
}

fn draw_recovery_banner(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    recovery: &RecoveryPromptState,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let min_top = viewport_rect.top() + top_bar_height(state.font_size_px).max(46.0) + 10.0;
    let strip_clear = hud
        .utility_strip
        .map_or(min_top, |r| (r.bottom() + 6.0).max(min_top));
    let pill_clear = hud
        .top_left_pill
        .map_or(strip_clear, |r| (r.bottom() + 6.0).max(strip_clear));
    let pos = Pos2::new(viewport_rect.center().x, pill_clear);
    let banner_text = match lang {
        UiLanguage::Ko => format!(
            "자동 저장 복구본 발견: '{}' ({}개 가구)",
            recovery.preset_name, recovery.object_count
        ),
        UiLanguage::En => format!(
            "Autosave recovery found: '{}' ({} items)",
            recovery.preset_name, recovery.object_count
        ),
        UiLanguage::Ja => format!(
            "自動保存の復旧データ: '{}' ({}個)",
            recovery.preset_name, recovery.object_count
        ),
    };
    egui::Area::new(egui::Id::new("mp_recovery_banner"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_AMBER).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(GLASS_AMBER, banner_text);
                    if ui
                        .small_button(lang.pick("복구", "Restore", "復元"))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::RestoreRecovery(recovery.preset_id.clone()));
                    }
                    if ui
                        .small_button(lang.pick("무시", "Discard", "破棄"))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::DiscardRecovery(recovery.preset_id.clone()));
                    }
                });
            });
        });
}

fn draw_ghost_hint_pill(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    ghost: GhostState,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let kb = &state.keybinds;
    let placing_text = if let Some(PlacementHint::Design { name, count, .. }) = data.placement_hint
    {
        match lang {
            UiLanguage::Ko => format!("배치 중: {name} ({count}개 · 그룹)"),
            UiLanguage::En => format!("Placing: {name} ({count} items · Group)"),
            UiLanguage::Ja => format!("配置中: {name} ({count}個・グループ)"),
        }
    } else {
        let item_name = data
            .placement_hint
            .and_then(|hint| {
                let PlacementHint::Furniture { scope, catalog_id } = hint else {
                    return None;
                };
                data.catalog?.furniture_by_catalog(scope, catalog_id)
            })
            .map(|e| e.name.as_str())
            .unwrap_or_else(|| lang.pick("가구", "Item", "家具"));
        match lang {
            UiLanguage::Ko => format!("배치 중: {item_name}"),
            UiLanguage::En => format!("Placing: {item_name}"),
            UiLanguage::Ja => format!("配置中: {item_name}"),
        }
    };
    let surface_snap_on = !data.snap.free_float;
    let snap_btn_label = if surface_snap_on {
        lang.pick("표면스냅", "Surface Snap", "表面スナップ")
    } else {
        lang.pick("자유부양", "Free Float", "自由配置")
    };
    let float_key = kb.label(crate::keybinds::ShortcutAction::ToggleFreeFloat);
    let snap_btn_tip = match lang {
        UiLanguage::Ko => {
            if float_key.is_empty() {
                "표면스냅: 바닥·테이블·가구 표면에 자동 부착\n자유부양: Alt+휠로 고정한 높이에 자유 배치".to_string()
            } else {
                format!(
                    "표면스냅: 바닥·테이블·가구 표면에 자동 부착\n자유부양: Alt+휠로 고정한 높이에 자유 배치 ({float_key})"
                )
            }
        }
        UiLanguage::En => {
            if float_key.is_empty() {
                "Surface Snap: raycast onto floors, tables, and furniture\nFree Float: place at fixed Alt+Wheel elevation plane".to_string()
            } else {
                format!(
                    "Surface Snap: raycast onto floors, tables, and furniture\nFree Float: place at fixed Alt+Wheel elevation plane ({float_key})"
                )
            }
        }
        UiLanguage::Ja => {
            if float_key.is_empty() {
                "表面スナップ: 床・テーブル・家具表面に自動吸着\n自由配置: Alt+ホイールで固定した高さに配置".to_string()
            } else {
                format!(
                    "表面スナップ: 床・テーブル・家具表面に自動吸着\n自由配置: Alt+ホイールで固定した高さに配置 ({float_key})"
                )
            }
        }
    };
    let yaw_deg = ghost.yaw_rad.to_degrees();
    let metrics_text = match lang {
        UiLanguage::Ko => format!("각도 {yaw_deg:.0}° · 높이 {:.2}", ghost.elev_y),
        UiLanguage::En => format!("Yaw {yaw_deg:.0}° · Height {:.2}", ghost.elev_y),
        UiLanguage::Ja => format!("角度 {yaw_deg:.0}° · 高さ {:.2}", ghost.elev_y),
    };
    let rot_key = kb.label(crate::keybinds::ShortcutAction::RotateCw);
    let rot_prefix = if rot_key.is_empty() {
        String::new()
    } else {
        format!("{rot_key} ")
    };
    let controls_hint = match lang {
        UiLanguage::Ko => format!("{rot_prefix}회전 · Shift 연속배치 · Alt+휠 높이 · Esc 취소"),
        UiLanguage::En => {
            format!("{rot_prefix}Rotate · Shift Multi-place · Alt+Wheel Height · Esc Cancel")
        }
        UiLanguage::Ja => {
            format!("{rot_prefix}回転 · Shift 連続配置 · Alt+ホイール 高さ · Esc キャンセル")
        }
    };
    let bottom_y = hud
        .bottom_overlay
        .map_or(viewport_rect.bottom() - 14.0, |r| r.top() - 10.0);
    let pos = Pos2::new(viewport_rect.center().x, bottom_y);
    egui::Area::new(egui::Id::new("mp_ghost_hint_pill"))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_ACCENT).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(GLASS_ACCENT, placing_text);
                    ui.separator();
                    let snap_btn = egui::Button::new(
                        egui::RichText::new(snap_btn_label).small().strong().color(
                            if surface_snap_on {
                                GLASS_ACCENT
                            } else {
                                GLASS_AMBER
                            },
                        ),
                    )
                    .fill(if surface_snap_on {
                        theme::GLASS_ACCENT_TINT
                    } else {
                        rgba_glass(68, 52, 24, 210)
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(theme::radius::CTRL))
                    .small();
                    if ui.add(snap_btn).on_hover_text(snap_btn_tip).clicked() {
                        commands.push(EditorUiCommand::SetSnapSettings(SnapSettings {
                            free_float: !data.snap.free_float,
                            ..data.snap
                        }));
                    }
                    ui.small(metrics_text);
                    ui.separator();
                    ui.small(controls_hint);
                    if ui
                        .small_button(lang.pick("취소", "Cancel", "キャンセル"))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::CancelPlacementGhost);
                    }
                });
            });
        });
}

fn draw_view_mode_overlay(
    ctx: &egui::Context,
    viewport_rect: Rect,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let has_toast = data
        .status_toast
        .is_some_and(|toast| !toast.message.is_empty());
    let hot_zone = Rect::from_min_size(
        Pos2::new(
            (viewport_rect.right() - 140.0).max(viewport_rect.left()),
            viewport_rect.top(),
        ),
        Vec2::new(140.0, 52.0),
    );
    let hover_corner = ctx
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|pos| hot_zone.contains(pos));
    if !has_toast && !hover_corner {
        return;
    }

    crate::ui::ensure_editor_visuals(ctx);
    apply_font_size_to_context(ctx, state.font_size_px);

    if let Some(toast) = data.status_toast
        && !toast.message.is_empty()
    {
        draw_status_toast(
            ctx,
            viewport_rect,
            &floating_hud::FloatingHudRects::default(),
            toast,
        );
    }

    if hover_corner {
        let lang = state.ui_lang;
        let label = lang.pick("HUD 표시", "Show HUD", "HUD表示");
        let ui_key = state
            .keybinds
            .label(crate::keybinds::ShortcutAction::ToggleUiMode);
        let tip = if ui_key.is_empty() {
            lang.pick("HUD 복귀 (Esc)", "Restore HUD (Esc)", "HUDを表示 (Esc)")
                .to_owned()
        } else {
            match lang {
                UiLanguage::Ko => format!("HUD 복귀 ({ui_key} 또는 Esc)"),
                UiLanguage::En => format!("Restore HUD ({ui_key} or Esc)"),
                UiLanguage::Ja => format!("HUDを表示 ({ui_key} または Esc)"),
            }
        };
        let pos = Pos2::new(viewport_rect.right() - 10.0, viewport_rect.top() + 10.0);
        egui::Area::new(egui::Id::new("mp_view_restore_hud"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                pill_frame(GLASS_BORDER).show(ui, |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .small()
                                    .strong()
                                    .color(GLASS_TEXT),
                            )
                            .fill(GLASS_BTN_BG)
                            .stroke(Stroke::new(1.0, GLASS_BTN_STROKE))
                            .corner_radius(CornerRadius::same(theme::radius::CTRL)),
                        )
                        .on_hover_text(tip)
                        .clicked()
                    {
                        commands.push(EditorUiCommand::SetWorkspaceMode(WorkspaceMode::Edit));
                    }
                });
            });
    }
}

fn draw_status_toast(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    toast: StatusToast<'_>,
) {
    let left_floor = hud
        .category_rail
        .map_or(viewport_rect.left() + 14.0, |r| r.right() + 12.0);
    let anchor_y = hud
        .bottom_overlay
        .map_or(viewport_rect.bottom() - 14.0, |r| r.top() - 10.0);
    let right_obstacle = hud
        .inspector_card
        .or(hud.right_panel)
        .or(hud.outliner_card)
        .filter(|r| r.bottom() + 8.0 > anchor_y - 36.0)
        .map_or(viewport_rect.right() - 14.0, |r| r.left() - 12.0);
    let anchor_x = right_obstacle.max(left_floor + 120.0);
    let pos = Pos2::new(anchor_x, anchor_y);
    let (frame, text_color) = if toast.is_warning {
        let warn_frame = Frame::new()
            .fill(theme::GLASS_DANGER_BG)
            .stroke(Stroke::new(1.2, GLASS_DANGER))
            .corner_radius(CornerRadius::same(theme::radius::CARD))
            .inner_margin(Margin::symmetric(theme::sp::L as i8, theme::sp::M as i8));
        (warn_frame, theme::GLASS_DANGER_TEXT)
    } else {
        (pill_frame(theme::GLASS_HAIRLINE), GLASS_TEXT)
    };
    egui::Area::new(egui::Id::new("mp_status_toast"))
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(pos)
        .interactable(false)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.colored_label(text_color, toast.message);
            });
        });
}

pub(crate) fn panel_frame() -> Frame {
    theme::shell_frame()
}

pub(crate) fn pill_frame(border: Color32) -> Frame {
    theme::banner_frame(border)
}

pub(crate) fn draw_icon_tile(
    ui: &mut egui::Ui,
    atlas: &mut IconAtlasCache,
    tex_id: TextureId,
    frame_index: u64,
    icon_id: u32,
    size: Vec2,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_icon_tile(ui.painter(), atlas, tex_id, frame_index, icon_id, rect);
    rect
}

/// Paint-only variant of [`draw_icon_tile`] for icons inside another widget's rect.
pub(crate) fn paint_icon_tile(
    painter: &egui::Painter,
    atlas: &mut IconAtlasCache,
    tex_id: TextureId,
    frame_index: u64,
    icon_id: u32,
    rect: Rect,
) {
    painter.rect_filled(rect, CornerRadius::same(4), GLASS_PLACEHOLDER);
    if icon_id != 0
        && let Some(uv) = atlas.request_uv(icon_id, frame_index)
    {
        painter.image(tex_id, rect, uv, Color32::WHITE);
    } else {
        let dot_r = (rect.width().min(rect.height()) * 0.14).max(2.0);
        painter.circle_filled(
            rect.center(),
            dot_r,
            Color32::from_rgba_unmultiplied(120, 134, 158, 90),
        );
    }
}

/// "Nothing selected" tile: same footprint as an icon tile, with the red diagonal slash the dye
/// picker uses for "no dye", so an empty choice reads as a real option rather than a header.
pub(crate) fn paint_none_tile(painter: &egui::Painter, rect: Rect) {
    let cr = CornerRadius::same(4);
    painter.rect_filled(rect, cr, GLASS_PLACEHOLDER);
    painter.rect_stroke(
        rect,
        cr,
        Stroke::new(1.0, theme::GLASS_HAIRLINE),
        egui::StrokeKind::Inside,
    );
    let inset = (rect.width().min(rect.height()) * 0.18).max(2.0);
    painter.line_segment(
        [
            Pos2::new(rect.left() + inset, rect.bottom() - inset),
            Pos2::new(rect.right() - inset, rect.top() + inset),
        ],
        Stroke::new(1.5, GLASS_DANGER.gamma_multiply(0.85)),
    );
}

pub(crate) fn resolve_object_name(
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    lang: UiLanguage,
) -> String {
    if let Some(c) = catalog {
        if let Some(entry) = c.furniture_by_catalog(scope, obj.catalog_id) {
            if !obj.label.trim().is_empty() {
                return obj.label.clone();
            }
            if !entry.name.is_empty() {
                return entry.name.clone();
            }
        } else {
            let tag = lang.pick("[미지원]", "[Missing]", "[未収録]");
            let trimmed = obj.label.trim();
            if !trimmed.is_empty() {
                return format!("{tag} {trimmed}");
            }
            if obj.item_id != 0 {
                return format!("{tag} #{}", obj.item_id);
            }
            return format!("{tag} #{}", obj.catalog_id);
        }
    }
    if !obj.label.trim().is_empty() {
        return obj.label.clone();
    }
    format!("{} #{}", lang.pick("가구", "Item", "家具"), obj.catalog_id)
}

pub(crate) fn house_size_short(size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => "S",
        HouseSize::Medium => "M",
        HouseSize::Large => "L",
        HouseSize::Apartment => "Apt",
        HouseSize::FcRoom => "FC",
    }
}

pub(crate) fn house_size_label(lang: UiLanguage, size: HouseSize) -> &'static str {
    crate::i18n::house_size_label(lang, size)
}

pub(crate) fn district_label(lang: UiLanguage, district: HousingDistrict) -> &'static str {
    crate::i18n::district_label(lang, district)
}

pub(crate) fn exterior_entrance_label(
    lang: UiLanguage,
    entrance: ExteriorEntrance,
) -> &'static str {
    match entrance {
        ExteriorEntrance::FrontCenter => lang.pick("정면 중앙", "Front Center", "正面中央"),
        ExteriorEntrance::FrontLeft => lang.pick("정면 좌측", "Front Left", "正面左"),
        ExteriorEntrance::FrontRight => lang.pick("정면 우측", "Front Right", "正面右"),
        ExteriorEntrance::FrontFarRight => lang.pick("정면 우측 끝", "Front Far Right", "正面右端"),
        ExteriorEntrance::RightSideFront => {
            lang.pick("우측면 앞", "Right Side Front", "右側面手前")
        }
        ExteriorEntrance::RightSideCenter => {
            lang.pick("우측면 중앙", "Right Side Center", "右側面中央")
        }
        ExteriorEntrance::LeftSideCenter => {
            lang.pick("좌측면 중앙", "Left Side Center", "左側面中央")
        }
        ExteriorEntrance::LeftSideFront => lang.pick("좌측면 앞", "Left Side Front", "左側面手前"),
    }
}

pub(crate) fn exterior_entrance_ward_hint(
    lang: UiLanguage,
    size: HouseSize,
    entrance: ExteriorEntrance,
) -> &'static str {
    match (size, entrance.clamp_for_size(size)) {
        (HouseSize::Small, ExteriorEntrance::FrontCenter) => lang.pick(
            "실제 해당 지역: 모든 주거구",
            "In-game wards: All 5 districts",
            "該当エリア: 全ハウジングエリア",
        ),
        (HouseSize::Small, ExteriorEntrance::FrontLeft) => lang.pick(
            "실제 해당 지역: 안개빛 · 하늘잔",
            "In-game wards: Mist, Goblet",
            "該当エリア: ミスト・ゴブレット",
        ),
        (HouseSize::Small, ExteriorEntrance::FrontRight) => lang.pick(
            "실제 해당 지역: 안개빛 · 하늘잔",
            "In-game wards: Mist, Goblet",
            "該当エリア: ミスト・ゴブレット",
        ),
        (HouseSize::Small, ExteriorEntrance::RightSideFront)
        | (HouseSize::Small, ExteriorEntrance::RightSideCenter) => lang.pick(
            "실제 해당 지역: 안개빛 마을",
            "In-game ward: Mist",
            "該当エリア: ミスト・ヴィレッジ",
        ),
        (HouseSize::Medium, ExteriorEntrance::FrontCenter) => lang.pick(
            "실제 해당 지역: 안개빛 · 라벤더 · 시로가네 · 엠피리엄 · 하늘잔",
            "In-game wards: All 5 districts",
            "該当エリア: 全ハウジングエリア",
        ),
        (HouseSize::Medium, ExteriorEntrance::FrontLeft) => lang.pick(
            "실제 해당 지역: 하늘잔 골짜기",
            "In-game ward: Goblet",
            "該当エリア: ゴブレットビュート",
        ),
        (HouseSize::Medium, ExteriorEntrance::FrontRight) => lang.pick(
            "실제 해당 지역: 안개빛 · 하늘잔",
            "In-game wards: Mist, Goblet",
            "該当エリア: ミスト・ゴブレット",
        ),
        (HouseSize::Medium, ExteriorEntrance::FrontFarRight) => lang.pick(
            "실제 해당 지역: 안개빛 마을",
            "In-game ward: Mist",
            "該当エリア: ミスト・ヴィレッジ",
        ),
        (HouseSize::Large, ExteriorEntrance::FrontCenter) => lang.pick(
            "실제 해당 지역: 안개빛 · 시로가네 · 엠피리엄",
            "In-game wards: Mist, Shirogane, Empyreum",
            "該当エリア: ミスト・シロガネ・エンピレアム",
        ),
        (HouseSize::Large, ExteriorEntrance::RightSideFront) => lang.pick(
            "실제 해당 지역: 라벤더 · 하늘잔",
            "In-game wards: Lavender Beds, Goblet",
            "該当エリア: ラベンダー・ゴブレット",
        ),
        (HouseSize::Large, ExteriorEntrance::RightSideCenter) => lang.pick(
            "실제 해당 지역: 하늘잔 골짜기",
            "In-game ward: Goblet",
            "該当エリア: ゴブレットビュート",
        ),
        (HouseSize::Large, ExteriorEntrance::LeftSideCenter) => lang.pick(
            "실제 해당 지역: 라벤더 안식처",
            "In-game ward: Lavender Beds",
            "該当エリア: ラベンダーベッド",
        ),
        (HouseSize::Large, ExteriorEntrance::LeftSideFront) => lang.pick(
            "실제 해당 지역: 하늘잔 골짜기",
            "In-game ward: Goblet",
            "該当エリア: ゴブレットビュート",
        ),
        _ => "",
    }
}

pub(crate) const ALL_DISTRICTS: [HousingDistrict; 5] = [
    HousingDistrict::Mist,
    HousingDistrict::LavenderBeds,
    HousingDistrict::Goblet,
    HousingDistrict::Shirogane,
    HousingDistrict::Empyreum,
];

pub(crate) fn matches_folded_query(
    name_folded: &str,
    alias_folded: &str,
    chosung: &str,
    id_text: &str,
    query_folded: &str,
) -> bool {
    if query_folded.is_empty() {
        return true;
    }
    query_folded.split_whitespace().all(|tok| {
        name_folded.contains(tok)
            || alias_folded.contains(tok)
            || (!chosung.is_empty() && chosung.contains(tok))
            || (!id_text.is_empty() && id_text == tok)
    })
}
