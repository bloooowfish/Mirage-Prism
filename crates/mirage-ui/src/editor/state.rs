use std::collections::HashMap;

use egui::Pos2;

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::housing_scene::ids::{
    ExteriorFixtureKind, GroupId, HouseSize, HousingDistrict, ObjectId, WardPlotMeta, ZoneScope,
};
use crate::i18n::{UiLanguage, detect_system_ui_language};
use crate::settings::WheelMode;
use mirage_housing::editor::document::{PresetId, Transform3D};
use mirage_housing::editor::repo::{PresetSort, TrashEntry};
use mirage_housing::editor::transforms::{Axis, CoordSpace, RotationPivot};

use super::outliner_drawer;
use super::style::{DEFAULT_FONT_SIZE_PX, DEFAULT_UI_SCALE_OVERRIDE, clamp_font_size};
use super::ui_prefs;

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

    pub fn label_for(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::PlacementOrder => "editor_ui.outliner_sort.placement_order",
            Self::Kind => "editor_ui.outliner_sort.kind",
            Self::Category => "editor_ui.outliner_sort.category",
            Self::HeightDesc => "editor_ui.outliner_sort.height_desc",
            Self::HeightAsc => "editor_ui.outliner_sort.height_asc",
        };
        lang.t(key)
    }

    #[cfg(test)]
    pub fn label(self) -> &'static str {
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

    pub fn label_for(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::Display => "editor_ui.options_tab.display",
            Self::Graphics => "editor_ui.options_tab.graphics",
            Self::Interface => "editor_ui.options_tab.interface",
            Self::CameraControls => "editor_ui.options_tab.camera_controls",
        };
        lang.t(key)
    }

    #[cfg(test)]
    pub fn label(self) -> &'static str {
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
    Teamcraft,
    HtmlChecklist,
    TextChecklist,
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
    pub focus_name: bool,
}

impl NewPresetModalState {
    pub fn for_lang(lang: UiLanguage) -> Self {
        Self {
            open: false,
            name: lang.t("editor_ui.default_new_preset_name").to_owned(),
            size: HouseSize::Large,
            district: HousingDistrict::LavenderBeds,
            renovation_row_id: 0,
            focus_name: true,
        }
    }
}

impl Default for NewPresetModalState {
    fn default() -> Self {
        Self::for_lang(UiLanguage::default())
    }
}

#[derive(Clone, Debug)]
pub struct SaveAsModalState {
    pub open: bool,
    pub name: String,
    pub focus_name: bool,
}

impl Default for SaveAsModalState {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            focus_name: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PresetsQueryKey {
    pub repo_revision: u64,
    pub search: String,
    pub size_filter: Option<HouseSize>,
    pub sort: PresetSort,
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
    pub(crate) cached_query_key: Option<PresetsQueryKey>,
    pub(crate) cached_summaries: Vec<mirage_housing::editor::repo::PresetSummary>,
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
    pub(crate) cached_fav_entries: Vec<ui_prefs::FurnitureFavorite>,
    pub(crate) cached_fav_set: std::collections::HashSet<ui_prefs::FurnitureFavorite>,
}

#[derive(Clone, Debug, Default)]
pub struct OutlinerDrawerState {
    pub search: String,
    pub filter: OutlinerFilter,
    pub sort: OutlinerSort,
    pub last_clicked_id: Option<ObjectId>,
    pub last_clicked_group: Option<GroupId>,
    pub(crate) last_seen_primary: Option<ObjectId>,
    pub(crate) last_seen_scope: Option<ZoneScope>,
    pub(crate) suppress_next_auto_scroll: bool,
    pub(crate) cached_key: Option<outliner_drawer::OutlinerCacheKey>,
    pub(crate) cached_rows: Vec<outliner_drawer::OutlinerRow>,
    pub(crate) cached_counts_key: Option<(u64, ZoneScope, usize, usize)>,
    pub(crate) cached_counts: Option<outliner_drawer::OutlinerFilterCounts>,
}

impl OutlinerDrawerState {
    pub(crate) fn anchor(&self) -> Option<outliner_drawer::OutlinerRowAnchor> {
        if let Some(gid) = self.last_clicked_group {
            Some(outliner_drawer::OutlinerRowAnchor::Group(gid))
        } else {
            self.last_clicked_id
                .map(outliner_drawer::OutlinerRowAnchor::Object)
        }
    }

    pub(crate) fn set_group_anchor(&mut self, id: GroupId) {
        self.last_clicked_group = Some(id);
        self.last_clicked_id = None;
    }

    pub(crate) fn set_object_anchor(&mut self, id: ObjectId) {
        self.last_clicked_id = Some(id);
        self.last_clicked_group = None;
    }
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
    /// Design card awaiting "overwrite with current selection?" confirmation.
    pub confirm_overwrite_id: Option<PresetId>,
    pub focus_new_name: bool,
    pub(crate) cached_valid: bool,
    pub(crate) cached_fingerprint: u64,
    pub(crate) cached_folded_names: Vec<String>,
    pub(crate) cached_search: String,
    pub(crate) cached_filtered: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct ActiveSingleDrag {
    pub object_id: ObjectId,
    pub working: Transform3D,
}

#[derive(Clone, Debug)]
pub struct ActiveMultiDrag {
    pub initial: Vec<(ObjectId, Transform3D)>,
    pub pivot: RotationPivot,
    pub space: CoordSpace,
    pub delta_pos: [f32; 3],
    pub delta_yaw_deg: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MultiTransformMode {
    #[default]
    Relative,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbsoluteDragTarget {
    Axis(Axis),
    Yaw,
}

#[derive(Clone, Debug)]
pub struct ActiveMultiAbsDrag {
    pub target: AbsoluteDragTarget,
    pub initial: Vec<(ObjectId, Transform3D)>,
    pub value: f32,
}

#[derive(Clone, Debug)]
pub struct InspectorPanelState {
    pub dye_search: String,
    pub material_search: String,
    pub fish_search: String,
    pub batch_pivot: RotationPivot,
    pub multi_transform_mode: MultiTransformMode,
    pub batch_mirror_rotation: bool,
    pub active_single_drag: Option<ActiveSingleDrag>,
    pub active_multi_drag: Option<ActiveMultiDrag>,
    pub active_multi_abs_drag: Option<ActiveMultiAbsDrag>,
}

impl Default for InspectorPanelState {
    fn default() -> Self {
        Self {
            dye_search: String::new(),
            material_search: String::new(),
            fish_search: String::new(),
            batch_pivot: RotationPivot::SelectionCenter,
            multi_transform_mode: MultiTransformMode::Relative,
            batch_mirror_rotation: true,
            active_single_drag: None,
            active_multi_drag: None,
            active_multi_abs_drag: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FfxivCfgImportUiState {
    pub plan: mirage_housing::ffxiv_cfg::FfxivCfgImportPlan,
    pub include_display: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AppInfraState {
    pub verbose_logging: bool,
    pub log_dir: Option<&'static std::path::Path>,
    pub shader_cache_dir: Option<std::path::PathBuf>,
    pub fonts_dir: Option<std::path::PathBuf>,
    pub font_status: crate::ui::UiFontStatus,
    pub env_filter_active: bool,
    pub active_game_dir: std::path::PathBuf,
    pub configured_game_dir: Option<std::path::PathBuf>,
    pub extra_game_dirs: Vec<(std::path::PathBuf, Vec<ExhLang>)>,
    pub detected_ffxiv_cfgs: Vec<mirage_housing::ffxiv_cfg::DetectedFfxivCfg>,
    /// Background autosave is currently failing (retrying with backoff).
    pub autosave_failing: bool,
}

#[derive(Clone, Debug)]
pub struct UiPrefsState {
    pub ui_lang: UiLanguage,
    pub effective_ui_scale: f32,
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    pub panel_opacity: f32,
    pub wheel_mode: WheelMode,
    pub look: crate::settings::LookFeel,
    /// Show the first-run "getting around" card.
    pub show_controls_hint: bool,
    pub keybinds: crate::keybinds::KeyBindings,
    pub capturing_keybind: Option<crate::keybinds::ShortcutAction>,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: ui_prefs::FurnitureFavorites,
}

impl UiPrefsState {
    fn for_lang(ui_lang: UiLanguage) -> Self {
        Self {
            ui_lang,
            effective_ui_scale: 1.0,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: DEFAULT_UI_SCALE_OVERRIDE,
            panel_opacity: crate::settings::DEFAULT_PANEL_OPACITY,
            wheel_mode: WheelMode::FlySpeed,
            look: crate::settings::LookFeel::default(),
            show_controls_hint: false,
            keybinds: crate::keybinds::KeyBindings::default(),
            capturing_keybind: None,
            favorite_stains: Vec::new(),
            favorite_furniture: ui_prefs::FurnitureFavorites::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DockLayoutState {
    pub bottom_tab: BottomDockTab,
    pub bottom_dock_open: bool,
    /// Re-open the bottom dock once placement ends or is cancelled.
    pub restore_bottom_dock_after_ghost: bool,
    pub right_tab: RightDockTab,
    pub right_dock_open: bool,
    pub inspector_collapsed: bool,
    pub inspector_pinned: bool,
    pub focus_catalog_search: bool,
}

impl Default for DockLayoutState {
    fn default() -> Self {
        Self {
            bottom_tab: BottomDockTab::Catalog,
            bottom_dock_open: false,
            restore_bottom_dock_after_ghost: false,
            right_tab: RightDockTab::Scene,
            right_dock_open: true,
            inspector_collapsed: false,
            inspector_pinned: false,
            focus_catalog_search: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModalDialogStates {
    /// Controls cheat sheet (F1 / HUD help button).
    pub controls_sheet_open: bool,
    pub options_modal_open: bool,
    /// Options footer is showing the inline "reset all settings?" confirm row.
    pub reset_settings_confirm: bool,
    pub options_tab: OptionsTab,
    pub ffxiv_cfg_import: Option<FfxivCfgImportUiState>,
    pub quit_confirm_open: bool,
    pub new_preset_modal: NewPresetModalState,
    pub save_as_modal: SaveAsModalState,
    pub unsaved_prompt: Option<PendingUnsavedAction>,
    pub recovery_prompt: Option<RecoveryPromptState>,
    /// Recovery banner is asking "discard permanently?" before deleting.
    pub recovery_discard_confirm: bool,
    pub pending_size_change: Option<(HouseSize, HousingDistrict)>,
    pub dye_fav_menu: Option<DyeFavMenuState>,
    pub catalog_fav_menu: Option<CatalogFavMenuState>,
}

impl ModalDialogStates {
    fn for_lang(ui_lang: UiLanguage) -> Self {
        Self {
            controls_sheet_open: false,
            options_modal_open: false,
            reset_settings_confirm: false,
            options_tab: OptionsTab::Display,
            ffxiv_cfg_import: None,
            quit_confirm_open: false,
            new_preset_modal: NewPresetModalState::for_lang(ui_lang),
            save_as_modal: SaveAsModalState::default(),
            unsaved_prompt: None,
            recovery_prompt: None,
            recovery_discard_confirm: false,
            pending_size_change: None,
            dye_fav_menu: None,
            catalog_fav_menu: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EditorUiState {
    pub infra: AppInfraState,
    pub prefs: UiPrefsState,
    pub dock: DockLayoutState,
    pub modals: ModalDialogStates,
    pub presets: PresetsDrawerState,
    pub catalog: CatalogDrawerState,
    pub designs: DesignsDrawerState,
    pub outliner: OutlinerDrawerState,
    pub fixtures: FixturesDrawerState,
    pub inspector: InspectorPanelState,
    pub ward_plots_cache: HashMap<HousingDistrict, Vec<WardPlotMeta>>,
    /// Selection-derived data shared by the outliner rows and the multi-selection inspector.
    pub selection_summary: mirage_housing::editor::selection_cache::SelectionSummaryCache,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorUiState {
    pub fn clear_scene_targets(&mut self) {
        self.outliner.last_clicked_id = None;
        self.outliner.last_clicked_group = None;
        self.outliner.cached_key = None;
        self.outliner.cached_rows.clear();
        self.inspector.active_single_drag = None;
        self.inspector.active_multi_drag = None;
        self.designs.rename_id = None;
        self.designs.confirm_delete_id = None;
        self.designs.confirm_overwrite_id = None;
        self.modals.pending_size_change = None;
        self.dock.restore_bottom_dock_after_ghost = false;
    }

    pub fn new() -> Self {
        let ui_lang = detect_system_ui_language();
        Self {
            infra: AppInfraState {
                font_status: crate::ui::ui_font_status(),
                ..AppInfraState::default()
            },
            prefs: UiPrefsState::for_lang(ui_lang),
            dock: DockLayoutState::default(),
            modals: ModalDialogStates::for_lang(ui_lang),
            presets: PresetsDrawerState {
                trash_needs_refresh: true,
                ..PresetsDrawerState::default()
            },
            catalog: CatalogDrawerState::default(),
            designs: DesignsDrawerState::default(),
            outliner: OutlinerDrawerState::default(),
            fixtures: FixturesDrawerState::default(),
            inspector: InspectorPanelState::default(),
            ward_plots_cache: HashMap::new(),
            selection_summary: Default::default(),
        }
    }

    pub fn set_font_size_px(&mut self, px: f32) {
        self.prefs.font_size_px = clamp_font_size(px);
    }

    pub fn set_panel_opacity(&mut self, opacity: f32) {
        self.prefs.panel_opacity = crate::settings::clamp_panel_opacity(opacity);
    }

    pub fn toggle_favorite_stain(&mut self, stain_id: u8) {
        if stain_id == 0 {
            return;
        }
        if let Some(pos) = self
            .prefs
            .favorite_stains
            .iter()
            .position(|&id| id == stain_id)
        {
            self.prefs.favorite_stains.remove(pos);
        } else {
            self.prefs.favorite_stains.push(stain_id);
            self.prefs.favorite_stains =
                ui_prefs::sanitize_favorite_stains(std::mem::take(&mut self.prefs.favorite_stains));
        }
    }

    pub fn toggle_favorite_furniture(&mut self, scope: ZoneScope, catalog_id: u16) {
        self.prefs
            .favorite_furniture
            .toggle(ui_prefs::FurnitureFavorite { scope, catalog_id });
    }

    pub fn dismiss_context_menus(&mut self) -> bool {
        let dye = self.modals.dye_fav_menu.take().is_some();
        let cat = self.modals.catalog_fav_menu.take().is_some();
        dye || cat
    }

    pub fn select_bottom_tab(&mut self, tab: BottomDockTab) {
        self.dock.bottom_tab = tab;
        self.dock.bottom_dock_open = true;
        self.dock.restore_bottom_dock_after_ghost = false;
    }

    pub fn toggle_bottom_tab(&mut self, tab: BottomDockTab) {
        self.dock.restore_bottom_dock_after_ghost = false;
        if self.dock.bottom_dock_open && self.dock.bottom_tab == tab {
            self.dock.bottom_dock_open = false;
        } else {
            self.dock.bottom_tab = tab;
            self.dock.bottom_dock_open = true;
        }
    }

    pub fn select_right_tab(&mut self, tab: RightDockTab) {
        self.dock.right_tab = tab;
        self.dock.right_dock_open = true;
    }

    pub fn toggle_right_tab(&mut self, tab: RightDockTab) {
        if self.dock.right_dock_open && self.dock.right_tab == tab {
            self.dock.right_dock_open = false;
        } else {
            self.dock.right_tab = tab;
            self.dock.right_dock_open = true;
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
        self.dock.bottom_tab = BottomDockTab::Catalog;
        self.dock.bottom_dock_open = true;
        self.dock.focus_catalog_search = true;
        self.dock.restore_bottom_dock_after_ghost = false;
    }

    pub fn open_save_design_prompt(&mut self) {
        self.dock.bottom_tab = BottomDockTab::Designs;
        self.dock.bottom_dock_open = true;
        self.dock.restore_bottom_dock_after_ghost = false;
        self.designs.focus_new_name = true;
        self.designs.rename_id = None;
        self.designs.confirm_delete_id = None;
        self.designs.confirm_overwrite_id = None;
    }

    pub fn toggle_catalog_favorites(&mut self) {
        self.dock.restore_bottom_dock_after_ghost = false;
        let already_favs = self.dock.bottom_dock_open
            && self.dock.bottom_tab == BottomDockTab::Catalog
            && self.catalog.favorites_only
            && self.catalog.role.is_none();
        if already_favs {
            self.dock.bottom_dock_open = false;
            self.modals.catalog_fav_menu = None;
        } else {
            self.dock.bottom_tab = BottomDockTab::Catalog;
            self.dock.bottom_dock_open = true;
            self.catalog.favorites_only = true;
            self.catalog.role = None;
        }
    }

    pub fn toggle_catalog_role(&mut self, role: CatalogRole) {
        self.dock.restore_bottom_dock_after_ghost = false;
        let already_active = self.dock.bottom_dock_open
            && self.dock.bottom_tab == BottomDockTab::Catalog
            && !self.catalog.favorites_only
            && self.catalog.role == Some(role);
        if already_active {
            self.dock.bottom_dock_open = false;
            self.modals.catalog_fav_menu = None;
        } else {
            self.dock.bottom_tab = BottomDockTab::Catalog;
            self.dock.bottom_dock_open = true;
            self.catalog.favorites_only = false;
            self.catalog.role = Some(role);
        }
    }

    /// Temporarily hides the bottom dock while placing a ghost so the viewport
    /// stays clear; [`Self::restore_bottom_dock_after_ghost`] re-opens it.
    pub fn hide_bottom_dock_for_ghost(&mut self) {
        if self.dock.bottom_dock_open {
            self.dock.bottom_dock_open = false;
            self.dock.restore_bottom_dock_after_ghost = true;
        }
        self.modals.catalog_fav_menu = None;
    }

    /// Restores the bottom dock if it was hidden for ghost placement.
    pub fn restore_bottom_dock_after_ghost(&mut self) {
        if std::mem::take(&mut self.dock.restore_bottom_dock_after_ghost) {
            self.dock.bottom_dock_open = true;
        }
    }

    pub fn dismiss_floating_overlay(&mut self) -> bool {
        if self.dock.bottom_dock_open {
            self.dock.bottom_dock_open = false;
            self.dock.restore_bottom_dock_after_ghost = false;
            self.modals.catalog_fav_menu = None;
            return true;
        }
        if self.dock.right_dock_open && self.dock.right_tab != RightDockTab::Scene {
            self.dock.right_tab = RightDockTab::Scene;
            return true;
        }
        false
    }

    pub fn open_new_preset_modal(&mut self, size: HouseSize, district: HousingDistrict) {
        self.modals.new_preset_modal = NewPresetModalState {
            open: true,
            name: self
                .prefs
                .ui_lang
                .t("editor_ui.default_new_preset_name")
                .to_owned(),
            size: size.canonical_ui(),
            district,
            renovation_row_id: 0,
            focus_name: true,
        };
    }

    pub fn open_save_as_modal(&mut self, current_name: &str) {
        self.modals.save_as_modal = SaveAsModalState {
            open: true,
            name: self
                .prefs
                .ui_lang
                .tf("editor_ui.save_as_copy_name", &[("name", current_name)]),
            focus_name: true,
        };
    }

    pub fn prompt_unsaved(&mut self, action: PendingUnsavedAction) {
        self.modals.unsaved_prompt = Some(action);
    }

    pub fn set_recovery_prompt(&mut self, entry: Option<RecoveryPromptState>) {
        self.modals.recovery_prompt = entry;
        self.modals.recovery_discard_confirm = false;
    }

    pub fn invalidate_trash_cache(&mut self) {
        self.presets.trash_needs_refresh = true;
    }

    pub fn has_open_modal(&self) -> bool {
        self.modals.controls_sheet_open
            || self.modals.unsaved_prompt.is_some()
            || self.modals.pending_size_change.is_some()
            || self.modals.quit_confirm_open
            || self.modals.options_modal_open
            || self.modals.new_preset_modal.open
            || self.modals.save_as_modal.open
    }

    pub fn dismiss_top_modal(&mut self) -> bool {
        if self.modals.controls_sheet_open {
            self.modals.controls_sheet_open = false;
            return true;
        }
        if self.modals.unsaved_prompt.take().is_some() {
            return true;
        }
        if self.modals.pending_size_change.take().is_some() {
            return true;
        }
        if self.modals.quit_confirm_open {
            self.modals.quit_confirm_open = false;
            return true;
        }
        if self.modals.save_as_modal.open {
            self.modals.save_as_modal.open = false;
            self.modals.save_as_modal.focus_name = true;
            return true;
        }
        if self.modals.new_preset_modal.open {
            self.modals.new_preset_modal.open = false;
            self.modals.new_preset_modal.focus_name = true;
            return true;
        }
        if self.prefs.capturing_keybind.take().is_some() {
            return true;
        }
        if self.modals.reset_settings_confirm {
            self.modals.reset_settings_confirm = false;
            return true;
        }
        if self.modals.options_modal_open {
            self.modals.options_modal_open = false;
            return true;
        }
        false
    }

    pub fn effective_right_tab(&self, has_debug_tab: bool) -> RightDockTab {
        if self.dock.right_tab == RightDockTab::DebugCompare && !has_debug_tab {
            RightDockTab::Scene
        } else {
            self.dock.right_tab
        }
    }
}
