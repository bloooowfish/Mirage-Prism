#[path = "../drawer_matrix.rs"]
mod drawer_matrix;
#[path = "../ward_plot_edits.rs"]
mod ward_plot_edits;

mod catalog;
mod controls_sheet;
mod designs_presets_theme;
mod dye_picker;
mod fixtures_and_ward;
mod helpers;
mod hud_and_dock_layout;
mod inspector_and_switches;
mod matrix_and_zero_clip;
mod options_and_keybinds;
mod outliner_groups;
mod outliner_rows;
mod picker_flyouts;
mod top_bar_and_scroll;
mod validation_and_gizmo;
mod workspace_and_prefs;

pub(super) use designs_presets_theme::sample_design_summaries;
pub(super) use helpers::*;
pub(super) use hud_and_dock_layout::{
    assert_floating_hud_disjoint, run_dock_layout_measured, run_hud_with_debug_frames,
};
pub(super) use matrix_and_zero_clip::MatrixCase;

pub(super) use std::fs;
pub(super) use std::path::PathBuf;
pub(super) use std::sync::atomic::{AtomicU64, Ordering};

pub(super) use egui::{
    Color32, FontFamily, FontId, Pos2, RawInput, Rect, TextStyle, TextureId, Vec2,
};

pub(super) use crate::assets::env::WeatherCatalog;
pub(super) use crate::assets::exd_fast::ExhLang;
pub(super) use crate::catalog::search::{CatalogQuery, CatalogSort, fold_text, search_furniture};
pub(super) use crate::catalog::types::{
    CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior, StainEntry,
};
pub(super) use crate::catalog::{CatalogLoadState, HousingCatalog};
pub(super) use crate::housing_scene::ids::{
    GroupId, HouseSize, HousingDistrict, ObjectId, ZoneScope,
};
pub(super) use crate::i18n::UiLanguage;
pub(super) use crate::scene::camera::Camera;
pub(super) use crate::scene::render_types::RenderOptions;
pub(super) use crate::settings::WheelMode;
pub(super) use crate::ui::editor::catalog_drawer::{
    CATALOG_GRID_SPACING, CatalogLangChoices, CatalogTileFlags, catalog_grid_columns,
    catalog_grid_tile_height, catalog_role_label, catalog_sort_label, draw_catalog_grid_entries,
    draw_catalog_toolbar_measured, draw_grid_tile,
};
pub(super) use crate::ui::editor::designs_drawer::draw_designs_drawer;
pub(super) use crate::ui::editor::dye_picker::{
    DyePickerEnv, DyeSearchSlot, collect_favorite_entries_with, draw_stain_swatch_popover,
    shade_group_label, stain_color32, stain_display_name, stain_display_name_for,
};
pub(super) use crate::ui::editor::fixtures_drawer::{draw_fixtures_drawer, floors_for_size};
pub(super) use crate::ui::editor::floating_hud::{FloatingHudRects, draw_floating_hud_measured};
pub(super) use crate::ui::editor::icons::{IconKind, paint_icon, role_icon_kind};
pub(super) use crate::ui::editor::inspector_panel::draw_inspector_panel;
pub(super) use crate::ui::editor::options_modal::{
    OptionsDisplayInfo, OptionsModalArgs, draw_options_modal,
};
pub(super) use crate::ui::editor::outliner_drawer::{
    GroupRowMeta, OUTLINER_ROW_SPACING_Y, OutlinerLayoutRects, OutlinerRow, RowActionTarget,
    build_outliner_rows, compute_centered_scroll_offset, compute_row_action_target, draw_group_row,
    draw_object_row, draw_outliner_drawer_measured, outliner_row_height, sort_object_indices_with,
};
pub(super) use crate::ui::editor::ui_prefs::{
    MAX_FAVORITE_FURNITURE, MAX_FAVORITE_STAINS, UiPreferences, load_ui_prefs, prefs_path,
    save_ui_prefs,
};
pub(super) use crate::ui::editor::validation_text::{
    format_object_issues_tooltip, format_report_summary_tooltip, format_validation_issue,
};
pub(super) use crate::ui::editor::{
    AppearanceCmd, BottomDockTab, CatalogCmd, CatalogFavMenuState, DEFAULT_FONT_SIZE_PX,
    DEFAULT_UI_SCALE_OVERRIDE, DebugTabDrawer, DesignCmd, DyeFavMenuState, EditorUiCommand,
    EditorUiContext, EditorUiState, FixtureFloorTab, LeftDrawerTab, MAX_FONT_SIZE_PX,
    MIN_FONT_SIZE_PX, OptionsTab, OutlinerDrawerState, OutlinerFilter, OutlinerSort,
    PendingUnsavedAction, PresetCmd, RecoveryPromptState, RightDockTab, SelectionCmd, TransformCmd,
    UI_SCALE_PRESETS, WorkspaceCmd, apply_font_size_to_context, apply_font_size_to_style,
    apply_panel_compact_style, clamp_font_size, draw_editor_workspace, small_font_size,
    top_bar_height,
};
pub(super) use crate::ui::icon_atlas::{ICON_ATLAS_USER_ID, IconAtlasCache};
pub(super) use crate::ui::panels::{
    RenderDrawerArgs, RenderDrawerFrame, SyncUiLocks, draw_render_drawer,
};
pub(super) use crate::ui::{UiActions, build_ui_font_definitions};
pub(super) use mirage_housing::editor::EditorSession;
pub(super) use mirage_housing::editor::designs::DesignSummary;
pub(super) use mirage_housing::editor::document::{
    ObjectGroup, PlacedObject, PresetDocument, PresetId, Transform3D,
};
pub(super) use mirage_housing::editor::modes::{EditTool, GhostState, WorkspaceMode};
pub(super) use mirage_housing::editor::repo::PresetRepository;
pub(super) use mirage_housing::editor::selection::SelectionMode;
pub(super) use mirage_housing::editor::transforms::{CoordSpace, SnapSettings};
pub(super) use mirage_housing::editor::validation::{
    ObjectValidation, SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationReport,
    ValidationSeverity,
};
