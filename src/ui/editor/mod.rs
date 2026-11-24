pub mod catalog_drawer;
pub mod dye_picker;
pub mod fixtures_drawer;
pub mod icons;
pub mod inspector_panel;
pub mod options_modal;
pub mod outliner_drawer;
pub mod presets_drawer;
pub mod top_bar;
pub mod ui_prefs;

use std::path::Path;

use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Stroke, TextStyle,
    TextureId, Vec2,
};

use self::icons::{IconKind, frameless_icon_button, icon_text_full_width_button};
use crate::assets::env::WeatherCatalog;
use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::db::{EstateSummaryRow, FurnitureObjectData, StoredHouseInterior};
use crate::editor::EditorSession;
use crate::editor::document::{PlacedObject, PresetId, Transform3D};
use crate::editor::repo::{PresetRepository, PresetSort, TrashEntry};
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings};
use crate::renderer::RenderOptions;
use crate::scene::ids::{GroupId, HouseSize, HousingDistrict, ObjectId, ZoneScope};
use crate::ui::icon_atlas::IconAtlasCache;
use crate::window::arbitration::{EditTool, GhostState, WorkspaceMode};

pub(crate) const GLASS_PANEL_BG: Color32 = Color32::from_rgba_premultiplied(13, 16, 22, 224);
pub(crate) const GLASS_BAR_BG: Color32 = Color32::from_rgba_premultiplied(12, 14, 21, 234);
pub(crate) const GLASS_CARD_BG: Color32 = Color32::from_rgba_premultiplied(23, 28, 38, 210);
pub(crate) const GLASS_CARD_SELECTED: Color32 = Color32::from_rgba_premultiplied(32, 56, 86, 230);
pub(crate) const GLASS_BORDER: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 22);
pub(crate) const GLASS_ACCENT: Color32 = Color32::from_rgb(92, 178, 255);
pub(crate) const GLASS_AMBER: Color32 = Color32::from_rgb(245, 185, 76);
pub(crate) const GLASS_SOFT_ORANGE: Color32 = Color32::from_rgb(255, 134, 72);
pub(crate) const GLASS_DANGER: Color32 = Color32::from_rgb(235, 92, 92);
pub(crate) const GLASS_MUTED: Color32 = Color32::from_rgb(154, 164, 184);
pub(crate) const GLASS_TEXT: Color32 = Color32::from_rgb(232, 237, 246);
pub(crate) const GLASS_PLACEHOLDER: Color32 = Color32::from_rgba_premultiplied(38, 44, 58, 195);

pub const DEFAULT_FONT_SIZE_PX: f32 = 14.0;
pub const MIN_FONT_SIZE_PX: f32 = 11.0;
pub const MAX_FONT_SIZE_PX: f32 = 20.0;
pub const FONT_SIZE_PRESETS: [f32; 4] = [12.0, 14.0, 16.0, 18.0];
pub const UI_SCALE_PRESETS: [(Option<f32>, &str); 5] = [
    (None, "자동"),
    (Some(1.0), "100%"),
    (Some(1.15), "115%"),
    (Some(1.25), "125%"),
    (Some(1.5), "150%"),
];

pub fn clamp_font_size(px: f32) -> f32 {
    if px.is_finite() {
        px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX)
    } else {
        DEFAULT_FONT_SIZE_PX
    }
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

pub fn apply_font_size_to_context(ctx: &egui::Context, font_size_px: f32) {
    ctx.style_mut(|style| apply_font_size_to_style(style, font_size_px));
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
pub enum CatalogViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlinerFilter {
    #[default]
    All,
    Hidden,
    Locked,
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

    pub const fn label(self) -> &'static str {
        match self {
            Self::PlacementOrder => "배치순",
            Self::Kind => "종류순",
            Self::Category => "카테고리순",
            Self::HeightDesc => "높은순",
            Self::HeightAsc => "낮은순",
        }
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

    pub const fn label(self) -> &'static str {
        match self {
            Self::Display => "화면 · 창",
            Self::Graphics => "그래픽 · 품질",
            Self::Interface => "인터페이스",
            Self::CameraControls => "카메라 · 조작",
        }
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
    CloseApp,
    NewPreset,
    OpenPreset(PresetId),
    ImportJson,
    ImportWorldDb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryPromptState {
    pub preset_id: PresetId,
    pub preset_name: String,
    pub autosaved_at_unix: u64,
    pub object_count: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnvUiLocks {
    pub light_level: bool,
    pub eorzea_time: bool,
    pub weather: bool,
}

#[derive(Clone, Debug)]
pub struct NewPresetModalState {
    pub open: bool,
    pub name: String,
    pub size: HouseSize,
    pub district: HousingDistrict,
    pub renovation_row_id: u16,
}

impl Default for NewPresetModalState {
    fn default() -> Self {
        Self {
            open: false,
            name: "새 프리셋".to_owned(),
            size: HouseSize::Large,
            district: HousingDistrict::LavenderBeds,
            renovation_row_id: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SaveAsModalState {
    pub open: bool,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorldDbBrowserState {
    pub open: bool,
    pub db_path_label: String,
    pub estates: Vec<EstateSummaryRow>,
    pub search: String,
    pub selected_land_ident: Option<i64>,
    pub custom_name: String,
    pub error: Option<String>,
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
    pub favorite_filter_ids: Vec<u16>,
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
    pub view_mode: CatalogViewMode,
    pub(crate) cached_key: Option<CatalogFilterKey>,
    pub(crate) cached_indices: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct OutlinerDrawerState {
    pub search: String,
    pub filter: OutlinerFilter,
    pub sort: OutlinerSort,
    pub last_clicked_id: Option<ObjectId>,
}

#[derive(Clone, Debug, Default)]
pub struct FixturesDrawerState {
    pub floor_tab: FixtureFloorTab,
    pub picker_search: String,
    pub window_stain_search: String,
    pub door_stain_search: String,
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
    pub label_edit_id: Option<ObjectId>,
    pub label_buffer: String,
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
            label_edit_id: None,
            label_buffer: String::new(),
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
    pub bottom_tab: BottomDockTab,
    pub bottom_dock_open: bool,
    pub right_tab: RightDockTab,
    pub right_dock_open: bool,
    pub inspector_expanded: bool,
    pub inspector_pinned: bool,
    pub focus_catalog_search: bool,
    pub font_size_px: f32,
    pub(crate) prefs_loaded: bool,
    pub ui_scale_override: Option<f32>,
    pub favorite_stains: Vec<u8>,
    pub favorite_furniture: Vec<u16>,
    pub dye_fav_menu: Option<DyeFavMenuState>,
    pub catalog_fav_menu: Option<CatalogFavMenuState>,
    pub options_modal_open: bool,
    pub options_tab: OptionsTab,
    pub quit_confirm_open: bool,
    pub presets: PresetsDrawerState,
    pub catalog: CatalogDrawerState,
    pub outliner: OutlinerDrawerState,
    pub fixtures: FixturesDrawerState,
    pub inspector: InspectorPanelState,
    pub new_preset_modal: NewPresetModalState,
    pub save_as_modal: SaveAsModalState,
    pub world_db_browser: WorldDbBrowserState,
    pub unsaved_prompt: Option<PendingUnsavedAction>,
    pub recovery_prompt: Option<RecoveryPromptState>,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorUiState {
    pub fn new() -> Self {
        Self {
            bottom_tab: BottomDockTab::Catalog,
            bottom_dock_open: true,
            right_tab: RightDockTab::Scene,
            right_dock_open: true,
            inspector_expanded: false,
            inspector_pinned: false,
            focus_catalog_search: false,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            prefs_loaded: false,
            ui_scale_override: None,
            favorite_stains: Vec::new(),
            favorite_furniture: Vec::new(),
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
            outliner: OutlinerDrawerState::default(),
            fixtures: FixturesDrawerState::default(),
            inspector: InspectorPanelState::default(),
            new_preset_modal: NewPresetModalState::default(),
            save_as_modal: SaveAsModalState::default(),
            world_db_browser: WorldDbBrowserState::default(),
            unsaved_prompt: None,
            recovery_prompt: None,
        }
    }

    pub fn set_font_size_px(&mut self, px: f32) {
        self.font_size_px = clamp_font_size(px);
    }

    pub fn to_ui_prefs(&self) -> ui_prefs::UiPreferences {
        ui_prefs::UiPreferences {
            font_size_px: clamp_font_size(self.font_size_px),
            ui_scale_override: self.ui_scale_override,
            favorite_stains: ui_prefs::sanitize_favorite_stains(self.favorite_stains.clone()),
            favorite_furniture: ui_prefs::sanitize_favorite_furniture(
                self.favorite_furniture.clone(),
            ),
        }
    }

    pub fn toggle_favorite_stain(&mut self, stain_id: u8, presets_root: &Path) {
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
        ui_prefs::save_ui_prefs(presets_root, &self.to_ui_prefs());
    }

    pub fn toggle_favorite_furniture(&mut self, catalog_id: u16, presets_root: &Path) {
        if catalog_id == 0 {
            return;
        }
        if let Some(pos) = self
            .favorite_furniture
            .iter()
            .position(|&id| id == catalog_id)
        {
            self.favorite_furniture.remove(pos);
        } else {
            self.favorite_furniture.push(catalog_id);
            self.favorite_furniture =
                ui_prefs::sanitize_favorite_furniture(std::mem::take(&mut self.favorite_furniture));
        }
        ui_prefs::save_ui_prefs(presets_root, &self.to_ui_prefs());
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

    pub fn open_new_preset_modal(&mut self, size: HouseSize, district: HousingDistrict) {
        self.new_preset_modal = NewPresetModalState {
            open: true,
            name: "새 프리셋".to_owned(),
            size,
            district,
            renovation_row_id: 0,
        };
    }

    pub fn open_save_as_modal(&mut self, current_name: &str) {
        self.save_as_modal = SaveAsModalState {
            open: true,
            name: format!("{current_name} (사본)"),
        };
    }

    pub fn open_world_db_browser(&mut self, db_path_label: String, estates: Vec<EstateSummaryRow>) {
        self.world_db_browser = WorldDbBrowserState {
            open: true,
            db_path_label,
            estates,
            search: String::new(),
            selected_land_ident: None,
            custom_name: String::new(),
            error: None,
        };
    }

    pub fn set_world_db_error(&mut self, msg: String) {
        self.world_db_browser.open = true;
        self.world_db_browser.error = Some(msg);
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
            || self.quit_confirm_open
            || self.options_modal_open
            || self.new_preset_modal.open
            || self.save_as_modal.open
            || self.world_db_browser.open
    }

    pub fn dismiss_top_modal(&mut self) -> bool {
        if self.unsaved_prompt.take().is_some() {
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
        if self.world_db_browser.open {
            self.world_db_browser.open = false;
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

pub struct EditorUiContext<'a> {
    pub session: &'a EditorSession,
    pub repo: &'a PresetRepository,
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
    pub options: &'a RenderOptions,
    pub weather_catalog: &'a WeatherCatalog,
    pub env_locks: EnvUiLocks,
    pub show_light_helpers: bool,
    pub show_snap_grid: bool,
    pub dpi_scale: f32,
    pub status_toast: Option<&'a str>,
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
    SetUiScale(Option<f32>),
    RequestExitApp,
    ConfirmQuitApp,

    // History
    Undo,
    Redo,

    // Quick Env
    SetLightLevel(u8),
    SetEorzeaHour(f32),
    SetWeatherId(u16),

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
    BrowseWorldDbFile,
    ImportWorldDbEstate {
        land_ident: i64,
        name_override: Option<String>,
    },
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
        catalog_id: u16,
        item_id: u32,
    },
    CancelPlacementGhost,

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
    ToggleObjectLocked {
        id: ObjectId,
        locked: bool,
    },
    UnhideAll,
    SetObjectLabel {
        id: ObjectId,
        label: String,
    },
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

    // Fixtures & Shell
    SetRenovation {
        renovation_row_id: u16,
    },
    SetShellSizeDistrict {
        size: HouseSize,
        district: HousingDistrict,
    },
    SetInteriorFixtures {
        fixtures: Box<StoredHouseInterior>,
    },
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
    if data.mode == WorkspaceMode::View {
        return EditorUiOutput {
            commands: Vec::new(),
            viewport_rect: ctx.screen_rect(),
        };
    }

    state.font_size_px = clamp_font_size(state.font_size_px);
    apply_font_size_to_context(ctx, state.font_size_px);

    let mut commands = Vec::new();

    egui::TopBottomPanel::top("mp_editor_top_bar")
        .exact_height(top_bar_height(state.font_size_px))
        .frame(bar_frame())
        .show(ctx, |ui| {
            top_bar::draw_top_bar(ui, state, data, &mut commands);
        });

    draw_right_dock(
        ctx,
        state,
        data,
        &mut commands,
        draw_render_tab,
        draw_debug_tab,
    );

    draw_bottom_dock(ctx, state, data, &mut commands);

    let viewport_rect = ctx.available_rect();
    draw_viewport_overlays(ctx, viewport_rect, state, data, &mut commands);
    presets_drawer::draw_modals(ctx, state, data, &mut commands);

    EditorUiOutput {
        commands,
        viewport_rect,
    }
}

fn draw_constrained_panel(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    let avail = ui.available_size();
    let (_, exact_rect) = ui.allocate_space(avail);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(exact_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    child.set_max_width(exact_rect.width());
    child.set_max_height(exact_rect.height());
    child.set_clip_rect(child.clip_rect().intersect(exact_rect));
    add_contents(&mut child);
}

fn draw_right_dock(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) {
    if !state.right_dock_open {
        egui::SidePanel::right("mp_editor_right_dock_collapsed")
            .exact_width(28.0)
            .resizable(false)
            .frame(collapsed_rail_frame())
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    if frameless_icon_button(
                        ui,
                        IconKind::ChevronLeft,
                        Vec2::splat(22.0),
                        GLASS_TEXT,
                        true,
                        "우측 패널 펼치기 (Ctrl+3)",
                    )
                    .clicked()
                    {
                        state.right_dock_open = true;
                    }
                });
            });
        return;
    }

    let font_extra = (state.font_size_px - DEFAULT_FONT_SIZE_PX).max(0.0) * 10.0;
    let has_debug = draw_debug_tab.is_some();
    egui::SidePanel::right("mp_editor_right_dock")
        .default_width(316.0 + font_extra)
        .width_range((276.0 + font_extra * 0.6)..=(460.0 + font_extra * 1.5))
        .frame(panel_frame())
        .show(ctx, |ui| {
            draw_constrained_panel(ui, |ui| {
                draw_right_dock_tab_bar(ui, state, has_debug);
                ui.separator();
                draw_right_dock_body(ui, state, data, commands, draw_render_tab, draw_debug_tab);
            });
        });
}

fn draw_right_dock_tab_bar(ui: &mut egui::Ui, state: &mut EditorUiState, has_debug: bool) {
    let active = state.effective_right_tab(has_debug);
    let row_h = (state.font_size_px + 8.0).round().clamp(22.0, 28.0);
    let avail_w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 4.0;
            if draw_dock_tab_button(
                ui,
                active == RightDockTab::Scene,
                "배치 · 속성",
                row_h,
                false,
                "배치 목록 및 선택 속성 (Ctrl+3)",
            )
            .clicked()
            {
                state.select_right_tab(RightDockTab::Scene);
            }
            if draw_dock_tab_button(
                ui,
                active == RightDockTab::Atmosphere,
                "환경",
                row_h,
                false,
                "씬 환경 · 포토 (Ctrl+5)",
            )
            .clicked()
            {
                state.select_right_tab(RightDockTab::Atmosphere);
            }
            if has_debug
                && draw_dock_tab_button(
                    ui,
                    active == RightDockTab::DebugCompare,
                    "A/B",
                    row_h,
                    true,
                    "A/B 비교 도구",
                )
                .clicked()
            {
                state.select_tab(LeftDrawerTab::DebugCompare);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if frameless_icon_button(
                    ui,
                    IconKind::ChevronRight,
                    Vec2::splat(row_h),
                    GLASS_MUTED,
                    true,
                    "우측 패널 접기",
                )
                .clicked()
                {
                    state.right_dock_open = false;
                }
            });
        },
    );
}

fn draw_right_dock_body(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) {
    let active = state.effective_right_tab(draw_debug_tab.is_some());
    match active {
        RightDockTab::Scene => draw_scene_right_body(ui, state, data, commands),
        RightDockTab::Atmosphere => {
            draw_render_drawer_header(ui);
            egui::ScrollArea::vertical()
                .id_salt("mp_render_tab_scroll")
                .auto_shrink([false, false])
                .show(ui, draw_render_tab);
        }
        RightDockTab::DebugCompare => {
            if let Some(draw_dbg) = draw_debug_tab {
                egui::ScrollArea::vertical()
                    .id_salt("mp_ab_tab_scroll")
                    .auto_shrink([false, false])
                    .show(ui, draw_dbg);
            } else {
                draw_scene_right_body(ui, state, data, commands);
            }
        }
    }
}

fn draw_scene_right_body(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let show_inspector = !data.session.selection.is_empty() || state.inspector_pinned;
    if !show_inspector {
        outliner_drawer::draw_outliner_drawer(ui, state, data, commands);
        return;
    }

    if state.inspector_expanded {
        if icon_text_full_width_button(
            ui,
            false,
            IconKind::ChevronLeft,
            "배치 목록 함께 보기",
            GLASS_ACCENT,
            "배치 목록과 선택 속성 분할 보기로 돌아가기",
        )
        .clicked()
        {
            state.inspector_expanded = false;
        }
        ui.add_space(4.0);
        inspector_panel::draw_inspector_panel(ui, state, data, commands);
        return;
    }

    let avail = ui.available_size();
    let sep_space = 10.0;
    let max_top = (avail.y - 190.0 - sep_space).max(90.0);
    let min_top = 150.0f32.min(max_top);
    let top_h = (avail.y * 0.42).clamp(min_top, max_top);

    let (_, top_rect) = ui.allocate_space(Vec2::new(avail.x, top_h));
    let mut top_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(top_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    top_ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    top_ui.set_max_width(top_rect.width());
    top_ui.set_max_height(top_rect.height());
    top_ui.set_clip_rect(top_ui.clip_rect().intersect(top_rect));
    outliner_drawer::draw_outliner_drawer(&mut top_ui, state, data, commands);

    ui.separator();

    let bot_h = ui.available_height().max(40.0);
    let (_, bot_rect) = ui.allocate_space(Vec2::new(avail.x, bot_h));
    let mut bot_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bot_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    bot_ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    bot_ui.set_max_width(bot_rect.width());
    bot_ui.set_max_height(bot_rect.height());
    bot_ui.set_clip_rect(bot_ui.clip_rect().intersect(bot_rect));
    inspector_panel::draw_inspector_panel(&mut bot_ui, state, data, commands);
}

fn draw_bottom_dock(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if !state.bottom_dock_open || state.bottom_tab != BottomDockTab::Catalog {
        state.catalog_fav_menu = None;
    }

    if !state.bottom_dock_open {
        let bar_h = top_bar_height(state.font_size_px).min(34.0);
        egui::TopBottomPanel::bottom("mp_editor_bottom_dock_collapsed")
            .exact_height(bar_h)
            .resizable(false)
            .frame(collapsed_bar_frame())
            .show(ctx, |ui| {
                draw_bottom_dock_collapsed_bar(ui, state);
            });
        return;
    }

    let font_extra = (state.font_size_px - DEFAULT_FONT_SIZE_PX).max(0.0) * 10.0;
    egui::TopBottomPanel::bottom("mp_editor_bottom_dock")
        .resizable(true)
        .default_height(268.0 + font_extra * 0.8)
        .height_range((200.0 + font_extra * 0.6)..=(480.0 + font_extra * 1.5))
        .frame(panel_frame())
        .show(ctx, |ui| {
            draw_constrained_panel(ui, |ui| {
                draw_bottom_dock_tab_bar(ui, state);
                ui.separator();
                match state.bottom_tab {
                    BottomDockTab::Catalog => {
                        catalog_drawer::draw_catalog_drawer(ui, state, data, commands);
                    }
                    BottomDockTab::Fixtures => {
                        fixtures_drawer::draw_fixtures_drawer(ui, state, data, commands);
                    }
                    BottomDockTab::Presets => {
                        presets_drawer::draw_presets_drawer(ui, state, data, commands);
                    }
                }
            });
        });
}

fn draw_bottom_dock_tab_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let row_h = (state.font_size_px + 8.0).round().clamp(22.0, 28.0);
    let avail_w = ui.available_width();
    let tabs = [
        (
            BottomDockTab::Catalog,
            "카탈로그",
            "가구 카탈로그 (Ctrl+2 / Ctrl+F)",
        ),
        (
            BottomDockTab::Fixtures,
            "내장재",
            "내장재 · 리노베이션 (Ctrl+4)",
        ),
        (BottomDockTab::Presets, "프리셋", "프리셋 관리 (Ctrl+1)"),
    ];
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tab, label, tip) in tabs {
                if draw_dock_tab_button(ui, state.bottom_tab == tab, label, row_h, false, tip)
                    .clicked()
                {
                    state.toggle_bottom_tab(tab);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if frameless_icon_button(
                    ui,
                    IconKind::ChevronDown,
                    Vec2::splat(row_h),
                    GLASS_MUTED,
                    true,
                    "하단 패널 접기",
                )
                .clicked()
                {
                    state.bottom_dock_open = false;
                }
            });
        },
    );
}

fn draw_bottom_dock_collapsed_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let row_h = ui.available_height().clamp(20.0, 28.0);
    let avail_w = ui.available_width();
    let tabs = [
        (
            BottomDockTab::Catalog,
            "카탈로그",
            "가구 카탈로그 펼치기 (Ctrl+2 / Ctrl+F)",
        ),
        (
            BottomDockTab::Fixtures,
            "내장재",
            "내장재 · 리노베이션 펼치기 (Ctrl+4)",
        ),
        (
            BottomDockTab::Presets,
            "프리셋",
            "프리셋 관리 펼치기 (Ctrl+1)",
        ),
    ];
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tab, label, tip) in tabs {
                if draw_dock_tab_button(ui, false, label, row_h, false, tip).clicked() {
                    state.select_bottom_tab(tab);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if frameless_icon_button(
                    ui,
                    IconKind::ChevronUp,
                    Vec2::splat(row_h),
                    GLASS_TEXT,
                    true,
                    "하단 패널 펼치기",
                )
                .clicked()
                {
                    state.bottom_dock_open = true;
                }
            });
        },
    );
}

fn draw_dock_tab_button(
    ui: &mut egui::Ui,
    active: bool,
    label: &str,
    height: f32,
    accent_amber: bool,
    tooltip: &str,
) -> egui::Response {
    let accent = if accent_amber {
        GLASS_AMBER
    } else {
        GLASS_ACCENT
    };
    let fill = if active {
        GLASS_CARD_SELECTED
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if active { accent } else { GLASS_MUTED };
    let stroke = if active {
        Stroke::new(1.0, accent)
    } else {
        Stroke::new(1.0, Color32::TRANSPARENT)
    };
    let text = if active {
        RichText::new(label).strong().color(text_color)
    } else {
        RichText::new(label).color(text_color)
    };
    let btn = egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(0.0, height));
    ui.add(btn).on_hover_text(tooltip)
}

fn draw_render_drawer_header(ui: &mut egui::Ui) {
    ui.strong("씬 환경 · 포토");
    ui.separator();
}

pub(crate) fn draw_font_size_controls(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    repo_root: &Path,
    show_slider: bool,
) {
    let mut next_px = clamp_font_size(state.font_size_px);
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.small("글꼴 크기:");
        if ui
            .add_enabled(next_px > MIN_FONT_SIZE_PX, egui::Button::new("-").small())
            .on_hover_text("글꼴 크기 축소")
            .clicked()
        {
            next_px = clamp_font_size((next_px - 1.0).round());
            changed = true;
        }
        if show_slider {
            if ui
                .add(
                    egui::Slider::new(&mut next_px, MIN_FONT_SIZE_PX..=MAX_FONT_SIZE_PX)
                        .step_by(1.0)
                        .suffix("px"),
                )
                .changed()
            {
                changed = true;
            }
        } else {
            ui.label(
                RichText::new(format!("{:.0}px", next_px))
                    .strong()
                    .color(GLASS_TEXT),
            );
        }
        if ui
            .add_enabled(next_px < MAX_FONT_SIZE_PX, egui::Button::new("+").small())
            .on_hover_text("글꼴 크기 확대")
            .clicked()
        {
            next_px = clamp_font_size((next_px + 1.0).round());
            changed = true;
        }
    });

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for preset in FONT_SIZE_PRESETS {
            let selected = (next_px - preset).abs() < 0.25;
            if ui
                .selectable_label(selected, format!("{preset:.0}"))
                .clicked()
            {
                next_px = preset;
                changed = true;
            }
        }
    });

    if changed {
        state.set_font_size_px(next_px);
        apply_font_size_to_context(ui.ctx(), state.font_size_px);
        ui_prefs::save_ui_prefs(repo_root, &state.to_ui_prefs());
    }
}

pub(crate) fn draw_ui_scale_controls(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    repo_root: &Path,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.small("UI 배율:");
        for (val, label) in UI_SCALE_PRESETS {
            let selected = match (state.ui_scale_override, val) {
                (None, None) => true,
                (Some(a), Some(b)) => (a - b).abs() < 0.01,
                _ => false,
            };
            if ui.selectable_label(selected, label).clicked() {
                state.ui_scale_override = val;
                commands.push(EditorUiCommand::SetUiScale(val));
                ui_prefs::save_ui_prefs(repo_root, &state.to_ui_prefs());
            }
        }
    });
}

fn draw_viewport_overlays(
    ctx: &egui::Context,
    viewport_rect: Rect,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if let Some(recovery) = state.recovery_prompt.clone() {
        draw_recovery_banner(ctx, viewport_rect, &recovery, state, commands);
    }
    if let Some(ghost) = data.active_ghost {
        draw_ghost_hint_pill(ctx, viewport_rect, ghost, data, commands);
    }
    if let Some(toast) = data.status_toast
        && !toast.is_empty()
    {
        draw_status_toast(ctx, viewport_rect, toast);
    }
}

fn draw_recovery_banner(
    ctx: &egui::Context,
    viewport_rect: Rect,
    recovery: &RecoveryPromptState,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let pos = Pos2::new(viewport_rect.center().x, viewport_rect.top() + 10.0);
    egui::Area::new(egui::Id::new("mp_recovery_banner"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_AMBER).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        GLASS_AMBER,
                        format!(
                            "자동 저장 복구본 발견: '{}' ({}개 가구)",
                            recovery.preset_name, recovery.object_count
                        ),
                    );
                    if ui.small_button("복구").clicked() {
                        commands.push(EditorUiCommand::RestoreRecovery(recovery.preset_id.clone()));
                        state.recovery_prompt = None;
                    }
                    if ui.small_button("무시").clicked() {
                        commands.push(EditorUiCommand::DiscardRecovery(recovery.preset_id.clone()));
                        state.recovery_prompt = None;
                    }
                });
            });
        });
}

fn draw_ghost_hint_pill(
    ctx: &egui::Context,
    viewport_rect: Rect,
    ghost: GhostState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let item_name = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, ghost.catalog_id as u16))
        .map(|e| e.name.as_str())
        .unwrap_or("가구");
    let snap_label = if ghost.surface_snap {
        "표면 스냅"
    } else {
        "자유 높이"
    };
    let yaw_deg = ghost.yaw_rad.to_degrees();
    let pos = Pos2::new(viewport_rect.center().x, viewport_rect.bottom() - 14.0);
    egui::Area::new(egui::Id::new("mp_ghost_hint_pill"))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_ACCENT).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(GLASS_ACCENT, format!("배치 중: {item_name}"));
                    ui.separator();
                    ui.small(format!(
                        "각도 {yaw_deg:.0}° · 높이 {:.2} · {snap_label}",
                        ghost.elev_y
                    ));
                    ui.separator();
                    ui.small("R 회전 · Shift 연속배치 · Alt+휠 높이 · Esc 취소");
                    if ui.small_button("취소").clicked() {
                        commands.push(EditorUiCommand::CancelPlacementGhost);
                    }
                });
            });
        });
}

fn draw_status_toast(ctx: &egui::Context, viewport_rect: Rect, toast: &str) {
    let pos = Pos2::new(viewport_rect.right() - 14.0, viewport_rect.bottom() - 14.0);
    egui::Area::new(egui::Id::new("mp_status_toast"))
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(pos)
        .interactable(false)
        .show(ctx, |ui| {
            pill_frame(GLASS_BORDER).show(ui, |ui| {
                ui.colored_label(GLASS_TEXT, toast);
            });
        });
}

pub(crate) fn bar_frame() -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(Margin::symmetric(8, 4))
}

pub(crate) fn collapsed_bar_frame() -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(Margin::symmetric(8, 2))
}

pub(crate) fn collapsed_rail_frame() -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(Margin::symmetric(2, 4))
}

pub(crate) fn panel_frame() -> Frame {
    Frame::new()
        .fill(GLASS_PANEL_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(Margin::same(8))
}

pub(crate) fn card_frame(selected: bool) -> Frame {
    Frame::new()
        .fill(if selected {
            GLASS_CARD_SELECTED
        } else {
            GLASS_CARD_BG
        })
        .stroke(Stroke::new(
            1.0,
            if selected { GLASS_ACCENT } else { GLASS_BORDER },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 5))
}

pub(crate) fn pill_frame(border: Color32) -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 6))
}

pub(crate) fn modal_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_premultiplied(16, 20, 29, 246))
        .stroke(Stroke::new(1.0, GLASS_ACCENT.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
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
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), GLASS_PLACEHOLDER);
    if icon_id != 0
        && let Some(uv) = atlas.request_uv(icon_id, frame_index)
    {
        painter.image(tex_id, rect, uv, Color32::WHITE);
    } else {
        let dot_r = (size.x.min(size.y) * 0.14).max(2.0);
        painter.circle_filled(
            rect.center(),
            dot_r,
            Color32::from_rgba_premultiplied(120, 134, 158, 90),
        );
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, GLASS_BORDER),
        egui::StrokeKind::Inside,
    );
    rect
}

pub(crate) fn resolve_object_name(
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
) -> String {
    if !obj.label.trim().is_empty() {
        return obj.label.clone();
    }
    if let Some(entry) = catalog.and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
        && !entry.name.is_empty()
    {
        return entry.name.clone();
    }
    format!("가구 #{}", obj.catalog_id)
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

pub(crate) fn house_size_label(size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => "소형 (S)",
        HouseSize::Medium => "중형 (M)",
        HouseSize::Large => "대형 (L)",
        HouseSize::Apartment => "아파트 (Apt)",
        HouseSize::FcRoom => "개인실 (FC)",
    }
}

pub(crate) fn district_label(district: HousingDistrict) -> &'static str {
    match district {
        HousingDistrict::Mist => "안개빛 마을",
        HousingDistrict::LavenderBeds => "라벤더 안식처",
        HousingDistrict::Goblet => "하늘잔 마루",
        HousingDistrict::Shirogane => "시로가네",
        HousingDistrict::Empyreum => "엠피레움",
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
