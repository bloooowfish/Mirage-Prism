#[path = "drawer_matrix.rs"]
mod drawer_matrix;
#[path = "ward_plot_edits.rs"]
mod ward_plot_edits;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Color32, FontFamily, FontId, Pos2, RawInput, Rect, TextStyle, TextureId, Vec2};

use crate::assets::env::WeatherCatalog;
use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogQuery, CatalogSort, fold_text, search_furniture};
use crate::catalog::types::{
    CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior, StainEntry,
};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::housing_scene::ids::{GroupId, HouseSize, HousingDistrict, ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use crate::scene::camera::Camera;
use crate::scene::render_types::RenderOptions;
use crate::settings::WheelMode;
use crate::ui::editor::catalog_drawer::{
    CATALOG_GRID_SPACING, CatalogLangChoices, CatalogTileFlags, catalog_grid_columns,
    catalog_grid_tile_height, catalog_role_label, catalog_sort_label, draw_catalog_grid_entries,
    draw_catalog_toolbar_measured, draw_grid_tile,
};
use crate::ui::editor::designs_drawer::draw_designs_drawer;
use crate::ui::editor::dye_picker::{
    DyePickerEnv, DyeSearchSlot, collect_favorite_entries_with, draw_stain_swatch_popover,
    shade_group_label, stain_color32, stain_display_name,
};
use crate::ui::editor::fixtures_drawer::{draw_fixtures_drawer, floors_for_size};
use crate::ui::editor::floating_hud::{FloatingHudRects, draw_floating_hud_measured};
use crate::ui::editor::icons::{IconKind, paint_icon, role_icon_kind};
use crate::ui::editor::inspector_panel::draw_inspector_panel;
use crate::ui::editor::options_modal::{OptionsDisplayInfo, OptionsModalArgs, draw_options_modal};
use crate::ui::editor::outliner_drawer::{
    GroupRowMeta, OUTLINER_ROW_SPACING_Y, OutlinerLayoutRects, OutlinerRow, RowActionTarget,
    build_outliner_rows, compute_centered_scroll_offset, compute_row_action_target, draw_group_row,
    draw_object_row, draw_outliner_drawer_measured, outliner_row_height, sort_object_indices_with,
};
use crate::ui::editor::ui_prefs::{
    MAX_FAVORITE_FURNITURE, MAX_FAVORITE_STAINS, UiPreferences, load_ui_prefs, prefs_path,
    save_ui_prefs,
};
use crate::ui::editor::validation_text::{
    format_object_issues_tooltip, format_report_summary_tooltip, format_validation_issue,
};
use crate::ui::editor::{
    BottomDockTab, CatalogFavMenuState, DEFAULT_FONT_SIZE_PX, DEFAULT_UI_SCALE_OVERRIDE,
    DebugTabDrawer, DyeFavMenuState, EditorUiCommand, EditorUiContext, EditorUiState,
    FixtureFloorTab, LeftDrawerTab, MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX, OptionsTab,
    OutlinerDrawerState, OutlinerFilter, OutlinerSort, PendingUnsavedAction, RecoveryPromptState,
    RightDockTab, UI_SCALE_PRESETS, apply_font_size_to_context, apply_font_size_to_style,
    apply_panel_compact_style, clamp_font_size, draw_editor_workspace, small_font_size,
    top_bar_height,
};
use crate::ui::icon_atlas::{ICON_ATLAS_USER_ID, IconAtlasCache};
use crate::ui::panels::{RenderDrawerArgs, RenderDrawerFrame, SyncUiLocks, draw_render_drawer};
use crate::ui::{UiActions, build_ui_font_definitions};
use mirage_housing::editor::EditorSession;
use mirage_housing::editor::designs::DesignSummary;
use mirage_housing::editor::document::{
    ObjectGroup, PlacedObject, PresetDocument, PresetId, Transform3D,
};
use mirage_housing::editor::modes::{EditTool, GhostState, WorkspaceMode};
use mirage_housing::editor::repo::PresetRepository;
use mirage_housing::editor::selection::SelectionMode;
use mirage_housing::editor::transforms::{CoordSpace, SnapSettings};
use mirage_housing::editor::validation::{
    ObjectValidation, SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationReport,
    ValidationSeverity,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepoDir(PathBuf);

impl TempRepoDir {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mirage_prism_ui_vm_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempRepoDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn drawer_switching_and_collapsing_invariants() {
    let mut state = EditorUiState::new();
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(!state.bottom_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Scene);
    assert!(state.right_dock_open);
    assert!(!state.inspector_collapsed);

    // Toggling catalog from startup default opens catalog overlay without disturbing right HUD
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(state.right_dock_open);

    // Clicking active bottom tab collapses overlay
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(!state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(state.right_dock_open);

    // Clicking another bottom tab re-opens overlay and switches tab
    state.toggle_tab(LeftDrawerTab::Presets);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Presets);

    state.select_tab(LeftDrawerTab::Fixtures);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Fixtures);

    // Focus catalog search always opens Bottom Overlay on Catalog and arms focus flag
    state.toggle_tab(LeftDrawerTab::Fixtures);
    assert!(!state.bottom_dock_open);
    state.focus_catalog_search();
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(state.focus_catalog_search);

    // Right dock routing via Outliner / RenderCam / DebugCompare
    state.toggle_tab(LeftDrawerTab::Outliner);
    assert!(!state.right_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Scene);

    state.toggle_tab(LeftDrawerTab::RenderCam);
    assert!(state.right_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Atmosphere);

    // DebugCompare falls back cleanly to Scene when no debug closure is provided
    state.select_tab(LeftDrawerTab::DebugCompare);
    assert_eq!(state.effective_right_tab(true), RightDockTab::DebugCompare);
    assert_eq!(state.effective_right_tab(false), RightDockTab::Scene);
}

#[test]
fn floating_rail_and_esc_overlay_dismissal_invariants() {
    let mut state = EditorUiState::new();
    assert!(!state.bottom_dock_open);

    // Category launcher role toggle: open role -> switch role -> click active role closes overlay
    state.toggle_catalog_role(CatalogRole::Lighting);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(!state.catalog.favorites_only);
    assert_eq!(state.catalog.role, Some(CatalogRole::Lighting));

    state.toggle_catalog_role(CatalogRole::SeatingBeds);
    assert!(state.bottom_dock_open);
    assert_eq!(state.catalog.role, Some(CatalogRole::SeatingBeds));

    state.toggle_catalog_role(CatalogRole::SeatingBeds);
    assert!(!state.bottom_dock_open);

    // Favorites rail button toggles Catalog filtered to Favorites
    state.toggle_catalog_favorites();
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(state.catalog.favorites_only);
    assert_eq!(state.catalog.role, None);

    state.toggle_catalog_favorites();
    assert!(!state.bottom_dock_open);

    // Esc floating overlay dismissal priority: bottom overlay first, then non-Scene right panel
    state.select_right_tab(RightDockTab::Atmosphere);
    state.select_bottom_tab(BottomDockTab::Catalog);
    assert!(state.dismiss_floating_overlay());
    assert!(!state.bottom_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Atmosphere);

    assert!(state.dismiss_floating_overlay());
    assert_eq!(state.right_tab, RightDockTab::Scene);
    assert!(state.right_dock_open);

    assert!(!state.dismiss_floating_overlay());
}

#[test]
fn modal_lifecycle_and_dismiss_cascade() {
    let mut state = EditorUiState::new();
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

    state.options_modal_open = true;
    state.ui_lang = UiLanguage::Ko;
    state.open_new_preset_modal(HouseSize::Medium, HousingDistrict::Mist);
    state.open_save_as_modal("My House");
    state.quit_confirm_open = true;
    state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    assert!(state.has_open_modal());
    assert_eq!(state.save_as_modal.name, "My House (사본)");

    state.ui_lang = UiLanguage::En;
    state.open_save_as_modal("My House");
    assert_eq!(state.save_as_modal.name, "My House (Copy)");
    state.ui_lang = UiLanguage::Ja;
    state.open_save_as_modal("My House");
    assert_eq!(state.save_as_modal.name, "My House (コピー)");

    // Cascade order: unsaved -> quit_confirm -> save_as -> new_preset -> options
    assert!(state.dismiss_top_modal());
    assert!(state.unsaved_prompt.is_none());
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.quit_confirm_open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.save_as_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.new_preset_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.options_modal_open);
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

    // Context menu dismissal clears both dye and catalog favorite menus
    state.dye_fav_menu = Some(DyeFavMenuState {
        popup_salt: "s".to_owned(),
        stain_id: 5,
        pos: Pos2::ZERO,
    });
    state.catalog_fav_menu = Some(CatalogFavMenuState {
        scope: ZoneScope::Interior,
        catalog_id: 10,
        pos: Pos2::ZERO,
    });
    assert!(state.dismiss_context_menus());
    assert!(state.dye_fav_menu.is_none());
    assert!(state.catalog_fav_menu.is_none());
    assert!(!state.dismiss_context_menus());
}

#[test]
fn floors_gating_and_dye_metadata_helpers() {
    assert_eq!(
        floors_for_size(HouseSize::Apartment),
        &[FixtureFloorTab::Ground]
    );
    assert_eq!(
        floors_for_size(HouseSize::FcRoom),
        &[FixtureFloorTab::Ground]
    );
    assert_eq!(
        floors_for_size(HouseSize::Small),
        &[FixtureFloorTab::Ground, FixtureFloorTab::Cellar]
    );
    assert_eq!(
        floors_for_size(HouseSize::Medium),
        &[
            FixtureFloorTab::Ground,
            FixtureFloorTab::Top,
            FixtureFloorTab::Cellar
        ]
    );
    assert_eq!(
        floors_for_size(HouseSize::Large),
        &[
            FixtureFloorTab::Ground,
            FixtureFloorTab::Top,
            FixtureFloorTab::Cellar
        ]
    );

    assert_eq!(shade_group_label(2), "백 · 회 · 흑");
    assert_eq!(shade_group_label(10), "특수 · 메탈릭");
    assert_eq!(stain_display_name(0, None), "염색 없음");
    assert_eq!(stain_display_name(42, None), "염료 #42");
    assert_ne!(stain_color32(0, None), stain_color32(1, None));
}

#[test]
fn filter_state_and_command_invariants() {
    let mut state = EditorUiState::new();
    state.outliner.filter = OutlinerFilter::Locked;
    state.set_recovery_prompt(Some(RecoveryPromptState {
        preset_id: PresetId::new("test-house").expect("valid"),
        preset_name: "Test House".to_owned(),
        autosaved_at_unix: 1_700_000_000,
        object_count: 12,
    }));
    assert!(state.recovery_prompt.is_some());

    state.presets.trash_needs_refresh = false;
    state.invalidate_trash_cache();
    assert!(state.presets.trash_needs_refresh);

    let cmd_a = EditorUiCommand::ArmPlacementGhost {
        scope: ZoneScope::Interior,
        catalog_id: 101,
        item_id: 5001,
    };
    let cmd_b = cmd_a.clone();
    assert_eq!(cmd_a, cmd_b);
}

fn setup_test_session(tag: &str) -> (TempRepoDir, PresetRepository, EditorSession) {
    let tmp = TempRepoDir::new(tag);
    let mut repo = PresetRepository::open(tmp.0.clone()).expect("open repo");
    let doc = repo
        .create_blank(
            "Studio Test".to_owned(),
            HouseSize::Large,
            HousingDistrict::LavenderBeds,
            1_700_000_000,
        )
        .expect("create blank");
    let session = EditorSession::new(doc);
    (tmp, repo, session)
}

#[test]
fn headless_view_mode_is_zero_hud() {
    let (_tmp, repo, session) = setup_test_session("view");
    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();

    let mut view_rect = Rect::NOTHING;
    let mut view_cmds = Vec::new();
    let _ = egui_ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            let mut data = EditorUiContext {
                session: &session,
                repo: &repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 1,
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: true,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let out = draw_editor_workspace(ctx, &mut ui_state, &mut data, |_| {}, None);
            view_rect = out.viewport_rect;
            view_cmds = out.commands;
        },
    );
    assert_eq!(view_rect, screen);
    assert!(view_cmds.is_empty());
}

#[test]
fn headless_edit_mode_renders_all_tabs_and_inspector() {
    let (_tmp, repo, mut session) = setup_test_session("edit");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            2,
            1002,
            Transform3D {
                pos: [1.5, 0.0, -2.0],
                rotation_rad: 0.5,
            },
            200,
        )
        .expect("spawn 2");

    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.set_recovery_prompt(Some(RecoveryPromptState {
        preset_id: PresetDocument::default().meta.id,
        preset_name: "Recovered".to_owned(),
        autosaved_at_unix: 1_700_000_123,
        object_count: 2,
    }));

    let tabs = [
        LeftDrawerTab::Presets,
        LeftDrawerTab::Catalog,
        LeftDrawerTab::Outliner,
        LeftDrawerTab::Fixtures,
        LeftDrawerTab::RenderCam,
        LeftDrawerTab::DebugCompare,
    ];
    for (frame_idx, tab) in tabs.into_iter().enumerate() {
        ui_state.select_tab(tab);
        if frame_idx % 2 == 0 {
            session.select(&[id1], SelectionMode::Replace, true);
        } else {
            session.select(&[id1, id2], SelectionMode::Replace, true);
        }

        let mut edit_rect = Rect::NOTHING;
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame_idx as u64 + 2,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings {
                        grid_step: Some(0.25),
                        angle_step_deg: Some(15.0),
                        free_float: false,
                    },
                    active_ghost: Some(GhostState {
                        yaw_rad: 0.0,
                        elev_y: 0.0,
                        surface_snap: true,
                    }),
                    show_light_helpers: true,
                    show_snap_grid: true,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.25,
                    status_toast: Some(crate::ui::editor::StatusToast {
                        message: "Saved · Warning",
                        is_warning: true,
                    }),
                    gizmo_overlay: None,
                };
                let dbg: Option<DebugTabDrawer<'_>> = if tab == LeftDrawerTab::DebugCompare {
                    Some(Box::new(|ui: &mut egui::Ui| {
                        ui.label("AB Panel");
                    }))
                } else {
                    None
                };
                let out = draw_editor_workspace(
                    ctx,
                    &mut ui_state,
                    &mut data,
                    |ui| {
                        ui.label("Render Tab");
                    },
                    dbg,
                );
                edit_rect = out.viewport_rect;
            },
        );

        assert_eq!(edit_rect, screen);
    }
    // Headless render without user click must NOT persist ui_settings.json
    assert!(!prefs_path(repo.root()).exists());
}

#[test]
fn font_size_clamping_and_dynamic_text_styles() {
    assert_eq!(clamp_font_size(5.0), MIN_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(14.0), 14.0);
    assert_eq!(clamp_font_size(42.0), MAX_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(f32::NAN), DEFAULT_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(f32::INFINITY), DEFAULT_FONT_SIZE_PX);

    let mut state = EditorUiState::new();
    assert_eq!(state.font_size_px, DEFAULT_FONT_SIZE_PX);
    state.set_font_size_px(2.0);
    assert_eq!(state.font_size_px, MIN_FONT_SIZE_PX);
    state.set_font_size_px(99.0);
    assert_eq!(state.font_size_px, MAX_FONT_SIZE_PX);

    let ctx = egui::Context::default();
    let mut prev_bar_h = 0.0f32;
    for px in [11.0f32, 14.0, 16.0, 18.0, 20.0] {
        let mut style = egui::Style::default();
        apply_font_size_to_style(&mut style, px);
        assert_eq!(style.text_styles[&TextStyle::Body].size, px);
        assert_eq!(
            style.text_styles[&TextStyle::Body].family,
            FontFamily::Proportional
        );
        assert_eq!(style.text_styles[&TextStyle::Button].size, px);
        assert_eq!(
            style.text_styles[&TextStyle::Monospace].size,
            (px - 1.0).max(10.0)
        );
        assert_eq!(
            style.text_styles[&TextStyle::Monospace].family,
            FontFamily::Monospace
        );
        assert_eq!(
            style.text_styles[&TextStyle::Small].size,
            small_font_size(px)
        );
        assert_eq!(
            style.text_styles[&TextStyle::Heading].size,
            (px * 1.25).round()
        );

        apply_font_size_to_context(&ctx, px);
        assert_eq!(ctx.style().text_styles[&TextStyle::Body].size, px);

        let bar_h = top_bar_height(px);
        assert!(bar_h >= 36.0);
        assert!(bar_h >= prev_bar_h);
        prev_bar_h = bar_h;
    }

    let mut compact_style = egui::Style::default();
    apply_panel_compact_style(&mut compact_style, DEFAULT_FONT_SIZE_PX);
    assert!(compact_style.text_styles[&TextStyle::Small].size >= 11.0);
}

#[test]
fn ui_prefs_round_trip_and_corrupt_handling() {
    let tmp = TempRepoDir::new("ui_prefs");
    assert!(load_ui_prefs(&tmp.0).is_none());

    let prefs = UiPreferences {
        font_size_px: 17.0,
        ui_scale_override: Some(1.25),
        favorite_stains: vec![42, 7, 101],
        favorite_furniture: vec![1200, 42, 888],
    };
    save_ui_prefs(&tmp.0, &prefs);
    assert!(prefs_path(&tmp.0).exists());
    assert_eq!(load_ui_prefs(&tmp.0), Some(prefs));

    // Out-of-bounds values, zeros, duplicates, and >limit favorites are sanitized cleanly
    let mut noisy_favs = vec![0, 15, 3, 15, 0, 9];
    for id in 10..=100u8 {
        noisy_favs.push(id);
    }
    let mut noisy_furn = vec![0, 500, 12, 500, 0, 77];
    for id in 100..=500u16 {
        noisy_furn.push(id);
    }
    let extreme = UiPreferences {
        font_size_px: 99.0,
        ui_scale_override: Some(8.0),
        favorite_stains: noisy_favs,
        favorite_furniture: noisy_furn,
    };
    save_ui_prefs(&tmp.0, &extreme);
    let loaded = load_ui_prefs(&tmp.0).expect("load sanitized");
    assert_eq!(loaded.font_size_px, MAX_FONT_SIZE_PX);
    assert_eq!(loaded.ui_scale_override, Some(2.5));
    assert_eq!(loaded.favorite_stains.len(), MAX_FAVORITE_STAINS);
    assert_eq!(&loaded.favorite_stains[..4], &[15, 3, 9, 10]);
    assert!(!loaded.favorite_stains.contains(&0));
    assert_eq!(loaded.favorite_furniture.len(), MAX_FAVORITE_FURNITURE);
    assert_eq!(&loaded.favorite_furniture[..4], &[500, 12, 77, 100]);
    assert!(!loaded.favorite_furniture.contains(&0));

    // Legacy JSON without `favorite_stains` / `favorite_furniture` deserializes backwards-compatibly
    fs::write(
        prefs_path(&tmp.0),
        r#"{"font_size_px": 15.0, "ui_scale_override": 1.15}"#,
    )
    .expect("write legacy");
    assert_eq!(
        load_ui_prefs(&tmp.0),
        Some(UiPreferences {
            font_size_px: 15.0,
            ui_scale_override: Some(1.15),
            favorite_stains: Vec::new(),
            favorite_furniture: Vec::new(),
        })
    );

    // Toggling favorites updates in-memory state cleanly (deduped, zero ignored)
    let mut state = EditorUiState::new();
    state.set_font_size_px(16.0);
    state.ui_scale_override = Some(1.25);
    state.toggle_favorite_stain(0);
    assert!(state.favorite_stains.is_empty());
    state.toggle_favorite_stain(12);
    state.toggle_favorite_stain(5);
    state.toggle_favorite_furniture(ZoneScope::Interior, 0);
    assert!(state.favorite_furniture.entries.is_empty());
    state.toggle_favorite_furniture(ZoneScope::Interior, 420);
    state.toggle_favorite_furniture(ZoneScope::Interior, 88);
    assert_eq!(state.favorite_stains, vec![12, 5]);
    assert_eq!(
        state
            .favorite_furniture
            .entries
            .iter()
            .map(|k| k.catalog_id)
            .collect::<Vec<_>>(),
        vec![420, 88]
    );
    state.toggle_favorite_stain(12);
    state.toggle_favorite_furniture(ZoneScope::Interior, 420);
    assert_eq!(state.favorite_stains, vec![5]);
    assert_eq!(state.favorite_furniture.entries.len(), 1);
    assert_eq!(state.favorite_furniture.entries[0].catalog_id, 88);

    // Corrupt JSON is ignored silently
    fs::write(prefs_path(&tmp.0), "{not valid json").expect("write corrupt");
    assert!(load_ui_prefs(&tmp.0).is_none());
}

fn mock_furniture_entry(catalog_id: u16, name: &str) -> FurnitureEntry {
    FurnitureEntry {
        domain: ZoneScope::Interior,
        catalog_id,
        item_id: 10_000 + u32::from(catalog_id),
        model_key: catalog_id,
        category: PlacementCategory::Floor,
        sub_tags: 0,
        role_mask: CatalogRole::Structure.bit(),
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: SpecialBehavior::None,
        pile_limit_id: 0,
        dye_count: 1,
        destroy_on_removal: false,
        allow_storeroom: true,
        icon_id: 0,
        sort_key: catalog_id,
        name: name.to_owned(),
        description: String::new(),
        alias_name: "Test Alias".to_owned(),
        name_folded: name.to_lowercase(),
        alias_folded: "test alias".to_owned(),
        chosung: String::new(),
    }
}

#[test]
fn scoped_favorites_filter_and_cache_do_not_share_the_same_catalog_id() {
    use crate::catalog::HousingCatalog;
    use crate::ui::editor::catalog_drawer::refresh_catalog_cache;

    let indoor = mock_furniture_entry(17, "Indoor chair");
    let mut outdoor = mock_furniture_entry(17, "Outdoor planter");
    outdoor.domain = ZoneScope::Exterior;
    outdoor.category = PlacementCategory::OutdoorFurnishing;
    outdoor.item_id = 22_987;
    let catalog = HousingCatalog::from_furniture_and_pile_limits(vec![indoor, outdoor], vec![]);
    let mut state = EditorUiState::new();
    state.catalog.favorites_only = true;
    state.toggle_favorite_furniture(ZoneScope::Interior, 17);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Interior);
    assert_eq!(state.catalog.cached_indices, vec![0]);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Exterior);
    assert!(state.catalog.cached_indices.is_empty());
    state.toggle_favorite_furniture(ZoneScope::Exterior, 17);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Exterior);
    assert_eq!(state.catalog.cached_indices, vec![1]);
    state.toggle_favorite_furniture(ZoneScope::Interior, 17);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Exterior);
    assert_eq!(state.catalog.cached_indices, vec![1]);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Interior);
    assert!(state.catalog.cached_indices.is_empty());
}

#[test]
fn scoped_role_filter_and_exterior_hud_rail_ignore_incompatible_roles() {
    use crate::catalog::HousingCatalog;
    use crate::ui::editor::catalog_drawer::refresh_catalog_cache;

    let mut indoor = mock_furniture_entry(10, "Indoor Window");
    indoor.role_mask = CatalogRole::WindowsDrapes.bit();
    let mut outdoor_gazebo = mock_furniture_entry(257, "Glade Gazebo");
    outdoor_gazebo.domain = ZoneScope::Exterior;
    outdoor_gazebo.category = PlacementCategory::OutdoorFurnishing;
    outdoor_gazebo.item_id = 33_295;
    outdoor_gazebo.role_mask = CatalogRole::YardStructure.bit();
    let mut outdoor_statue = mock_furniture_entry(168, "Moai Statue");
    outdoor_statue.domain = ZoneScope::Exterior;
    outdoor_statue.category = PlacementCategory::OutdoorFurnishing;
    outdoor_statue.item_id = 17_985;
    outdoor_statue.role_mask = CatalogRole::YardDecor.bit();

    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![indoor, outdoor_gazebo, outdoor_statue],
        vec![],
    );
    let mut state = EditorUiState::new();
    state.ui_lang = UiLanguage::Ko;
    state.set_font_size_px(14.0);
    state.bottom_dock_open = true;
    state.bottom_tab = BottomDockTab::Catalog;
    state.catalog.role = Some(CatalogRole::WindowsDrapes);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Exterior);
    assert_eq!(
        state.catalog.cached_indices,
        vec![1, 2],
        "stale indoor role must be ignored when refreshing exterior catalog cache"
    );

    state.catalog.role = Some(CatalogRole::YardStructure);
    refresh_catalog_cache(&mut state, &catalog, ZoneScope::Exterior);
    assert_eq!(state.catalog.cached_indices, vec![1]);

    // Headless floating HUD render in Exterior scope renders outdoor rail, catalog drawer, and badge.
    let (_tmp, repo, mut session) = setup_test_session("ext_hud");
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    session
        .spawn_object(257, 33_295, Transform3D::default(), 100)
        .unwrap();
    let mut atlas = IconAtlasCache::new();
    let report = ValidationReport::default();
    let catalog_arc = std::sync::Arc::new(catalog);
    let catalog_state = CatalogLoadState::Ready(std::sync::Arc::clone(&catalog_arc));
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let mut hud = FloatingHudRects::default();
    let mut texts = Vec::new();
    for pass in 1..=2u64 {
        let out = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, 14.0);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: Some(catalog_arc.as_ref()),
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: Some(&report),
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                hud =
                    draw_floating_hud_measured(ctx, &mut state, &mut data, &mut cmds, |_| {}, None);
            },
        );
        texts = collect_rendered_texts(&out.shapes);
    }
    assert!(hud.category_rail.is_some() && hud.bottom_overlay.is_some());
    assert!(
        texts.iter().any(|(t, _, _)| t == "건축·구조"),
        "expected outdoor YardStructure filter badge in HUD header"
    );
    assert!(
        texts.iter().any(|(t, _, _)| t.contains("Glade Gazebo")),
        "expected matching outdoor catalog item to render"
    );
}

#[test]
fn virtualized_row_heights_match_show_rows_stride() {
    let (_tmp, repo, mut session) = setup_test_session("stride");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let obj1 = session.document.interior.furniture[0].clone();
    let group = ObjectGroup {
        id: GroupId(std::num::NonZeroU64::new(1).expect("non-zero")),
        parent_id: None,
        name: "Living Room Group".to_owned(),
        color_rgb: Some([120, 180, 240]),
        collapsed: false,
        hidden: false,
        locked: false,
    };
    let entry = mock_furniture_entry(1, "라노시아 소파");

    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 2400.0));
    let ctx = egui::Context::default();

    for px in [11.0f32, 14.0, 18.0, 20.0] {
        ui_state.set_font_size_px(px);
        let tile_w = 88.0f32;
        let tile_h = catalog_grid_tile_height(tile_w, px);
        let out_h = outliner_row_height(px);

        assert!(tile_h >= 55.0 + small_font_size(px) && tile_h <= 80.0);
        assert!(out_h >= 20.0 && out_h >= px + 2.0);

        let rows = 5usize;
        let mut measured = [0.0f32; 2];
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, px);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    measured[0] = ui
                        .scope(|ui| {
                            ui.spacing_mut().item_spacing.y = CATALOG_GRID_SPACING;
                            for _ in 0..rows {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(260.0, tile_h),
                                    egui::Layout::left_to_right(egui::Align::Min),
                                    |ui| {
                                        let _ = draw_grid_tile(
                                            ui,
                                            &mut data,
                                            &entry,
                                            Vec2::new(tile_w, tile_h),
                                            CatalogTileFlags::default(),
                                            px,
                                            UiLanguage::Ko,
                                        );
                                    },
                                );
                            }
                        })
                        .response
                        .rect
                        .height();
                    measured[1] = ui
                        .scope(|ui| {
                            ui.spacing_mut().item_spacing.y = OUTLINER_ROW_SPACING_Y;
                            let group_meta = GroupRowMeta {
                                group: &group,
                                member_ids: &[id1],
                                total_members: 1,
                                all_hidden: false,
                            };
                            draw_group_row(ui, &group_meta, None, &mut ui_state, &data, &mut cmds);
                            for _ in 1..rows {
                                draw_object_row(
                                    ui,
                                    &obj1,
                                    true,
                                    None,
                                    &mut ui_state,
                                    &mut data,
                                    &mut cmds,
                                );
                            }
                        })
                        .response
                        .rect
                        .height();
                });
            },
        );

        let expected = [
            rows as f32 * tile_h + (rows - 1) as f32 * CATALOG_GRID_SPACING,
            rows as f32 * out_h + (rows - 1) as f32 * OUTLINER_ROW_SPACING_Y,
        ];
        for (idx, kind) in ["catalog_grid", "outliner"].into_iter().enumerate() {
            assert!(
                (measured[idx] - expected[idx]).abs() < 0.05,
                "{kind} drift at {px}px: measured {} vs expected {}",
                measured[idx],
                expected[idx]
            );
        }
    }
}

#[test]
fn all_vector_icons_paint_cleanly() {
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(256.0, 256.0));
    let all_icons = [
        IconKind::Undo,
        IconKind::Redo,
        IconKind::ChevronUp,
        IconKind::ChevronDown,
        IconKind::ChevronLeft,
        IconKind::ChevronRight,
        IconKind::Close,
        IconKind::Eye,
        IconKind::EyeOff,
        IconKind::Lock,
        IconKind::Unlock,
        IconKind::Pin,
        IconKind::PinActive,
        IconKind::Sun,
        IconKind::Ungroup,
        IconKind::Check,
        IconKind::NoDye,
        IconKind::HudHide,
        IconKind::Star,
        IconKind::StarOutline,
        IconKind::Gear,
        IconKind::Search,
        IconKind::Outliner,
        IconKind::Fixtures,
        IconKind::Presets,
        IconKind::Designs,
        IconKind::WallSnap,
        IconKind::RoleStructure,
        IconKind::RoleWindowsDrapes,
        IconKind::RoleLighting,
        IconKind::RoleSeatingBeds,
        IconKind::RoleTablesStorage,
        IconKind::RoleNatureGreenery,
        IconKind::RoleWallFabric,
        IconKind::RoleFoodProps,
        IconKind::RoleFunctionalNpc,
        IconKind::RoleYardStructure,
        IconKind::RoleYardWaterStone,
        IconKind::RoleYardDecor,
        IconKind::RoleYardUtility,
        IconKind::Trash,
        IconKind::Focus,
        IconKind::Duplicate,
        IconKind::DropToFloor,
        IconKind::RotateLeft,
        IconKind::RotateRight,
        IconKind::MoreHoriz,
        IconKind::Sort,
        IconKind::Export,
        IconKind::Import,
        IconKind::Reset,
        IconKind::Palette,
        IconKind::Sparkle,
        IconKind::Info,
        IconKind::Group,
        IconKind::Warning,
    ];
    for role in CatalogRole::ALL {
        assert!(all_icons.contains(&role_icon_kind(role)));
    }
    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::new(8.0, 8.0), Vec2::splat(16.0));
                for kind in all_icons {
                    paint_icon(ui.painter(), rect, kind, Color32::WHITE);
                }
            });
        },
    );
    assert!(!out.shapes.is_empty());
}

fn mock_placed(
    raw_id: u64,
    label: &str,
    y: f32,
    group_id: Option<GroupId>,
    hidden: bool,
    locked: bool,
) -> PlacedObject {
    PlacedObject {
        id: ObjectId::new(raw_id).expect("non-zero id"),
        catalog_id: raw_id as u16,
        item_id: 1000 + raw_id as u32,
        transform: Transform3D {
            pos: [0.0, y, 0.0],
            rotation_rad: 0.0,
        },
        group_id,
        hidden,
        locked,
        label: label.to_owned(),
        ..PlacedObject::default()
    }
}

fn mock_group(raw_id: u64, name: &str) -> ObjectGroup {
    ObjectGroup {
        id: GroupId::new(raw_id).expect("non-zero gid"),
        name: name.to_owned(),
        parent_id: None,
        color_rgb: None,
        collapsed: false,
        hidden: false,
        locked: false,
    }
}

#[test]
fn outliner_sort_orders_and_filter_invariants() {
    // Exhaustive match proves `OutlinerFilter::Selected` has been removed
    for flt in [
        OutlinerFilter::All,
        OutlinerFilter::Hidden,
        OutlinerFilter::Locked,
        OutlinerFilter::Issues,
    ] {
        let lbl = match flt {
            OutlinerFilter::All => "전체",
            OutlinerFilter::Hidden => "숨김",
            OutlinerFilter::Locked => "잠금",
            OutlinerFilter::Issues => "이슈",
        };
        assert!(!lbl.is_empty());
    }
    assert_eq!(
        OutlinerSort::ALL.map(OutlinerSort::label),
        ["배치순", "종류순", "카테고리순", "높은순", "낮은순"]
    );

    let g_z = mock_group(1, "Zulu Group");
    let g_a = mock_group(2, "alpha group");
    let groups = [g_z.clone(), g_a.clone()];
    let mut objects = [
        mock_placed(10, "Beta", 1.0, Some(g_z.id), false, false),
        mock_placed(11, "alpha", 3.5, Some(g_z.id), false, true),
        mock_placed(12, "Alpha", 3.5, Some(g_z.id), false, false),
        mock_placed(20, "Charlie", 0.25, None, true, false),
        mock_placed(21, "bravo", 2.0, None, false, false),
        mock_placed(22, "aardvark", -0.5, None, false, true),
    ];
    // Assign intentionally non-monotonic catalog_ids so Kind groups identical items language-neutrally
    objects[0].catalog_id = 300;
    objects[1].catalog_id = 100;
    objects[2].catalog_id = 300;
    objects[3].catalog_id = 500;
    objects[4].catalog_id = 200;
    objects[5].catalog_id = 200;

    let row_obj_ids = |rows: &[OutlinerRow]| -> Vec<u64> {
        rows.iter()
            .filter_map(|r| match r {
                OutlinerRow::Object { obj_idx, .. } => Some(objects[*obj_idx].id.0.get()),
                OutlinerRow::Group { .. } => None,
            })
            .collect()
    };
    let row_group_ids = |rows: &[OutlinerRow]| -> Vec<u64> {
        rows.iter()
            .filter_map(|r| match r {
                OutlinerRow::Group { group_idx, .. } => Some(groups[*group_idx].id.0.get()),
                OutlinerRow::Object { .. } => None,
            })
            .collect()
    };

    // PlacementOrder preserves original group & slice order
    let mut outliner = OutlinerDrawerState::default();
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![10, 11, 12, 20, 21, 22]);

    // Kind keeps deterministic group order and groups identical catalog_ids regardless of localized labels
    outliner.sort = OutlinerSort::Kind;
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![11, 10, 12, 21, 22, 20]);

    // HeightDesc keeps group order and sorts members + ungrouped descending by Y, tie-broken by id
    outliner.sort = OutlinerSort::HeightDesc;
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![11, 12, 10, 21, 20, 22]);

    // HeightAsc sorts ascending by Y, tie-broken by id
    outliner.sort = OutlinerSort::HeightAsc;
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![10, 11, 12, 22, 20, 21]);

    // Hidden & Locked filters narrow rows properly
    outliner.sort = OutlinerSort::PlacementOrder;
    outliner.filter = OutlinerFilter::Hidden;
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_obj_ids(&rows), vec![20]);

    outliner.filter = OutlinerFilter::Locked;
    let rows = build_outliner_rows(
        &outliner,
        &objects,
        &groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(row_obj_ids(&rows), vec![11, 22]);

    // Category sort orders Floor(0) < Table(1) < Tabletop(2) < WallMounted(3) < Rug(4) < Outdoor(5) < Unknown(6),
    // tie-broken by (sort_key, catalog_id, obj.id) with zero localized-name dependency.
    let mut cat_objs = [
        mock_placed(1, "AAA Unknown", 0.0, None, false, false),
        mock_placed(2, "ZZZ Outdoor", 0.0, None, false, false),
        mock_placed(3, "Rug Item", 0.0, None, false, false),
        mock_placed(4, "Wall Item", 0.0, None, false, false),
        mock_placed(5, "ZZZ Tabletop FirstBySortKey", 0.0, None, false, false),
        mock_placed(6, "AAA Tabletop SecondBySortKey", 0.0, None, false, false),
        mock_placed(7, "Table Item", 0.0, None, false, false),
        mock_placed(8, "Floor Item", 0.0, None, false, false),
    ];
    cat_objs[4].catalog_id = 50;
    cat_objs[5].catalog_id = 60;
    let mut idxs: Vec<usize> = (0..cat_objs.len()).collect();
    sort_object_indices_with(
        &mut idxs,
        &cat_objs,
        OutlinerSort::Category,
        |o| match o.id.0.get() {
            5 => 10,
            6 => 20,
            _ => o.catalog_id,
        },
        |o| match o.id.0.get() {
            2 => Some(PlacementCategory::OutdoorFurnishing),
            3 => Some(PlacementCategory::Rug),
            4 => Some(PlacementCategory::WallMounted),
            5 | 6 => Some(PlacementCategory::Tabletop),
            7 => Some(PlacementCategory::Table),
            8 => Some(PlacementCategory::Floor),
            _ => None,
        },
    );
    let sorted_ids: Vec<u64> = idxs.iter().map(|&i| cat_objs[i].id.0.get()).collect();
    assert_eq!(sorted_ids, vec![8, 7, 5, 6, 4, 3, 2, 1]);
}

fn mock_stain(id: u8, name: &str, alias: &str, applicable: bool) -> StainEntry {
    StainEntry {
        id,
        shade: 4,
        sub_order: id,
        item_id: 5000 + u32::from(id),
        srgb: [200, 40, 40],
        linear_rgb: [0.6, 0.02, 0.02],
        is_metallic: false,
        is_housing_applicable: applicable,
        name: name.to_owned(),
        alias_name: alias.to_owned(),
        name_folded: fold_text(name),
        alias_folded: fold_text(alias),
        chosung: String::new(),
    }
}

#[test]
fn dye_favorites_collection_and_right_click_clear_smoke() {
    let stains = [
        mock_stain(3, "순백색", "Pure White", true),
        mock_stain(17, "달라가브 빨간색", "Dalamud Red", true),
        mock_stain(44, "칠흑색", "Jet Black", true),
        mock_stain(99, "비적용", "Non Housing", false),
    ];
    let lookup = |id: u8| stains.iter().find(|s| s.id == id);

    // Preserves favorite order, skips 0 / unknown / non-housing stains
    let favs = vec![44, 0, 17, 250, 99, 3];
    let all = collect_favorite_entries_with(&favs, "", lookup);
    let ids: Vec<u8> = all.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![44, 17, 3]);

    // Bilingual search matches alias_folded while display name remains active-language only
    let by_alias = collect_favorite_entries_with(&favs, "dalamud", lookup);
    assert_eq!(by_alias.len(), 1);
    assert_eq!(by_alias[0].id, 17);
    assert_eq!(by_alias[0].name, "달라가브 빨간색");

    // Headless render of trigger button + right-click immediately clears to 0 and clears fav menu
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut ui_state = EditorUiState::new();
    ui_state.favorite_stains = vec![17];
    ui_state.dye_fav_menu = Some(DyeFavMenuState {
        popup_salt: "test_dye".to_owned(),
        stain_id: 17,
        pos: Pos2::new(60.0, 60.0),
    });
    let dye_env = DyePickerEnv { catalog: None };

    // Frame 1: measure button center
    let mut trigger_center = Pos2::new(60.0, 20.0);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let before = ui.cursor().min;
                let _ = draw_stain_swatch_popover(
                    ui,
                    "test_dye",
                    17,
                    DyeSearchSlot::Inspector,
                    &mut ui_state,
                    &dye_env,
                );
                trigger_center = Pos2::new(before.x + 30.0, before.y + 12.0);
            });
        },
    );
    // Stale fav menu cleared because popup was closed on Frame 1
    assert!(ui_state.dye_fav_menu.is_none());

    // Frame 2: right-click trigger button -> returns Some(0)
    ui_state.dye_fav_menu = Some(DyeFavMenuState {
        popup_salt: "test_dye".to_owned(),
        stain_id: 17,
        pos: Pos2::new(60.0, 60.0),
    });
    let mut picked = None;
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(trigger_center),
                egui::Event::PointerButton {
                    pos: trigger_center,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: trigger_center,
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                picked = draw_stain_swatch_popover(
                    ui,
                    "test_dye",
                    17,
                    DyeSearchSlot::Inspector,
                    &mut ui_state,
                    &dye_env,
                );
            });
        },
    );
    assert_eq!(picked, Some(0));
    assert!(ui_state.dye_fav_menu.is_none());
}

#[test]
fn catalog_roles_sort_labels_and_options_modal_headless_smoke() {
    assert_eq!(
        CatalogRole::INDOOR.map(catalog_role_label),
        [
            "건축·구조",
            "창문·채광",
            "조명·광원",
            "좌석·침구",
            "테이블·수납",
            "식물·자연",
            "벽장식·패브릭",
            "음식·소품",
            "기능·NPC",
        ]
    );
    assert_eq!(
        CatalogRole::OUTDOOR.map(catalog_role_label),
        [
            "건축·구조",
            "수목·화초",
            "수경·정원석",
            "조명·화기",
            "휴식·야외가구",
            "조형·장식",
            "기능·시설",
        ]
    );
    for lang in UiLanguage::ALL {
        for &role in &CatalogRole::ALL {
            assert!(!crate::i18n::role_label(lang, role).is_empty());
        }
    }
    assert_eq!(
        [
            CatalogSort::PatchNewest,
            CatalogSort::GameDefault,
            CatalogSort::PatchOldest,
        ]
        .map(catalog_sort_label),
        ["최신 패치순", "게임순", "오래된순"]
    );
    assert_eq!(
        OptionsTab::ALL.map(OptionsTab::label),
        ["화면 설정", "그래픽 설정", "인터페이스", "카메라 · 조작"]
    );
    for lang in UiLanguage::ALL {
        for tab in OptionsTab::ALL {
            assert!(!tab.label_for(lang).is_empty());
        }
    }

    let mut lamp = mock_furniture_entry(500, "램프");
    lamp.role_mask = CatalogRole::Lighting.bit();
    lamp.has_sgb_light = true;
    lamp.special = SpecialBehavior::InteractiveSwitch;

    let mut wall = mock_furniture_entry(100, "칸막이");
    wall.role_mask = CatalogRole::Structure.bit();

    let entries = [wall, lamp];
    let q = CatalogQuery {
        domain: Some(ZoneScope::Interior),
        role: Some(CatalogRole::Lighting),
        has_light_only: true,
        interactive_only: true,
        sort: CatalogSort::PatchNewest,
        ..CatalogQuery::default()
    };
    let hits = search_furniture(&entries, &q);
    assert_eq!(hits, vec![1]);

    // Headless render of Options modal across all 4 tabs + Quit confirmation modal
    let (_tmp, repo, session) = setup_test_session("opts_modal");
    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.options_modal_open = true;
    ui_state.quit_confirm_open = true;
    ui_state.set_font_size_px(18.0);
    ui_state.inspector_pinned = true;

    for (i, tab) in OptionsTab::ALL.into_iter().enumerate() {
        ui_state.options_tab = tab;
        ui_state.select_tab(match i % 5 {
            0 => LeftDrawerTab::Presets,
            1 => LeftDrawerTab::Catalog,
            2 => LeftDrawerTab::Outliner,
            3 => LeftDrawerTab::Fixtures,
            _ => LeftDrawerTab::RenderCam,
        });
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: i as u64 + 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.25,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let out = draw_editor_workspace(ctx, &mut ui_state, &mut data, |_| {}, None);
                assert!(out.viewport_rect.width() > 200.0);
                let mut actions = UiActions {
                    editor_commands: out.commands,
                    viewport_rect: out.viewport_rect,
                    ..UiActions::default()
                };
                let mut opt_args = OptionsModalArgs {
                    display: OptionsDisplayInfo {
                        width: 1280,
                        height: 720,
                        is_borderless: false,
                        effective_ppp: 1.0,
                    },
                    camera: &mut camera,
                    options: &mut options,
                    limit_inactive_fps: &mut limit_inactive_fps,
                    wheel_mode: &mut wheel_mode,
                    locks: SyncUiLocks::default(),
                    actions: &mut actions,
                };
                draw_options_modal(ctx, &mut ui_state, &data, &mut opt_args);
            },
        );
    }
}

#[test]
fn side_panel_bounds_never_detach_from_resize_edge() {
    let (_tmp, repo, session) = setup_test_session("sidepanel_clip");
    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.set_font_size_px(18.0);
    ui_state.inspector_pinned = true;

    let tabs = [
        LeftDrawerTab::Presets,
        LeftDrawerTab::Catalog,
        LeftDrawerTab::Outliner,
        LeftDrawerTab::Fixtures,
        LeftDrawerTab::RenderCam,
    ];
    let mut right_widths = Vec::new();
    for (idx, tab) in tabs.into_iter().enumerate() {
        ui_state.select_tab(tab);
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: idx as u64 + 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.25,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_state.font_size_px);
                let mut cmds = Vec::new();
                let hud = draw_floating_hud_measured(
                    ctx,
                    &mut ui_state,
                    &mut data,
                    &mut cmds,
                    |ui| {
                        // Deliberately inject a very wide non-wrapping label to verify strict card containment
                        ui.add(
                            egui::Label::new(
                                "WIDE_UNWRAPPED_TEST_CONTENT_1234567890_ABCDEFGHIJKLMN",
                            )
                            .extend(),
                        );
                    },
                    None,
                );
                assert_eq!(ctx.screen_rect(), screen);
                let right_w = hud
                    .outliner_card
                    .or(hud.right_panel)
                    .expect("right HUD card visible")
                    .width();
                right_widths.push(right_w);
            },
        );
    }
    let first_w = right_widths[0];
    for width in right_widths {
        assert!(
            (width - first_w).abs() < 0.5,
            "floating right HUD width drifted across tabs: {width} vs {first_w}"
        );
    }
}

#[test]
fn catalog_comboboxes_have_zero_vertical_stagger() {
    let ctx = egui::Context::default();
    let langs = [ExhLang::Ko, ExhLang::En, ExhLang::Ja];
    let lang_choices = CatalogLangChoices {
        active_lang: ExhLang::En,
        available_langs: &langs,
    };

    for width in [1280.0f32, 320.0] {
        for px in [11.0f32, 14.0, 18.0, 20.0] {
            let mut ui_state = EditorUiState::new();
            ui_state.set_font_size_px(px);
            let mut rects = Vec::new();
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 400.0));
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |egui_ctx| {
                    apply_font_size_to_context(egui_ctx, px);
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        let mut cmds = Vec::new();
                        rects = draw_catalog_toolbar_measured(
                            ui,
                            &mut ui_state,
                            ZoneScope::Interior,
                            lang_choices,
                            &mut cmds,
                        );
                    });
                },
            );

            assert_eq!(
                rects.len(),
                3,
                "expected 3 filter ComboBoxes at width={width}, px={px}"
            );
            let y0 = rects[0].min.y;
            let y1 = rects[1].min.y;
            let y2 = rects[2].min.y;
            assert!(
                (y0 - y1).abs() < 0.5 && (y0 - y2).abs() < 0.5,
                "ComboBox y_min stagger at width={width}, px={px}: y0={y0}, y1={y1}, y2={y2}"
            );
            let h0 = rects[0].height();
            let h1 = rects[1].height();
            let h2 = rects[2].height();
            assert!(
                (h0 - h1).abs() < 0.5 && (h0 - h2).abs() < 0.5,
                "ComboBox height mismatch at width={width}, px={px}: h0={h0}, h1={h1}, h2={h2}"
            );
        }
    }
}

fn assert_floating_hud_disjoint(
    hud: &FloatingHudRects,
    screen: Rect,
    bottom_tab: BottomDockTab,
    label: &str,
) {
    let clusters: [(&str, Option<Rect>); 7] = [
        ("top_left_pill", hud.top_left_pill),
        ("category_rail", hud.category_rail),
        ("bottom_overlay", hud.bottom_overlay),
        ("utility_strip", hud.utility_strip),
        ("outliner_card", hud.outliner_card),
        ("inspector_card", hud.inspector_card),
        ("right_panel", hud.right_panel),
    ];
    let active: Vec<(&str, Rect)> = clusters
        .into_iter()
        .filter_map(|(name, rect)| rect.map(|r| (name, r)))
        .collect();
    for &(name, rect) in &active {
        assert!(
            rect.left() >= screen.left() - 0.5
                && rect.top() >= screen.top() - 0.5
                && rect.right() <= screen.right() + 0.5
                && rect.bottom() <= screen.bottom() + 0.5,
            "{label}: {name} rect {rect:?} escaped screen {screen:?}"
        );
    }
    for i in 0..active.len() {
        for j in (i + 1)..active.len() {
            let (name_a, rect_a) = active[i];
            let (name_b, rect_b) = active[j];
            assert!(
                !rect_a.intersects(rect_b),
                "{label}: overlap between {name_a} ({rect_a:?}) and {name_b} ({rect_b:?})"
            );
        }
    }
    let expected_right = screen.right() - 10.0;
    let strip = hud.utility_strip.expect("utility_strip visible");
    assert!(
        strip.width() > strip.height(),
        "{label}: utility strip must be horizontal, got {strip:?}"
    );
    assert!(
        (strip.right() - expected_right).abs() < 1.0,
        "{label}: utility strip right {} != {expected_right}",
        strip.right()
    );
    if let Some(out) = hud.outliner_card {
        assert!(
            (out.right() - expected_right).abs() < 1.0,
            "{label}: outliner right {} != {expected_right}",
            out.right()
        );
        assert!(
            out.top() > strip.bottom(),
            "{label}: outliner top {} must sit below utility strip bottom {}",
            out.top(),
            strip.bottom()
        );
    }
    if let Some(insp) = hud.inspector_card {
        assert!(
            (insp.right() - expected_right).abs() < 1.0,
            "{label}: inspector right {} != {expected_right}",
            insp.right()
        );
        assert!(
            insp.top() > strip.bottom(),
            "{label}: inspector top {} must sit below utility strip bottom {}",
            insp.top(),
            strip.bottom()
        );
    }
    if let Some(overlay) = hud.bottom_overlay {
        let max_h = if bottom_tab == BottomDockTab::Fixtures {
            (screen.height() * 0.74).clamp(320.0, (screen.height() - 84.0).max(200.0)) + 1.0
        } else {
            376.5
        };
        assert!(
            overlay.height() <= max_h,
            "{label}: bottom overlay height {} exceeded {max_h}",
            overlay.height()
        );
        assert!(
            overlay.width() <= 880.5,
            "{label}: bottom overlay width {} exceeded 880.0",
            overlay.width()
        );
    }
}

fn run_dock_layout_measured(
    egui_ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    sess: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
    frame: u64,
) -> (Rect, FloatingHudRects) {
    let catalog_state = CatalogLoadState::Idle;
    let mut vp = Rect::NOTHING;
    let mut hud = FloatingHudRects::default();
    for pass in 0..2u64 {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: sess,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame * 2 + pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings {
                        grid_step: Some(0.25),
                        angle_step_deg: Some(15.0),
                        free_float: false,
                    },
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, state.font_size_px);
                let mut cmds = Vec::new();
                hud = draw_floating_hud_measured(ctx, state, &mut data, &mut cmds, |_| {}, None);
                vp = ctx.screen_rect();
            },
        );
    }
    (vp, hud)
}

#[test]
fn headless_dock_layout_states_and_split_inspector_smoke() {
    let (_tmp, mut repo, mut session) = setup_test_session("dock_states");
    let _ = repo.create_blank(
        "Second Preset".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        1_700_000_001,
    );
    let _ = repo.create_blank(
        "Third Preset".to_owned(),
        HouseSize::Small,
        HousingDistrict::Shirogane,
        1_700_000_002,
    );
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let mut atlas = IconAtlasCache::new();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(res_w, res_h));
        for font_px in [14.0f32, 20.0f32] {
            let egui_ctx = egui::Context::default();
            let mut ui_state = EditorUiState::new();
            ui_state.set_font_size_px(font_px);
            session.selection.clear();
            let tag = format!("{res_w:.0}x{res_h:.0}@{font_px:.0}px");

            let (vp, hud) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                1,
            );
            assert_eq!(vp, screen);
            assert!(hud.bottom_overlay.is_none());
            assert!(hud.inspector_card.is_none());
            assert!(hud.outliner_card.is_some());
            assert!(hud.category_rail.expect("rail").height() <= 400.0);
            assert_floating_hud_disjoint(
                &hud,
                screen,
                ui_state.bottom_tab,
                &format!("{tag} startup"),
            );

            for (idx, btab) in [
                BottomDockTab::Catalog,
                BottomDockTab::Designs,
                BottomDockTab::Fixtures,
                BottomDockTab::Presets,
            ]
            .into_iter()
            .enumerate()
            {
                ui_state.select_bottom_tab(btab);
                let (vp, hud) = run_dock_layout_measured(
                    &egui_ctx,
                    screen,
                    &mut ui_state,
                    &session,
                    &repo,
                    &mut atlas,
                    idx as u64 + 2,
                );
                assert_eq!(vp, screen);
                assert!(hud.bottom_overlay.is_some());
                assert!(hud.inspector_card.is_none());
                assert_floating_hud_disjoint(
                    &hud,
                    screen,
                    btab,
                    &format!("{tag} {btab:?} panoramic"),
                );
            }

            session.select(&[id1], SelectionMode::Replace, true);
            ui_state.select_bottom_tab(BottomDockTab::Catalog);
            ui_state.select_right_tab(RightDockTab::Scene);
            ui_state.inspector_collapsed = false;
            let (vp, hud) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                10,
            );
            assert_eq!(vp, screen);
            assert!(hud.outliner_card.is_some());
            let split_insp = hud.inspector_card.expect("split inspector visible");
            assert!(hud.bottom_overlay.is_some());
            assert_floating_hud_disjoint(
                &hud,
                screen,
                BottomDockTab::Catalog,
                &format!("{tag} split+catalog"),
            );

            ui_state.inspector_collapsed = true;
            let (vp, hud) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                11,
            );
            assert_eq!(vp, screen);
            assert!(hud.outliner_card.is_some());
            let collapsed_insp = hud.inspector_card.expect("collapsed inspector visible");
            assert!(
                collapsed_insp.height() < split_insp.height() - 40.0,
                "{tag} collapsed: expected {} < {}",
                collapsed_insp.height(),
                split_insp.height()
            );
            assert_floating_hud_disjoint(
                &hud,
                screen,
                BottomDockTab::Catalog,
                &format!("{tag} collapsed"),
            );

            ui_state.inspector_collapsed = false;
            ui_state.select_right_tab(RightDockTab::Atmosphere);
            let (vp, hud) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                12,
            );
            assert_eq!(vp, screen);
            assert!(hud.right_panel.is_some());
            assert!(hud.outliner_card.is_none());
            assert!(hud.inspector_card.is_none());
            assert_floating_hud_disjoint(
                &hud,
                screen,
                BottomDockTab::Catalog,
                &format!("{tag} atmosphere"),
            );
        }
    }
}

#[test]
fn catalog_tile_click_arms_placement_and_auto_closes_overlay() {
    let (_tmp, repo, session) = setup_test_session("catalog_autoclose");
    let entries = [mock_furniture_entry(42, "라노시아 소파")];
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.select_bottom_tab(BottomDockTab::Catalog);
    ui_state.catalog.cached_indices = vec![0];

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 360.0));

    // Frame 1: lay out grid so tile hit area is established
    let mut click_pos = Pos2::new(60.0, 60.0);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            let mut data = EditorUiContext {
                session: &session,
                repo: &repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 1,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let mut cmds = Vec::new();
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let top_left = ui.cursor().min;
                click_pos = Pos2::new(top_left.x + 40.0, top_left.y + 40.0);
                let _ = draw_catalog_grid_entries(
                    ui,
                    &mut ui_state,
                    &mut data,
                    &entries,
                    None,
                    &mut cmds,
                );
            });
        },
    );
    assert!(ui_state.bottom_dock_open);

    // Frame 2: click the tile -> emits ArmPlacementGhost AND closes bottom overlay
    let mut cmds = Vec::new();
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |egui_ctx| {
            let mut data = EditorUiContext {
                session: &session,
                repo: &repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 2,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let _ = draw_catalog_grid_entries(
                    ui,
                    &mut ui_state,
                    &mut data,
                    &entries,
                    None,
                    &mut cmds,
                );
            });
        },
    );

    assert_eq!(
        cmds,
        vec![EditorUiCommand::ArmPlacementGhost {
            scope: ZoneScope::Interior,
            catalog_id: 42,
            item_id: 10_042,
        }]
    );
    assert!(!ui_state.bottom_dock_open);
}

#[test]
fn ui_font_fallback_covers_japanese_korean_and_european_glyphs() {
    let defs = build_ui_font_definitions();
    let has_malgun = std::path::Path::new(r"C:\Windows\Fonts\malgun.ttf").exists();
    let has_yugothm = std::path::Path::new(r"C:\Windows\Fonts\YuGothM.ttc").exists();
    let has_jp_font = [
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).exists());
    let has_seguisym = std::path::Path::new(r"C:\Windows\Fonts\seguisym.ttf").exists();

    let mut expected_prefix: Vec<&str> = Vec::new();
    if has_malgun {
        expected_prefix.push("malgun");
    }
    if has_jp_font {
        expected_prefix.push("jp_ui");
        let idx = defs.font_data.get("jp_ui").expect("jp_ui font data").index;
        if has_yugothm {
            assert_eq!(idx, 1, "YuGothM should select Yu Gothic UI Regular face");
        }
    }
    if has_seguisym {
        expected_prefix.push("seguisym");
    }

    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = defs
            .families
            .get(&family)
            .unwrap_or_else(|| panic!("missing font family {family:?}"));
        let actual_prefix: Vec<&str> = list
            .iter()
            .take(expected_prefix.len())
            .map(String::as_str)
            .collect();
        assert_eq!(
            actual_prefix, expected_prefix,
            "unexpected priority order in {family:?}"
        );
    }

    if has_jp_font {
        let ja_defs = crate::ui::build_ui_font_definitions_for_lang(UiLanguage::Ja);
        let prop = ja_defs
            .families
            .get(&FontFamily::Proportional)
            .expect("proportional family for Ja");
        assert_eq!(prop.first().map(String::as_str), Some("jp_ui"));
    }

    let ctx = egui::Context::default();
    ctx.set_fonts(defs);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0));
    let samples = [
        "金屏風EX",
        "星芒祭のポスター2022",
        "星芒祭の卓上絵画2025",
        "守護天節のポスター2016",
        "インターフェース・独立検当強択戻",
        "한국어 맑은고딕",
        "äöüßÄÖÜ",
        "éèêàçœÉÀ",
    ];

    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui_ctx.fonts(|fonts| {
                for font_id in [FontId::proportional(14.0), FontId::monospace(13.0)] {
                    // Noncharacter U+FFFF always maps to epaint's replacement glyph ('◻').
                    let _ = fonts.glyph_width(&font_id, '\u{FFFF}');
                    let repl_uv = fonts.lock().fonts.font(&font_id).uv_rect('\u{FFFF}');
                    for sample in samples {
                        assert!(
                            fonts.has_glyphs(&font_id, sample),
                            "missing glyph in {sample:?} for {font_id:?}"
                        );
                        for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                            assert!(
                                fonts.has_glyph(&font_id, ch),
                                "missing glyph {ch:?} (U+{:04X}) in {sample:?} for {font_id:?}",
                                u32::from(ch)
                            );
                            let width = fonts.glyph_width(&font_id, ch);
                            assert!(
                                width > 0.0,
                                "zero glyph width for {ch:?} (U+{:04X}) in {font_id:?}",
                                u32::from(ch)
                            );
                            let uv = fonts.lock().fonts.font(&font_id).uv_rect(ch);
                            assert!(
                                !uv.is_nothing() && uv != repl_uv,
                                "replacement/empty UV rect for {ch:?} (U+{:04X}) in {font_id:?}",
                                u32::from(ch)
                            );
                        }
                    }
                }
            });
        },
    );
}

#[test]
fn default_ui_scale_is_auto_and_presets_updated() {
    assert_eq!(DEFAULT_UI_SCALE_OVERRIDE, None);
    assert_eq!(EditorUiState::new().ui_scale_override, None);
    assert_eq!(UiPreferences::default().ui_scale_override, None);
    assert_eq!(
        UI_SCALE_PRESETS,
        [
            (None, "자동"),
            (Some(1.0), "100%"),
            (Some(1.25), "125%"),
            (Some(1.5), "150%"),
            (Some(1.75), "175%"),
            (Some(2.0), "200%"),
        ]
    );

    let tmp = TempRepoDir::new("ui_scale_default");
    // Missing ui_scale_override field falls back to default None (Auto).
    fs::write(prefs_path(&tmp.0), r#"{"font_size_px": 14.0}"#).expect("write omitted scale");
    assert_eq!(
        load_ui_prefs(&tmp.0)
            .expect("load omitted")
            .ui_scale_override,
        None
    );
    // Explicit scale override is preserved.
    fs::write(
        prefs_path(&tmp.0),
        r#"{"font_size_px": 14.0, "ui_scale_override": 1.5}"#,
    )
    .expect("write explicit scale");
    assert_eq!(
        load_ui_prefs(&tmp.0)
            .expect("load explicit")
            .ui_scale_override,
        Some(1.5)
    );
}

fn run_hud_with_debug_frames(
    egui_ctx: &egui::Context,
    screen: Rect,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) -> FloatingHudRects {
    let catalog_state = CatalogLoadState::Idle;
    let mut hud = FloatingHudRects::default();
    for frame in 1..=2u64 {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings {
                        grid_step: Some(0.25),
                        angle_step_deg: Some(15.0),
                        free_float: false,
                    },
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_state.font_size_px);
                let mut cmds = Vec::new();
                let dbg: Option<DebugTabDrawer<'_>> = Some(Box::new(|ui: &mut egui::Ui| {
                    ui.label("AB");
                }));
                hud = draw_floating_hud_measured(ctx, ui_state, &mut data, &mut cmds, |_| {}, dbg);
            },
        );
    }
    hud
}

#[test]
fn auto_height_inspector_fits_content_and_debug_bar_stays_disjoint() {
    let (_tmp, repo, mut session) = setup_test_session("auto_inspector");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let mut atlas = IconAtlasCache::new();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(res_w, res_h));
        for font_px in [14.0f32, 20.0f32] {
            session.select(&[id1], SelectionMode::Replace, true);
            let egui_ctx = egui::Context::default();
            let mut ui_state = EditorUiState::new();
            ui_state.set_font_size_px(font_px);
            ui_state.select_bottom_tab(BottomDockTab::Catalog);

            let hud = run_hud_with_debug_frames(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
            );
            let tag = format!("{res_w:.0}x{res_h:.0}@{font_px:.0}px debug");
            assert_floating_hud_disjoint(&hud, screen, ui_state.bottom_tab, &tag);
            let insp = hud.inspector_card.expect("inspector visible");
            let max_remaining = screen.bottom() - insp.top() - 12.0;
            assert!(
                insp.height() <= max_remaining + 1.0,
                "{tag}: inspector height {} exceeded max {max_remaining}",
                insp.height()
            );
            if res_h >= 960.0 && font_px <= 14.5 {
                assert!(
                    insp.height() < max_remaining - 20.0,
                    "{tag}: single-item inspector ({}) failed to auto-shrink below max ({max_remaining})",
                    insp.height()
                );
            }

            // Collapsed single-object inspector keeps Outliner visible and shrinks to header-only height.
            ui_state.inspector_collapsed = true;
            let col_hud = run_hud_with_debug_frames(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
            );
            assert!(col_hud.outliner_card.is_some());
            assert_floating_hud_disjoint(
                &col_hud,
                screen,
                ui_state.bottom_tab,
                &format!("{tag} collapsed"),
            );
            let col_insp = col_hud.inspector_card.expect("collapsed inspector visible");
            assert!(
                col_insp.height() < insp.height() - 40.0,
                "{tag} collapsed: height {} should be header-only below expanded height {}",
                col_insp.height(),
                insp.height()
            );

            // Pinned empty inspector stays compact (no giant blank card).
            session.selection.clear();
            ui_state.inspector_collapsed = false;
            ui_state.inspector_pinned = true;
            let empty_hud = run_hud_with_debug_frames(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
            );
            assert_floating_hud_disjoint(
                &empty_hud,
                screen,
                ui_state.bottom_tab,
                &format!("{tag} pinned-empty"),
            );
            let empty_insp = empty_hud.inspector_card.expect("pinned empty inspector");
            assert!(
                empty_insp.height() < 180.0,
                "{tag} pinned-empty: inspector height {} unexpectedly tall",
                empty_insp.height()
            );
        }
    }
}

#[test]
fn outliner_footer_height_invariant_and_catalog_density() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_footer");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(2, 1002, Transform3D::default(), 101)
        .expect("spawn 2");

    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let card_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(266.0, 326.0));

    for font_px in [14.0f32, 20.0f32] {
        let mut states_rects: Vec<OutlinerLayoutRects> = Vec::new();
        for case in 0..3 {
            session.selection.clear();
            for obj in &mut session.document.interior.furniture {
                obj.hidden = false;
            }
            if case >= 1 {
                session.select(&[id1], SelectionMode::Replace, true);
            }
            if case == 2 {
                session.select(&[id1, id2], SelectionMode::Replace, true);
                session.document.interior.furniture[1].hidden = true;
            }

            let ctx = egui::Context::default();
            let mut ui_state = EditorUiState::new();
            ui_state.set_font_size_px(font_px);
            let mut measured = OutlinerLayoutRects {
                header: Rect::NOTHING,
                list: Rect::NOTHING,
                footer: Rect::NOTHING,
            };
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(card_rect),
                    ..Default::default()
                },
                |egui_ctx| {
                    apply_font_size_to_context(egui_ctx, font_px);
                    let mut data = EditorUiContext {
                        session: &session,
                        repo: &repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: &mut atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: case as u64 + 1,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Select,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    let mut cmds = Vec::new();
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        measured =
                            draw_outliner_drawer_measured(ui, &mut ui_state, &mut data, &mut cmds);
                    });
                },
            );
            states_rects.push(measured);
        }

        let base_footer_h = states_rects[0].footer.height();
        let base_header_h = states_rects[0].header.height();
        let base_list_h = states_rects[0].list.height();
        for (case, r) in states_rects.iter().enumerate() {
            assert!(
                (r.footer.height() - base_footer_h).abs() < 0.5,
                "outliner footer height shifted at {font_px}px case={case}: {} vs {base_footer_h}",
                r.footer.height()
            );
            assert!(
                (r.header.height() - base_header_h).abs() < 0.5,
                "outliner header height shifted at {font_px}px case={case}: {} vs {base_header_h}",
                r.header.height()
            );
            assert!(
                (r.list.height() - base_list_h).abs() < 0.5,
                "outliner list height shifted at {font_px}px case={case}: {} vs {base_list_h}",
                r.list.height()
            );
            assert!(
                r.footer.bottom() <= card_rect.bottom() + 0.5,
                "outliner footer clipped at {font_px}px case={case}: {} > {}",
                r.footer.bottom(),
                card_rect.bottom()
            );
        }
    }

    // Denser catalog grid for 150% scale: 5px spacing, >=10 cols in 840px at 14px (44px / 1-line tile).
    assert_eq!(CATALOG_GRID_SPACING, 5.0);
    let (cols_14, tile_w_14) = catalog_grid_columns(840.0, 14.0);
    assert!(
        cols_14 >= 10,
        "expected >=10 columns at 840px/14px, got {cols_14}"
    );
    assert!(tile_w_14 >= 67.0);
    assert!(catalog_grid_tile_height(tile_w_14, 14.0) <= 72.0);
}

fn check_clipped_shapes_for_overflow(
    shapes: &[egui::epaint::ClippedShape],
    container: Rect,
    tag: &str,
) {
    fn visit(shape: &egui::epaint::Shape, clip: Rect, container: Rect, tag: &str) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, clip, container, tag);
                }
            }
            egui::epaint::Shape::Text(text) => {
                let text_right = text.pos.x + text.galley.size().x;
                let effective_right = clip.right().min(container.right());
                assert!(
                    text_right <= effective_right + 2.5,
                    "{tag}: text {:?} overflowed right edge ({text_right:.1} > {effective_right:.1}, clip={clip:?}, container={container:?})",
                    text.galley.text(),
                );
            }
            _ => {}
        }
    }
    for clipped in shapes {
        visit(&clipped.shape, clipped.clip_rect, container, tag);
    }
}

#[test]
fn utility_bar_spatial_grouping_outliner_and_atmosphere_adjacent() {
    let (_tmp, repo, session) = setup_test_session("util_bar_order");
    let mut atlas = IconAtlasCache::new();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;

    for has_debug in [false, true] {
        let egui_ctx = egui::Context::default();
        let mut ui_state = EditorUiState::new();
        let mut hud = FloatingHudRects::default();
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                let dbg: Option<DebugTabDrawer<'_>> = has_debug.then(|| {
                    Box::new(|ui: &mut egui::Ui| {
                        ui.label("AB");
                    }) as _
                });
                hud = draw_floating_hud_measured(
                    ctx,
                    &mut ui_state,
                    &mut data,
                    &mut cmds,
                    |_| {},
                    dbg,
                );
            },
        );
        let b = hud.utility_buttons;
        assert!(b.outliner.right() < b.atmosphere.left());
        if let Some(dbg_rect) = b.debug {
            assert!(b.atmosphere.right() < dbg_rect.left());
            assert!(dbg_rect.right() < b.fixtures.left());
            let inner_gap = b.atmosphere.left() - b.outliner.right();
            let group_gap = b.fixtures.left() - dbg_rect.right();
            assert!(group_gap > inner_gap + 4.0);
        } else {
            assert!(b.atmosphere.right() < b.fixtures.left());
            let inner_gap = b.atmosphere.left() - b.outliner.right();
            let group_gap = b.fixtures.left() - b.atmosphere.right();
            assert!(group_gap > inner_gap + 4.0);
        }
        assert!(b.fixtures.right() < b.presets.left());
        assert!(b.presets.right() < b.hud_hide.left());
        let mid_gap = b.presets.left() - b.fixtures.right();
        let right_group_gap = b.hud_hide.left() - b.presets.right();
        assert!(right_group_gap > mid_gap + 4.0);
        assert!(b.hud_hide.right() < b.settings.left());
    }
}

#[test]
fn fixtures_responsive_zero_clip_across_breakpoints_fonts_and_languages() {
    let (_tmp, repo, session) = setup_test_session("fixtures_zero_clip");
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for width in [480.0f32, 740.0, 1040.0] {
        let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 420.0));
        for font_px in [14.0f32, 20.0] {
            for lang in UiLanguage::ALL {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                let mut content_rect = Rect::NOTHING;

                let full_out = ctx.run(
                    RawInput {
                        screen_rect: Some(container),
                        ..Default::default()
                    },
                    |egui_ctx| {
                        crate::ui::apply_editor_visuals(egui_ctx);
                        apply_font_size_to_context(egui_ctx, font_px);
                        let mut data = EditorUiContext {
                            session: &session,
                            repo: &repo,
                            designs: &[],
                            placement_hint: None,
                            catalog: None,
                            catalog_state: &catalog_state,
                            icon_atlas: &mut atlas,
                            icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                            frame_index: 1,
                            mode: WorkspaceMode::Edit,
                            tool: EditTool::Select,
                            coord_space: CoordSpace::World,
                            snap: SnapSettings::default(),
                            active_ghost: None,
                            show_light_helpers: false,
                            show_snap_grid: false,
                            validation: None,
                            show_validation_highlights: true,
                            auto_attach_wall_mounted: true,
                            dpi_scale: 1.0,
                            status_toast: None,
                            gizmo_overlay: None,
                        };
                        let mut cmds = Vec::new();
                        egui::CentralPanel::default().show(egui_ctx, |ui| {
                            draw_fixtures_drawer(ui, &mut ui_state, &mut data, &mut cmds);
                            content_rect = ui.min_rect();
                        });
                    },
                );
                let tag = format!("fixtures w={width:.0} px={font_px:.0} lang={lang:?}");
                assert!(
                    content_rect.right() <= container.right() + 1.5,
                    "{tag}: fixtures overflowed right edge ({} > {})",
                    content_rect.right(),
                    container.right()
                );
                check_clipped_shapes_for_overflow(&full_out.shapes, container, &tag);
            }
        }
    }
}

#[test]
fn atmosphere_panel_zero_clip_across_fonts_and_languages() {
    let weather_catalog = WeatherCatalog::default();
    let fonts = build_ui_font_definitions();

    for (width, font_px) in [(266.0f32, 14.0f32), (318.0, 20.0)] {
        let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 900.0));
        for lang in UiLanguage::ALL {
            let ctx = egui::Context::default();
            ctx.set_fonts(fonts.clone());
            let mut options = RenderOptions::default();
            let mut content_rect = Rect::NOTHING;

            let full_out = ctx.run(
                RawInput {
                    screen_rect: Some(container),
                    ..Default::default()
                },
                |egui_ctx| {
                    crate::ui::apply_editor_visuals(egui_ctx);
                    apply_font_size_to_context(egui_ctx, font_px);
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        let mut args = RenderDrawerArgs {
                            frame: RenderDrawerFrame {
                                weather_catalog: &weather_catalog,
                                telemetry: None,
                            },
                            options: &mut options,
                            active_scope: ZoneScope::Interior,
                            locks: SyncUiLocks::default(),
                            ui_lang: lang,
                        };
                        draw_render_drawer(ui, &mut args);
                        content_rect = ui.min_rect();
                    });
                },
            );
            let tag = format!("atmosphere w={width:.0} px={font_px:.0} lang={lang:?}");
            assert!(
                content_rect.right() <= container.right() + 1.5,
                "{tag}: atmosphere panel overflowed right edge ({} > {})",
                content_rect.right(),
                container.right()
            );
            check_clipped_shapes_for_overflow(&full_out.shapes, container, &tag);
        }
    }
}

struct MatrixCase {
    res_w: f32,
    res_h: f32,
    font_px: f32,
    lang: UiLanguage,
}

fn run_hud_matrix_case(
    case: MatrixCase,
    session: &mut EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
    fonts: &egui::FontDefinitions,
) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(case.res_w, case.res_h));
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(fonts.clone());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = case.lang;
    ui_state.set_font_size_px(case.font_px);
    let weather_catalog = WeatherCatalog::default();
    let mut options = RenderOptions::default();
    let catalog_state = CatalogLoadState::Idle;

    let states = [
        (BottomDockTab::Catalog, true, RightDockTab::Scene),
        (BottomDockTab::Designs, true, RightDockTab::Scene),
        (BottomDockTab::Fixtures, true, RightDockTab::Scene),
        (BottomDockTab::Presets, true, RightDockTab::Scene),
        (BottomDockTab::Fixtures, true, RightDockTab::Atmosphere),
    ];
    for (idx, (btab, bopen, rtab)) in states.into_iter().enumerate() {
        ui_state.bottom_tab = btab;
        ui_state.bottom_dock_open = bopen;
        ui_state.right_tab = rtab;
        ui_state.right_dock_open = true;
        let mut hud = FloatingHudRects::default();
        for pass in 0..2u64 {
            let _ = egui_ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut data = EditorUiContext {
                        session,
                        repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: (idx as u64 + 1) * 2 + pass,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings {
                            grid_step: Some(0.25),
                            angle_step_deg: Some(15.0),
                            free_float: false,
                        },
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    crate::ui::apply_editor_visuals(ctx);
                    apply_font_size_to_context(ctx, ui_state.font_size_px);
                    let mut cmds = Vec::new();
                    let ui_lang = ui_state.ui_lang;
                    hud = draw_floating_hud_measured(
                        ctx,
                        &mut ui_state,
                        &mut data,
                        &mut cmds,
                        |ui| {
                            let mut rargs = RenderDrawerArgs {
                                frame: RenderDrawerFrame {
                                    weather_catalog: &weather_catalog,
                                    telemetry: None,
                                },
                                options: &mut options,
                                active_scope: session.active_scope(),
                                locks: SyncUiLocks::default(),
                                ui_lang,
                            };
                            draw_render_drawer(ui, &mut rargs);
                        },
                        None,
                    );
                },
            );
        }
        let tag = format!(
            "matrix {}x{}@{:.0}px {:?} ({btab:?}/{rtab:?})",
            case.res_w, case.res_h, case.font_px, case.lang
        );
        assert_floating_hud_disjoint(&hud, screen, btab, &tag);
    }

    run_options_modal_matrix_case(case, &egui_ctx, &mut ui_state, session, repo, atlas);
}

fn run_options_modal_matrix_case(
    case: MatrixCase,
    egui_ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(case.res_w, case.res_h));
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;

    ui_state.options_modal_open = true;
    for tab in OptionsTab::ALL {
        ui_state.options_tab = tab;
        let full_out = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 99,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_state.font_size_px);
                let mut actions = UiActions::default();
                let mut opt_args = OptionsModalArgs {
                    display: OptionsDisplayInfo {
                        width: case.res_w as u32,
                        height: case.res_h as u32,
                        is_borderless: true,
                        effective_ppp: 1.0,
                    },
                    camera: &mut camera,
                    options: &mut options,
                    limit_inactive_fps: &mut limit_inactive_fps,
                    wheel_mode: &mut wheel_mode,
                    locks: SyncUiLocks::default(),
                    actions: &mut actions,
                };
                draw_options_modal(ctx, ui_state, &data, &mut opt_args);
            },
        );
        let tag = format!(
            "options {}x{}@{:.0}px {:?} ({tab:?})",
            case.res_w, case.res_h, case.font_px, case.lang
        );
        check_clipped_shapes_for_overflow(&full_out.shapes, screen, &tag);
    }
}

#[test]
fn headless_full_hud_and_options_zero_clip_matrix() {
    let (_tmp, repo, mut session) = setup_test_session("zero_clip_matrix");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            2,
            1002,
            Transform3D {
                pos: [1.0, 0.0, 1.0],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    session.select(&[id1, id2], SelectionMode::Replace, true);
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        for font_px in [14.0f32, 20.0] {
            for lang in UiLanguage::ALL {
                run_hud_matrix_case(
                    MatrixCase {
                        res_w,
                        res_h,
                        font_px,
                        lang,
                    },
                    &mut session,
                    &repo,
                    &mut atlas,
                    &fonts,
                );
            }
        }
    }
}

fn collect_rendered_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect, Rect)> {
    fn visit(shape: &egui::epaint::Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, clip, out);
                }
            }
            egui::epaint::Shape::Text(text) => {
                let rect = Rect::from_min_size(text.pos, text.galley.size());
                out.push((text.galley.text().to_owned(), rect, clip));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, clipped.clip_rect, &mut out);
    }
    out
}

#[test]
fn fixtures_overlay_auto_height_zero_vertical_and_horizontal_clip() {
    let (_tmp, repo, session) = setup_test_session("fixtures_auto_height");
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(res_w, res_h));
        for font_px in [14.0f32, 20.0] {
            for lang in UiLanguage::ALL {
                let egui_ctx = egui::Context::default();
                egui_ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                ui_state.select_bottom_tab(BottomDockTab::Fixtures);

                let mut hud = FloatingHudRects::default();
                let mut last_shapes = Vec::new();
                for frame in 1..=3u64 {
                    let out = egui_ctx.run(
                        RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            crate::ui::apply_editor_visuals(ctx);
                            apply_font_size_to_context(ctx, font_px);
                            let mut data = EditorUiContext {
                                session: &session,
                                repo: &repo,
                                designs: &[],
                                placement_hint: None,
                                catalog: None,
                                catalog_state: &catalog_state,
                                icon_atlas: &mut atlas,
                                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                                frame_index: frame,
                                mode: WorkspaceMode::Edit,
                                tool: EditTool::Move,
                                coord_space: CoordSpace::World,
                                snap: SnapSettings::default(),
                                active_ghost: None,
                                show_light_helpers: false,
                                show_snap_grid: false,
                                validation: None,
                                show_validation_highlights: true,
                                auto_attach_wall_mounted: true,
                                dpi_scale: 1.0,
                                status_toast: None,
                                gizmo_overlay: None,
                            };
                            let mut cmds = Vec::new();
                            hud = draw_floating_hud_measured(
                                ctx,
                                &mut ui_state,
                                &mut data,
                                &mut cmds,
                                |_| {},
                                None,
                            );
                        },
                    );
                    last_shapes = out.shapes;
                }

                let tag = format!("fixtures-auto {res_w:.0}x{res_h:.0}@{font_px:.0}px {lang:?}");
                assert_floating_hud_disjoint(&hud, screen, BottomDockTab::Fixtures, &tag);
                let overlay = hud.bottom_overlay.expect("fixtures overlay visible");
                let default_fixture_label = match lang {
                    UiLanguage::Ko => "기본값 (0)",
                    UiLanguage::En | UiLanguage::External(_) => "Default (0)",
                    UiLanguage::Ja => "初期設定 (0)",
                };
                let no_dye_label = match lang {
                    UiLanguage::Ko => "염색 없음",
                    UiLanguage::En | UiLanguage::External(_) => "No Dye",
                    UiLanguage::Ja => "染色なし",
                };
                let texts = collect_rendered_texts(&last_shapes);
                let mut found_default_combos = 0usize;
                let mut found_no_dye = 0usize;
                for (text, rect, clip) in &texts {
                    if !overlay.intersects(*rect) {
                        continue;
                    }
                    let effective_right = clip.right().min(overlay.right());
                    assert!(
                        rect.right() <= effective_right + 2.5,
                        "{tag}: text {text:?} clipped horizontally ({:.1} > {:.1})",
                        rect.right(),
                        effective_right
                    );
                    assert!(
                        rect.bottom() <= overlay.bottom() + 1.0,
                        "{tag}: text {text:?} clipped vertically at bottom ({:.1} > {:.1}, overlay={overlay:?}, clip={clip:?})",
                        rect.bottom(),
                        overlay.bottom()
                    );
                    assert!(
                        rect.top() >= overlay.top() - 1.0,
                        "{tag}: text {text:?} clipped vertically at top ({:.1} < {:.1})",
                        rect.top(),
                        overlay.top()
                    );
                    if text.contains(default_fixture_label) {
                        found_default_combos += 1;
                    }
                    if text == no_dye_label {
                        found_no_dye += 1;
                    }
                }
                assert!(
                    found_default_combos >= 2,
                    "{tag}: expected window & door '{default_fixture_label}' controls inside overlay, found {found_default_combos}"
                );
                assert_eq!(
                    found_no_dye, 0,
                    "{tag}: expected inline square dye swatches instead of standalone '{no_dye_label}' rows"
                );
            }
        }
    }
}

fn sample_design_summaries() -> Vec<DesignSummary> {
    vec![
        DesignSummary {
            id: PresetId::new("cozy-loft").expect("valid"),
            name: "Cozy Loft Fireplace".to_owned(),
            scope: ZoneScope::Interior,
            item_count: 6,
            preview_catalog_ids: vec![10, 20, 30, 40],
            updated_at_unix: 1_700_000_010,
        },
        DesignSummary {
            id: PresetId::new("tea-table").expect("valid"),
            name: "다실 테이블 세트".to_owned(),
            scope: ZoneScope::Interior,
            item_count: 3,
            preview_catalog_ids: vec![10, 20],
            updated_at_unix: 1_700_000_005,
        },
    ]
}

#[test]
fn designs_drawer_crud_ui_zero_clip() {
    let (_tmp, repo, mut session) = setup_test_session("designs_crud_ui");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [1.0, 0.0, 0.5],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    session.select(&[id1, id2], SelectionMode::Replace, true);

    let sample_designs = sample_design_summaries();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    let mut prompt_state = EditorUiState::new();
    prompt_state.open_save_design_prompt();
    assert!(prompt_state.bottom_dock_open);
    assert_eq!(prompt_state.bottom_tab, BottomDockTab::Designs);
    assert!(prompt_state.designs.focus_new_name);

    for lang in UiLanguage::ALL {
        for font_px in [14.0f32, 20.0] {
            let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 340.0));
            for populated in [false, true] {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                if populated {
                    ui_state.designs.rename_id = Some(sample_designs[0].id.clone());
                    ui_state.designs.rename_buffer = sample_designs[0].name.clone();
                    ui_state.designs.confirm_delete_id = Some(sample_designs[1].id.clone());
                }
                let designs_slice: &[DesignSummary] = if populated { &sample_designs } else { &[] };
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(container),
                        ..Default::default()
                    },
                    |egui_ctx| {
                        crate::ui::apply_editor_visuals(egui_ctx);
                        apply_font_size_to_context(egui_ctx, font_px);
                        let mut data = EditorUiContext {
                            session: &session,
                            repo: &repo,
                            designs: designs_slice,
                            placement_hint: None,
                            catalog: None,
                            catalog_state: &catalog_state,
                            icon_atlas: &mut atlas,
                            icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                            frame_index: 1,
                            mode: WorkspaceMode::Edit,
                            tool: EditTool::Move,
                            coord_space: CoordSpace::World,
                            snap: SnapSettings::default(),
                            active_ghost: None,
                            show_light_helpers: false,
                            show_snap_grid: false,
                            validation: None,
                            show_validation_highlights: true,
                            auto_attach_wall_mounted: true,
                            dpi_scale: 1.0,
                            status_toast: None,
                            gizmo_overlay: None,
                        };
                        let mut cmds = Vec::new();
                        egui::CentralPanel::default().show(egui_ctx, |ui| {
                            draw_designs_drawer(ui, &mut ui_state, &mut data, &mut cmds);
                        });
                    },
                );
                let tag = format!("designs pop={populated} px={font_px:.0} lang={lang:?}");
                check_clipped_shapes_for_overflow(&out.shapes, container, &tag);
            }
        }
    }
}

#[test]
fn designs_drawer_import_button_emits_command_even_without_selection() {
    use crate::ui::editor::designs_drawer::draw_designs_drawer;

    let (_tmp, repo, mut session) = setup_test_session("designs_import_btn");
    session.selection.clear();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts);
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);
    let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 260.0));

    let run_once = |ui_st: &mut EditorUiState,
                    atl: &mut IconAtlasCache,
                    events: Vec<egui::Event>|
     -> Vec<EditorUiCommand> {
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(container),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atl,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    draw_designs_drawer(ui, ui_st, &mut data, &mut cmds);
                });
            },
        );
        cmds
    };

    let _ = run_once(&mut ui_state, &mut atlas, Vec::new());
    let y = 18.0;
    let mut emitted = false;
    let mut x = 220.0;
    while x < 700.0 {
        let pos = Pos2::new(x, y);
        let cmds = run_once(
            &mut ui_state,
            &mut atlas,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        if cmds.contains(&EditorUiCommand::ImportCustomDesigns) {
            emitted = true;
            break;
        }
        x += 12.0;
    }
    assert!(emitted, "expected ImportCustomDesigns click emission");
}

const fn expect_ui_text(
    lang: UiLanguage,
    ko: &'static str,
    en: &'static str,
    ja: &'static str,
) -> &'static str {
    match lang {
        UiLanguage::Ko => ko,
        UiLanguage::En | UiLanguage::External(_) => en,
        UiLanguage::Ja => ja,
    }
}

fn run_gizmo_bar_and_ghost_snap_toggle_for_lang(
    lang: UiLanguage,
    session: &EditorSession,
    repo: &PresetRepository,
    sample_designs: &[DesignSummary],
    atlas: &mut IconAtlasCache,
    fonts: &egui::FontDefinitions,
) {
    let catalog_state = CatalogLoadState::Idle;
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let snap = SnapSettings {
        grid_step: Some(0.25),
        angle_step_deg: Some(15.0),
        free_float: false,
    };
    let active_ghost = Some(GhostState {
        yaw_rad: 0.0,
        elev_y: 0.0,
        surface_snap: true,
    });
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts.clone());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = lang;

    let mut last_shapes = Vec::new();
    for frame in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: sample_designs,
                    placement_hint: Some(crate::ui::editor::PlacementHint::Design {
                        id: "cozy-loft",
                        name: "Cozy Loft Fireplace",
                        count: 6,
                    }),
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap,
                    active_ghost,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let _ = draw_editor_workspace(egui_ctx, &mut ui_state, &mut data, |_| {}, None);
            },
        );
        last_shapes = out.shapes;
    }
    let texts = collect_rendered_texts(&last_shapes);
    let gizmo_word = expect_ui_text(lang, "기즈모", "Gizmo", "ギズモ");
    let snap_word = expect_ui_text(lang, "표면스냅", "Surface Snap", "表面スナップ");
    assert!(
        texts.iter().any(|(t, _, _)| t == gizmo_word),
        "{lang:?}: missing '{gizmo_word}' in {:?}",
        texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
    );
    assert!(
        !texts
            .iter()
            .any(|(t, _, _)| t == "1 선택" || t == "2 이동" || t == "3 회전")
    );
    assert!(
        texts
            .iter()
            .any(|(t, _, _)| t.contains("Cozy Loft Fireplace") && t.contains('6'))
    );
    let snap_hits: Vec<Rect> = texts
        .iter()
        .filter(|(t, _, _)| t == snap_word)
        .map(|(_, r, _)| *r)
        .collect();
    assert_eq!(snap_hits.len(), 1);
    assert!(snap_hits[0].top() > screen.height() * 0.5);
    let click_pos = snap_hits[0].center();
    let mut emitted = Vec::new();
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |egui_ctx| {
            let mut data = EditorUiContext {
                session,
                repo,
                designs: sample_designs,
                placement_hint: Some(crate::ui::editor::PlacementHint::Design {
                    id: "cozy-loft",
                    name: "Cozy Loft Fireplace",
                    count: 6,
                }),
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 3,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Move,
                coord_space: CoordSpace::World,
                snap,
                active_ghost,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            emitted =
                draw_editor_workspace(egui_ctx, &mut ui_state, &mut data, |_| {}, None).commands;
        },
    );
    assert!(
        emitted.contains(&EditorUiCommand::SetSnapSettings(SnapSettings {
            grid_step: Some(0.25),
            angle_step_deg: Some(15.0),
            free_float: true,
        }))
    );
}

#[test]
fn simplified_gizmo_bar_and_ghost_snap_toggle() {
    let (_tmp, repo, session) = setup_test_session("gizmo_ghost_bar");
    let sample_designs = sample_design_summaries();
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();
    for lang in UiLanguage::ALL {
        run_gizmo_bar_and_ghost_snap_toggle_for_lang(
            lang,
            &session,
            &repo,
            &sample_designs,
            &mut atlas,
            &fonts,
        );
    }
}

fn sample_all_validation_issues(partner_id: ObjectId) -> Vec<ValidationIssue> {
    vec![
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::InvalidTransform,
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::WrongScope {
                expected: ZoneScope::Interior,
                actual: ZoneScope::Exterior,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::OutOfBounds {
                pos: [50.0, 0.0, 0.0],
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::PileLimitOverlap {
                other_id: partner_id,
                other_catalog_id: 10,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::TotalSlotLimitExceeded {
                used: 405,
                limit: 400,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::SpecialCategoryCapExceeded {
                kind: SpecialCapKind::Aquarium,
                used: 11,
                limit: 10,
            },
        },
    ]
}

#[test]
fn validation_outliner_filter_and_localized_issue_texts() {
    let (_tmp, _repo, mut session) = setup_test_session("validation_filter_texts");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [1.0, 0.2, 0.5],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    let (id3, _) = session
        .spawn_object(
            30,
            1030,
            Transform3D {
                pos: [99.0, 0.0, 0.0],
                rotation_rad: 0.0,
            },
            102,
        )
        .expect("spawn 3");

    let gid = GroupId(std::num::NonZeroU64::new(1).expect("non-zero"));
    session.document.interior.furniture[1].group_id = Some(gid);
    let groups = [ObjectGroup {
        id: gid,
        parent_id: None,
        name: "Collapsed Group".to_owned(),
        color_rgb: None,
        collapsed: true,
        hidden: false,
        locked: false,
    }];

    let mut report = ValidationReport::default();
    let mut err_val_2 = ObjectValidation::default();
    err_val_2.push(
        ValidationSeverity::Error,
        ValidationIssueKind::PileLimitOverlap {
            other_id: id1,
            other_catalog_id: 10,
        },
    );
    report.per_object.insert(id2, err_val_2);
    let mut err_val = ObjectValidation::default();
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::OutOfBounds {
            pos: [99.0, 0.0, 0.0],
        },
    );
    report.per_object.insert(id3, err_val);
    report.error_object_count = 2;
    report.total_errors = 2;

    let outliner = OutlinerDrawerState {
        filter: OutlinerFilter::Issues,
        ..OutlinerDrawerState::default()
    };
    let objects = &session.document.interior.furniture;
    let rows = build_outliner_rows(
        &outliner,
        objects,
        &groups,
        ZoneScope::Interior,
        None,
        Some(&report),
    );
    let obj_ids: Vec<ObjectId> = rows
        .iter()
        .filter_map(|r| match r {
            OutlinerRow::Object { obj_idx, .. } => Some(objects[*obj_idx].id),
            OutlinerRow::Group { .. } => None,
        })
        .collect();
    assert_eq!(
        obj_ids,
        vec![id2, id3],
        "Issues filter must surface retail error items (including inside collapsed groups) and exclude ok item {id1:?}"
    );

    let all_issues = sample_all_validation_issues(id1);
    for lang in UiLanguage::ALL {
        for issue in &all_issues {
            let text =
                format_validation_issue(issue, lang, None, ZoneScope::Interior, &session.document);
            assert!(
                !text.trim().is_empty(),
                "{lang:?}: empty text for {issue:?}"
            );
        }
        let tip = format_object_issues_tooltip(
            &all_issues,
            lang,
            None,
            ZoneScope::Interior,
            &session.document,
        );
        assert!(tip.contains('✕'));
        let summary = format_report_summary_tooltip(
            &report,
            true,
            lang,
            None,
            ZoneScope::Interior,
            &session.document,
        );
        assert!(!summary.is_empty());
    }
}

fn check_validation_hud_case(
    case: &MatrixCase,
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    report: &ValidationReport,
    atlas: &mut IconAtlasCache,
) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(case.res_w, case.res_h));
    let catalog_state = CatalogLoadState::Idle;

    let mut hud = FloatingHudRects::default();
    let mut last_shapes = Vec::new();
    for pass in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, case.font_px);
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: Some(report),
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                hud = draw_floating_hud_measured(
                    egui_ctx,
                    ui_state,
                    &mut data,
                    &mut cmds,
                    |_| {},
                    None,
                );
            },
        );
        last_shapes = out.shapes;
    }
    let tag = format!(
        "val-hud {:.0}x{:.0}@{:.0}px {:?}",
        case.res_w, case.res_h, case.font_px, case.lang
    );
    assert_floating_hud_disjoint(&hud, screen, BottomDockTab::Catalog, &tag);
    check_clipped_shapes_for_overflow(&last_shapes, screen, &tag);

    let texts = collect_rendered_texts(&last_shapes);
    let alert_title = match case.lang {
        UiLanguage::Ko => "배치 규칙 위반",
        UiLanguage::En | UiLanguage::External(_) => "Placement Rule Violation",
        UiLanguage::Ja => "配置ルール違反",
    };
    assert!(
        texts.iter().any(|(t, _, _)| t.contains(alert_title)),
        "{tag}: missing inspector validation alert title '{alert_title}'"
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "1" || t == "✕1"),
        "{tag}: missing footer validation badge count '1'"
    );
}

fn check_validation_options_case(
    case: &MatrixCase,
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    report: &ValidationReport,
    atlas: &mut IconAtlasCache,
) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(case.res_w, case.res_h));
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;

    ui_state.options_modal_open = true;
    ui_state.options_tab = OptionsTab::Interface;
    let opt_out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, case.font_px);
            let data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 3,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: Some(report),
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let mut actions = UiActions::default();
            let mut opt_args = OptionsModalArgs {
                display: OptionsDisplayInfo {
                    width: case.res_w as u32,
                    height: case.res_h as u32,
                    is_borderless: true,
                    effective_ppp: 1.0,
                },
                camera: &mut camera,
                options: &mut options,
                limit_inactive_fps: &mut limit_inactive_fps,
                wheel_mode: &mut wheel_mode,
                locks: SyncUiLocks::default(),
                actions: &mut actions,
            };
            draw_options_modal(egui_ctx, ui_state, &data, &mut opt_args);
        },
    );
    let opt_tag = format!(
        "val-opt {:.0}x{:.0}@{:.0}px {:?}",
        case.res_w, case.res_h, case.font_px, case.lang
    );
    check_clipped_shapes_for_overflow(&opt_out.shapes, screen, &opt_tag);
}

#[test]
fn validation_hud_inspector_outliner_and_options_zero_clip_matrix() {
    let (_tmp, repo, mut session) = setup_test_session("validation_ui_matrix");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [99.0, 0.2, 0.0],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    session.select(&[id2], SelectionMode::Replace, true);

    let mut report = ValidationReport::default();
    let mut err_val = ObjectValidation::default();
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::OutOfBounds {
            pos: [99.0, 0.2, 0.0],
        },
    );
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::PileLimitOverlap {
            other_id: id1,
            other_catalog_id: 10,
        },
    );
    report.per_object.insert(id2, err_val);
    report.error_object_count = 1;
    report.total_errors = 2;

    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        for font_px in [14.0f32, 20.0] {
            for lang in UiLanguage::ALL {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                ui_state.outliner.filter = OutlinerFilter::Issues;
                ui_state.right_dock_open = true;
                ui_state.right_tab = RightDockTab::Scene;
                let case = MatrixCase {
                    res_w,
                    res_h,
                    font_px,
                    lang,
                };
                check_validation_hud_case(
                    &case,
                    &ctx,
                    &mut ui_state,
                    &session,
                    &repo,
                    &report,
                    &mut atlas,
                );
                check_validation_options_case(
                    &case,
                    &ctx,
                    &mut ui_state,
                    &session,
                    &repo,
                    &report,
                    &mut atlas,
                );
            }
        }
    }
}

#[test]
fn global_slot_limit_only_hides_per_object_blame_and_keeps_summary_badge() {
    let (_tmp, repo, mut session) = setup_test_session("global_slot_limit_ui");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    session.select(&[id1], SelectionMode::Replace, true);

    let report = ValidationReport {
        per_object: Default::default(),
        global_issues: vec![ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::TotalSlotLimitExceeded {
                used: 151,
                limit: 150,
            },
        }],
        error_object_count: 0,
        total_errors: 1,
    };

    let outliner = OutlinerDrawerState {
        filter: OutlinerFilter::Issues,
        ..OutlinerDrawerState::default()
    };
    let rows = build_outliner_rows(
        &outliner,
        &session.document.interior.furniture,
        &[],
        ZoneScope::Interior,
        None,
        Some(&report),
    );
    assert!(
        rows.is_empty(),
        "Global slot limit alone must not mark any single item under OutlinerFilter::Issues"
    );

    let tip = format_report_summary_tooltip(
        &report,
        true,
        UiLanguage::Ko,
        None,
        ZoneScope::Interior,
        &session.document,
    );
    assert!(tip.contains("151") && tip.contains("150"));

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.right_dock_open = true;
    ui_state.right_tab = RightDockTab::Scene;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut last_shapes = Vec::new();
    for pass in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: Some(&report),
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                let _ = draw_floating_hud_measured(
                    egui_ctx,
                    &mut ui_state,
                    &mut data,
                    &mut cmds,
                    |_| {},
                    None,
                );
            },
        );
        last_shapes = out.shapes;
    }
    let texts = collect_rendered_texts(&last_shapes);
    assert!(
        !texts.iter().any(|(t, _, _)| t.contains("배치 규칙 위반")),
        "Inspector must not show per-item Placement Rule Violation card for global slot overflow"
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "1" || t == "✕1"),
        "Footer validation badge must still report global slot overflow count '1'"
    );
}

#[test]
fn exterior_drawer_without_catalog_or_stored_section_smoke() {
    let (_tmp, repo, mut session) = setup_test_session("ext_ui");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.active_scope = ZoneScope::Exterior;

    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for lang in UiLanguage::ALL {
        for font_px in [14.0f32, 20.0] {
            for width in [400.0f32, 700.0, 1100.0] {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                ui_state.bottom_dock_open = true;
                ui_state.bottom_tab = BottomDockTab::Fixtures;

                let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0));
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |egui_ctx| {
                        apply_font_size_to_context(egui_ctx, font_px);
                        egui::CentralPanel::default().show(egui_ctx, |ui| {
                            let mut data = EditorUiContext {
                                session: &session,
                                repo: &repo,
                                designs: &[],
                                placement_hint: None,
                                catalog: None,
                                catalog_state: &catalog_state,
                                icon_atlas: &mut atlas,
                                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                                frame_index: 1,
                                mode: WorkspaceMode::Edit,
                                tool: EditTool::Move,
                                coord_space: CoordSpace::World,
                                snap: SnapSettings::default(),
                                active_ghost: None,
                                show_light_helpers: false,
                                show_snap_grid: false,
                                validation: None,
                                show_validation_highlights: true,
                                auto_attach_wall_mounted: true,
                                dpi_scale: 1.0,
                                status_toast: None,
                                gizmo_overlay: None,
                            };
                            let mut cmds = Vec::new();
                            crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                                ui,
                                &mut ui_state,
                                &mut data,
                                &mut cmds,
                            );
                        });
                    },
                );
            }
        }
    }
}

fn click_events_at(pos: Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn mock_united_catalog() -> crate::catalog::HousingCatalog {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{DistrictDefaultPreset, FixtureEntry, FixtureSlotKind};

    let mut cat = HousingCatalog::from_furniture_and_pile_limits(Vec::new(), Vec::new());
    cat.add_test_stain(StainEntry {
        id: 0,
        shade: 0,
        sub_order: 0,
        item_id: 0,
        srgb: [72, 78, 92],
        linear_rgb: [0.06, 0.07, 0.1],
        is_metallic: false,
        is_housing_applicable: true,
        name: "염색 없음".to_owned(),
        alias_name: "No Color".to_owned(),
        name_folded: fold_text("염색 없음"),
        alias_folded: fold_text("No Color"),
        chosung: String::new(),
    });
    cat.add_test_stain(StainEntry {
        id: 1,
        shade: 2,
        sub_order: 1,
        item_id: 5729,
        srgb: [235, 235, 235],
        linear_rgb: [0.83, 0.83, 0.83],
        is_metallic: false,
        is_housing_applicable: true,
        name: "순백색".to_owned(),
        alias_name: "Pure White".to_owned(),
        name_folded: fold_text("순백색"),
        alias_folded: fold_text("Pure White"),
        chosung: String::new(),
    });
    cat.presets.push(DistrictDefaultPreset {
        preset_id: 262_150,
        place_name_id: 23,
        housing_size: 2,
        exterior_items: [30_201, 30_202, 30_203, 30_204],
        interior_items: [0; 10],
        exterior_fixtures: [201, 202, 203, 204],
        interior_fixtures: [0; 10],
    });
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::UnitedExterior,
        fixture_id: 0x50001,
        item_id: 30_001,
        plot_size: Some(2),
        united_part_ids: Some([101, 102, 103, 104, 105, 106, 107, 108]),
        dye_count: 1,
        icon_id: 0,
        name: "카페 외벽 (대형)".to_owned(),
        alias_name: "Cafe Exterior Wall (Large)".to_owned(),
        name_folded: fold_text("카페 외벽 (대형)"),
        alias_folded: fold_text("Cafe Exterior Wall (Large)"),
        chosung: String::new(),
    });
    for (kind, id, item_id, ko, en) in [
        (
            FixtureSlotKind::Roof,
            201,
            30_201,
            "라벤더 기본 지붕",
            "Glade Roof",
        ),
        (
            FixtureSlotKind::ExteriorWall,
            202,
            30_202,
            "라벤더 기본 외벽",
            "Glade Walls",
        ),
        (
            FixtureSlotKind::ExteriorWindow,
            203,
            30_203,
            "라벤더 기본 창문",
            "Glade Window",
        ),
        (
            FixtureSlotKind::ExteriorDoor,
            204,
            30_204,
            "라벤더 기본 출입문",
            "Glade Door",
        ),
    ] {
        cat.fixtures.push(FixtureEntry {
            domain: ZoneScope::Exterior,
            kind,
            fixture_id: id,
            item_id,
            plot_size: Some(2),
            united_part_ids: None,
            dye_count: 1,
            icon_id: 0,
            name: ko.to_owned(),
            alias_name: en.to_owned(),
            name_folded: fold_text(ko),
            alias_folded: fold_text(en),
            chosung: String::new(),
        });
    }
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Interior,
        kind: FixtureSlotKind::InteriorWindow,
        fixture_id: 301,
        item_id: 30_301,
        plot_size: None,
        united_part_ids: None,
        dye_count: 1,
        icon_id: 0,
        name: "라벤더 실내 창문".to_owned(),
        alias_name: "Glade Interior Window".to_owned(),
        name_folded: fold_text("라벤더 실내 창문"),
        alias_folded: fold_text("Glade Interior Window"),
        chosung: String::new(),
    });
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::Roof,
        fixture_id: 10,
        item_id: 30_010,
        plot_size: Some(2),
        united_part_ids: None,
        dye_count: 1,
        icon_id: 0,
        name: "단독 지붕".to_owned(),
        alias_name: "Standalone Roof".to_owned(),
        name_folded: fold_text("단독 지붕"),
        alias_folded: fold_text("Standalone Roof"),
        chosung: String::new(),
    });
    cat
}

struct FixturesHarness<'a> {
    ctx: egui::Context,
    screen: Rect,
    repo: &'a PresetRepository,
    catalog: &'a crate::catalog::HousingCatalog,
    catalog_state: CatalogLoadState,
    atlas: IconAtlasCache,
}

impl<'a> FixturesHarness<'a> {
    fn new(repo: &'a PresetRepository, catalog: &'a crate::catalog::HousingCatalog) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(build_ui_font_definitions());
        Self {
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0)),
            repo,
            catalog,
            catalog_state: CatalogLoadState::Idle,
            atlas: IconAtlasCache::new(),
        }
    }

    fn run(
        &mut self,
        session: &EditorSession,
        events: Vec<egui::Event>,
        ui_state: &mut EditorUiState,
    ) -> (Vec<egui::epaint::ClippedShape>, Vec<EditorUiCommand>) {
        let mut cmds = Vec::new();
        let out = self.ctx.run(
            RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut data = EditorUiContext {
                        session,
                        repo: self.repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: Some(self.catalog),
                        catalog_state: &self.catalog_state,
                        icon_atlas: &mut self.atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: 1,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                        ui, ui_state, &mut data, &mut cmds,
                    );
                });
            },
        );
        (out.shapes, cmds)
    }
}

#[test]
fn united_exterior_locks_individual_slots_and_unequips_cleanly() {
    use crate::db::StoredHouseExterior;
    use mirage_housing::editor::document::ExteriorSection;

    let catalog = mock_united_catalog();
    let default_ext = StoredHouseExterior::default();
    assert!(
        catalog
            .active_united_exterior(&default_ext, HouseSize::Large)
            .is_none()
    );
    let expected_default =
        catalog.default_exterior_for(HousingDistrict::LavenderBeds, HouseSize::Large);
    assert_eq!(
        (
            expected_default.roof_id,
            expected_default.walls_id,
            expected_default.windows_id,
            expected_default.door_id
        ),
        (201, 202, 203, 204)
    );

    let mut united_ext = StoredHouseExterior::default();
    united_ext.apply_united_parts([101, 102, 103, 104, 105, 106, 107, 108]);
    let found = catalog
        .active_united_exterior(&united_ext, HouseSize::Large)
        .expect("matches Large united exterior");
    assert_eq!(found.fixture_id, 0x50001);
    assert!(
        catalog
            .active_united_exterior(&united_ext, HouseSize::Small)
            .is_none()
    );
    assert!(
        catalog
            .active_united_exterior(&united_ext, HouseSize::Apartment)
            .is_none()
    );

    let (_tmp, repo, mut session) = setup_test_session("united_lock");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Exterior;
    session.document.exterior = Some(ExteriorSection {
        fixtures: united_ext,
        ..ExteriorSection::default()
    });

    let mut harness = FixturesHarness::new(&repo, &catalog);
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    let (shapes, cmds) = harness.run(&session, Vec::new(), &mut ui_state);
    assert!(cmds.is_empty());
    let texts = collect_rendered_texts(&shapes);
    let active_united_heading = texts
        .iter()
        .find(|(t, _, _)| t.contains("적용 중인 일체형 외벽"))
        .map(|(_, r, _)| *r)
        .expect("right card heading rendered");
    let picker_lbl_rect_active = texts
        .iter()
        .find(|(t, _, _)| t.contains("일체형 외벽 프리셋"))
        .map(|(_, r, _)| *r)
        .expect("left column united preset label rendered");
    assert!(
        picker_lbl_rect_active.left() < 300.0
            && active_united_heading.left() > picker_lbl_rect_active.right(),
        "united exterior preset picker ({picker_lbl_rect_active:?}) must stay in column 1 to the left of active card ({active_united_heading:?})"
    );
    assert!(texts.iter().any(|(t, _, _)| t.contains("카페 외벽 (대형)")));
    assert!(texts.iter().any(|(t, _, _)| t.contains("일체형 외벽 잠금")));
    assert!(
        !texts.iter().any(|(t, _, _)| t.contains("기본 요소")
            || t.contains("추가 요소")
            || t.contains("부품 #101")
            || t.contains("Fixture #101")),
        "individual exterior cards must be hidden when united exterior is active"
    );
    let unequip_rect = texts
        .iter()
        .find(|(t, _, _)| t.contains("해제 / 개별 외장 사용"))
        .map(|(_, r, _)| *r)
        .expect("unequip button rendered");

    let (_, unequip_cmds) = harness.run(
        &session,
        click_events_at(unequip_rect.center()),
        &mut ui_state,
    );
    assert_eq!(
        unequip_cmds,
        vec![EditorUiCommand::SetExteriorFixtures {
            fixtures: Box::new(expected_default.clone()),
        }]
    );

    session.document.exterior.as_mut().unwrap().fixtures = expected_default;
    let (restored_shapes, _) = harness.run(&session, Vec::new(), &mut ui_state);
    let restored_texts = collect_rendered_texts(&restored_shapes);
    let picker_lbl_rect_restored = restored_texts
        .iter()
        .find(|(t, _, _)| t.contains("일체형 외벽 프리셋"))
        .map(|(_, r, _)| *r)
        .expect("restored left column united preset label rendered");
    assert!(
        (picker_lbl_rect_active.left() - picker_lbl_rect_restored.left()).abs() < 4.0,
        "united exterior picker left position shifted from {} to {}",
        picker_lbl_rect_active.left(),
        picker_lbl_rect_restored.left()
    );
    assert!(
        restored_texts
            .iter()
            .any(|(t, _, _)| t.contains("기본 요소"))
    );
    assert!(
        restored_texts
            .iter()
            .any(|(t, _, _)| t.contains("라벤더 기본 지붕"))
    );
    assert!(
        restored_texts
            .iter()
            .any(|(t, _, _)| t.contains("추가 요소"))
    );
    assert!(
        !restored_texts
            .iter()
            .any(|(t, _, _)| t == "No Color" || t == "염색 없음"),
        "inline square dye swatch replaces full-width second-line dye trigger rows"
    );
}

#[test]
fn house_size_change_opens_confirm_modal_and_confirm_emits_reset() {
    let (_tmp, repo, mut session) = setup_test_session("size_confirm");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::En;

    let mut run_fixtures_and_modals =
        |events: Vec<egui::Event>, ui_state: &mut EditorUiState, session: &EditorSession| {
            let mut cmds = Vec::new();
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |egui_ctx| {
                    apply_font_size_to_context(egui_ctx, 14.0);
                    let mut data = EditorUiContext {
                        session,
                        repo: &repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: &mut atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: 1,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                            ui, ui_state, &mut data, &mut cmds,
                        );
                    });
                    crate::ui::editor::presets_drawer::draw_modals(
                        egui_ctx, ui_state, &data, &mut cmds,
                    );
                },
            );
            (out.shapes, cmds)
        };

    // Frame 1: locate Size combo showing "Large (L)" in Interior scope, click to open popup.
    let (shapes1, _) = run_fixtures_and_modals(Vec::new(), &mut ui_state, &session);
    let texts1 = collect_rendered_texts(&shapes1);
    let size_combo_rect = texts1
        .iter()
        .find(|(t, _, _)| t == "Large (L)")
        .map(|(_, r, _)| *r)
        .expect("size combo rendered");
    let (_, cmds2) = run_fixtures_and_modals(
        click_events_at(size_combo_rect.center()),
        &mut ui_state,
        &session,
    );
    assert!(cmds2.is_empty());

    // Frame 3: popup lays out; click "Small (S)" -> sets pending_size_change without emitting command!
    let (shapes3, _) = run_fixtures_and_modals(Vec::new(), &mut ui_state, &session);
    let texts3 = collect_rendered_texts(&shapes3);
    let small_opt_rect = texts3
        .iter()
        .find(|(t, _, _)| t == "Small (S)")
        .map(|(_, r, _)| *r)
        .expect("Small (S) option in size dropdown");
    let (_, cmds4) = run_fixtures_and_modals(
        click_events_at(small_opt_rect.center()),
        &mut ui_state,
        &session,
    );
    assert!(
        cmds4.is_empty(),
        "size click must NOT mutate immediately: {cmds4:?}"
    );
    assert_eq!(
        ui_state.pending_size_change,
        Some((HouseSize::Small, HousingDistrict::LavenderBeds))
    );
    assert!(ui_state.has_open_modal());

    // Frame 5: modal rendered; click Confirm -> emits ConfirmHouseSizeReset.
    let (shapes5, _) = run_fixtures_and_modals(Vec::new(), &mut ui_state, &session);
    let texts5 = collect_rendered_texts(&shapes5);
    let confirm_rect = texts5
        .iter()
        .find(|(t, _, _)| t.contains("Change Size & Reset"))
        .map(|(_, r, _)| *r)
        .expect("confirm button in size reset modal");
    let (_, cmds6) = run_fixtures_and_modals(
        click_events_at(confirm_rect.center()),
        &mut ui_state,
        &session,
    );
    assert_eq!(
        cmds6,
        vec![EditorUiCommand::ConfirmHouseSizeReset {
            size: HouseSize::Small,
            district: HousingDistrict::LavenderBeds,
        }]
    );
    assert!(ui_state.pending_size_change.is_none());

    // Cancel and Escape dismiss cleanly across all 3 languages without emitting commands.
    for lang in UiLanguage::ALL {
        ui_state.ui_lang = lang;
        ui_state.pending_size_change = Some((HouseSize::Medium, HousingDistrict::Mist));
        let (modal_shapes, modal_cmds) =
            run_fixtures_and_modals(Vec::new(), &mut ui_state, &session);
        assert!(modal_cmds.is_empty());
        check_clipped_shapes_for_overflow(&modal_shapes, screen, "size-confirm-modal");
        assert!(ui_state.dismiss_top_modal());
        assert!(ui_state.pending_size_change.is_none());
    }
}

#[test]
fn exterior_surroundings_ward_picker_defaults_to_matching_size_plot() {
    use crate::housing_scene::ids::{ExteriorSurroundings, WardPlotMeta};

    let (_tmp, repo, mut session) = setup_test_session("ext_ward_picker");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Exterior;

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::En;
    ui_state.ward_plots_cache.insert(
        HousingDistrict::LavenderBeds,
        vec![
            WardPlotMeta {
                plot_number: 1,
                size: HouseSize::Small,
            },
            WardPlotMeta {
                plot_number: 2,
                size: HouseSize::Medium,
            },
            WardPlotMeta {
                plot_number: 3,
                size: HouseSize::Large,
            },
        ],
    );

    let mut run_ext =
        |events: Vec<egui::Event>, ui_state: &mut EditorUiState, session: &EditorSession| {
            let mut cmds = Vec::new();
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |egui_ctx| {
                    apply_font_size_to_context(egui_ctx, 14.0);
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        let mut data = EditorUiContext {
                            session,
                            repo: &repo,
                            designs: &[],
                            placement_hint: None,
                            catalog: None,
                            catalog_state: &catalog_state,
                            icon_atlas: &mut atlas,
                            icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                            frame_index: 1,
                            mode: WorkspaceMode::Edit,
                            tool: EditTool::Move,
                            coord_space: CoordSpace::World,
                            snap: SnapSettings::default(),
                            active_ghost: None,
                            show_light_helpers: false,
                            show_snap_grid: false,
                            validation: None,
                            show_validation_highlights: true,
                            auto_attach_wall_mounted: true,
                            dpi_scale: 1.0,
                            status_toast: None,
                            gizmo_overlay: None,
                        };
                        crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                            ui, ui_state, &mut data, &mut cmds,
                        );
                    });
                },
            );
            (out.shapes, cmds)
        };

    let (shapes, _) = run_ext(Vec::new(), &mut ui_state, &session);
    let texts = collect_rendered_texts(&shapes);
    assert!(
        texts.iter().any(|(t, _, _)| t == "Meadow Studio"),
        "Meadow Studio pill must render"
    );
    let flat_btn_rect = texts
        .iter()
        .find(|(t, _, _)| t == "Flat Studio")
        .map(|(_, r, _)| *r)
        .expect("Flat Studio button rendered");
    let (_, flat_cmds) = run_ext(
        click_events_at(flat_btn_rect.center()),
        &mut ui_state,
        &session,
    );
    assert_eq!(
        flat_cmds,
        vec![EditorUiCommand::SetExteriorSurroundings(
            ExteriorSurroundings::FlatStudio
        )]
    );
    let ward_btn_rect = texts
        .iter()
        .find(|(t, _, _)| t == "Residential Ward")
        .map(|(_, r, _)| *r)
        .expect("Residential Ward button rendered");
    let (_, cmds) = run_ext(
        click_events_at(ward_btn_rect.center()),
        &mut ui_state,
        &session,
    );
    assert_eq!(
        cmds,
        vec![EditorUiCommand::SetExteriorSurroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::LavenderBeds,
                plot_number: 3,
            }
        )]
    );

    // Switch session to Ward #3 (Large) and verify Ward plot combo ONLY offers Large plots (#3), never Small (#1) or Medium (#2).
    session
        .document
        .exterior
        .get_or_insert_with(Default::default)
        .surroundings = ExteriorSurroundings::Ward {
        district: HousingDistrict::LavenderBeds,
        plot_number: 3,
    };
    let (ward_shapes, _) = run_ext(Vec::new(), &mut ui_state, &session);
    let ward_texts = collect_rendered_texts(&ward_shapes);
    let plot_combo_rect = ward_texts
        .iter()
        .find(|(t, _, _)| t == "Plot #3 (L)")
        .map(|(_, r, _)| *r)
        .expect("Plot #3 (L) combo rendered");
    let (popup_shapes, _) = run_ext(
        click_events_at(plot_combo_rect.center()),
        &mut ui_state,
        &session,
    );
    let popup_texts = collect_rendered_texts(&popup_shapes);
    assert!(popup_texts.iter().any(|(t, _, _)| t == "Plot #3 (L)"));
    assert!(
        !popup_texts
            .iter()
            .any(|(t, _, _)| t.contains("(S)") || t.contains("(M)")),
        "Ward plot picker must exclude S/M plots when editing a Large house: {:?}",
        popup_texts.iter().map(|(t, _, _)| t).collect::<Vec<_>>()
    );
}

#[test]
fn renovations_filtered_by_house_size_in_fixtures_and_new_preset_modal() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::RenovationEntry;

    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(Vec::new(), Vec::new());
    catalog.renovations = vec![
        RenovationEntry {
            row_id: 1,
            territory_id: 282,
            house_size: Some(HouseSize::Small),
            icon_id: 82_101,
            name: "Mist Minimalist S".to_owned(),
            description: String::new(),
        },
        RenovationEntry {
            row_id: 2,
            territory_id: 283,
            house_size: Some(HouseSize::Medium),
            icon_id: 82_102,
            name: "Mist Minimalist M".to_owned(),
            description: String::new(),
        },
        RenovationEntry {
            row_id: 3,
            territory_id: 284,
            house_size: Some(HouseSize::Large),
            icon_id: 82_103,
            name: "Mist Minimalist L".to_owned(),
            description: String::new(),
        },
    ];

    let (_tmp, repo, mut session) = setup_test_session("reno_filter");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.active_scope = ZoneScope::Interior;

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::En;
    ui_state.new_preset_modal.open = true;
    ui_state.new_preset_modal.size = HouseSize::Medium;
    ui_state.new_preset_modal.renovation_row_id = 3; // Large -> must auto-reset when mismatched

    let mut run_ui = |events: Vec<egui::Event>, ui_state: &mut EditorUiState| {
        let mut cmds = Vec::new();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: Some(&catalog),
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                        ui, ui_state, &mut data, &mut cmds,
                    );
                });
                crate::ui::editor::presets_drawer::draw_modals(
                    egui_ctx, ui_state, &data, &mut cmds,
                );
            },
        );
        (out.shapes, cmds)
    };

    let (_shapes1, _) = run_ui(Vec::new(), &mut ui_state);
    assert_eq!(
        ui_state.new_preset_modal.renovation_row_id, 0,
        "incompatible renovation must reset when modal size mismatches"
    );
    // Close modal so it does not eat pointer input to the background fixtures panel.
    ui_state.new_preset_modal.open = false;
    let (shapes_panel, _) = run_ui(Vec::new(), &mut ui_state);
    let texts1 = collect_rendered_texts(&shapes_panel);
    let fixtures_reno_rect = texts1
        .iter()
        .find(|(t, _, _)| t == "0: District Default")
        .map(|(_, r, _)| *r)
        .expect("fixtures renovation combo rendered");
    let _ = run_ui(click_events_at(fixtures_reno_rect.center()), &mut ui_state);
    let (popup1, _) = run_ui(Vec::new(), &mut ui_state);
    let ptexts1 = collect_rendered_texts(&popup1);
    assert!(
        ptexts1
            .iter()
            .any(|(t, _, _)| t.contains("Mist Minimalist L"))
    );
    assert!(
        !ptexts1
            .iter()
            .any(|(t, _, _)| t.contains("Mist Minimalist S") || t.contains("Mist Minimalist M"))
    );
}

#[test]
fn atmosphere_panel_scopes_indoor_controls_and_omits_duplicates() {
    let (_tmp, repo, mut session) = setup_test_session("atmo_scope");
    session.document.shell.size = HouseSize::Large;
    let fonts = build_ui_font_definitions();
    let mut atlas = IconAtlasCache::default();
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(fonts);
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.right_tab = RightDockTab::Atmosphere;
    ui_state.right_dock_open = true;
    ui_state.bottom_dock_open = false;

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let weather_catalog = WeatherCatalog::default();
    let mut options = RenderOptions::default();
    let catalog_state = CatalogLoadState::Idle;

    let mut run_scope = |scope: ZoneScope| {
        session.document.shell.active_scope = scope;
        let mut texts = Vec::new();
        for pass in 0..2u64 {
            let out = egui_ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut data = EditorUiContext {
                        session: &session,
                        repo: &repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: &mut atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: pass + 1,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    crate::ui::apply_editor_visuals(ctx);
                    apply_font_size_to_context(ctx, ui_state.font_size_px);
                    let mut cmds = Vec::new();
                    let ui_lang = ui_state.ui_lang;
                    let active_scope = session.active_scope();
                    let _ = draw_floating_hud_measured(
                        ctx,
                        &mut ui_state,
                        &mut data,
                        &mut cmds,
                        |ui| {
                            let mut rargs = RenderDrawerArgs {
                                frame: RenderDrawerFrame {
                                    weather_catalog: &weather_catalog,
                                    telemetry: None,
                                },
                                options: &mut options,
                                active_scope,
                                locks: SyncUiLocks::default(),
                                ui_lang,
                            };
                            draw_render_drawer(ui, &mut rargs);
                        },
                        None,
                    );
                },
            );
            texts = collect_rendered_texts(&out.shapes);
        }
        texts
    };

    let indoor_texts = run_scope(ZoneScope::Interior);
    assert!(
        indoor_texts.iter().any(|(t, _, _)| t == "조명 밝기"),
        "Interior mode must show 조명 밝기"
    );
    assert!(
        indoor_texts.iter().any(|(t, _, _)| t == "최대 밝기")
            && indoor_texts.iter().any(|(t, _, _)| t == "소등"),
        "Interior mode must show 최대 밝기 and 소등 next to brightness slider"
    );
    assert!(
        !indoor_texts
            .iter()
            .any(|(t, _, _)| t.contains("카메라 프리셋")),
        "Camera presets must be removed"
    );
    assert_eq!(
        indoor_texts.iter().filter(|(t, _, _)| t == "07:00").count(),
        1,
        "Time preset 07:00 must not be duplicated in viewport helpers"
    );

    let outdoor_texts = run_scope(ZoneScope::Exterior);
    assert!(
        !outdoor_texts.iter().any(|(t, _, _)| t == "조명 밝기"),
        "Exterior mode must hide 조명 밝기"
    );
    assert!(
        !outdoor_texts
            .iter()
            .any(|(t, _, _)| t == "최대 밝기" || t == "소등"),
        "Exterior mode must hide 최대 밝기 and 소등"
    );
    assert!(
        outdoor_texts.iter().any(|(t, _, _)| t.contains("날씨")),
        "Exterior mode must show weather selector/label"
    );
    assert_eq!(
        outdoor_texts
            .iter()
            .filter(|(t, _, _)| t == "07:00")
            .count(),
        1,
        "Time preset 07:00 must appear once outdoors"
    );
}

#[test]
fn camera_fx_sliders_render_only_when_enabled() {
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 900.0));
    let weather_catalog = WeatherCatalog::default();
    let mut options = RenderOptions::default();

    let render_fx = |open_hdr: bool, opts: &mut RenderOptions| {
        let mut texts: Vec<(String, Rect, Rect)> = Vec::new();
        for pass in 0..2u64 {
            let events = if open_hdr && pass == 1 {
                texts
                    .iter()
                    .find(|(t, _, _)| t.contains("카메라 효과"))
                    .map(|(_, r, _)| click_events_at(r.center()))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(container),
                    events,
                    ..Default::default()
                },
                |egui_ctx| {
                    crate::ui::apply_editor_visuals(egui_ctx);
                    apply_font_size_to_context(egui_ctx, 14.0);
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        let mut args = RenderDrawerArgs {
                            frame: RenderDrawerFrame {
                                weather_catalog: &weather_catalog,
                                telemetry: None,
                            },
                            options: opts,
                            active_scope: ZoneScope::Interior,
                            locks: SyncUiLocks::default(),
                            ui_lang: UiLanguage::Ko,
                        };
                        draw_render_drawer(ui, &mut args);
                    });
                },
            );
            texts = collect_rendered_texts(&out.shapes);
        }
        texts
    };

    // Expand the Camera FX section with both toggles off: sliders must be absent.
    let disabled_texts = render_fx(true, &mut options);
    assert!(
        !disabled_texts
            .iter()
            .any(|(t, _, _)| t.contains("PNG 캡처") || t.contains("설정 열기")),
        "Quick action buttons (PNG 캡처, 설정 열기) must be removed from Atmosphere panel"
    );
    assert!(
        disabled_texts
            .iter()
            .any(|(t, _, _)| t.contains("피사계 심도")),
        "Camera FX section must be expanded"
    );
    assert!(
        !disabled_texts
            .iter()
            .any(|(t, _, _)| t == "초점 거리" || t == "조리개값" || t == "블러 강도"),
        "Disabled DOF and Motion Blur sliders must not reserve empty layout slots"
    );

    // Enable both toggles: corresponding sliders appear immediately.
    options.enable_dof = true;
    options.enable_motion_blur = true;
    let enabled_texts = render_fx(false, &mut options);
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "초점 거리"));
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "조리개값"));
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "블러 강도"));
}

#[test]
fn render_drawer_header_stats_gated_by_build_profile() {
    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
    let camera = Camera::default();
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 500.0));
    let run_with_telemetry = |with_telemetry: bool| {
        let mut opts = options;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(container),
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, 14.0);
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let telemetry = with_telemetry.then_some(crate::ui::panels::RenderTelemetry {
                        fps: 60.0,
                        frame_ms: 16.6,
                        draw_calls: 123,
                        triangles: 450_000,
                        sprint_active: false,
                        camera: &camera,
                    });
                    let mut args = RenderDrawerArgs {
                        frame: RenderDrawerFrame {
                            weather_catalog: &weather_catalog,
                            telemetry,
                        },
                        options: &mut opts,
                        active_scope: ZoneScope::Interior,
                        locks: SyncUiLocks::default(),
                        ui_lang: UiLanguage::Ko,
                    };
                    draw_render_drawer(ui, &mut args);
                });
            },
        );
        collect_rendered_texts(&out.shapes)
            .iter()
            .any(|(t, _, _)| t.contains("FPS") && t.contains("123d"))
    };
    assert!(
        run_with_telemetry(true),
        "header telemetry stats must render when telemetry is provided"
    );
    assert!(
        !run_with_telemetry(false),
        "header telemetry stats must be omitted when telemetry is None"
    );
}

#[test]
fn compact_panel_style_keeps_bars_full_and_panels_compact_zero_clip() {
    use crate::ui::editor::{DEFAULT_FONT_SIZE_PX, panel_font_size_px};

    assert!(panel_font_size_px(DEFAULT_FONT_SIZE_PX) < DEFAULT_FONT_SIZE_PX);

    let (_tmp, repo, mut session) = setup_test_session("compact_panels");
    let (obj_id, _) = session
        .spawn_object(1, 30001, Transform3D::default(), 100)
        .expect("place sample object");
    session.select(&[obj_id], SelectionMode::Replace, true);

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 960.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();

    for lang in UiLanguage::ALL {
        for font_px in [14.0f32, 18.0, 20.0] {
            let mut ui_state = EditorUiState::new();
            ui_state.ui_lang = lang;
            ui_state.set_font_size_px(font_px);
            ui_state.bottom_dock_open = true;
            ui_state.bottom_tab = BottomDockTab::Catalog;
            ui_state.right_dock_open = true;
            ui_state.right_tab = RightDockTab::Scene;

            let mut hud = FloatingHudRects::default();
            let mut last_shapes = Vec::new();
            for pass in 0..2u64 {
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |egui_ctx| {
                        let mut data = EditorUiContext {
                            session: &session,
                            repo: &repo,
                            designs: &[],
                            placement_hint: None,
                            catalog: None,
                            catalog_state: &catalog_state,
                            icon_atlas: &mut atlas,
                            icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                            frame_index: pass + 1,
                            mode: WorkspaceMode::Edit,
                            tool: EditTool::Move,
                            coord_space: CoordSpace::World,
                            snap: SnapSettings::default(),
                            active_ghost: None,
                            show_light_helpers: false,
                            show_snap_grid: false,
                            validation: None,
                            show_validation_highlights: true,
                            auto_attach_wall_mounted: true,
                            dpi_scale: 1.0,
                            status_toast: None,
                            gizmo_overlay: None,
                        };
                        crate::ui::apply_editor_visuals(egui_ctx);
                        apply_font_size_to_context(egui_ctx, ui_state.font_size_px);
                        let mut cmds = Vec::new();
                        hud = draw_floating_hud_measured(
                            egui_ctx,
                            &mut ui_state,
                            &mut data,
                            &mut cmds,
                            |_| {},
                            None,
                        );
                    },
                );
                last_shapes = out.shapes;
            }

            assert_floating_hud_disjoint(
                &hud,
                screen,
                BottomDockTab::Catalog,
                &format!("compact_{lang:?}_{font_px}"),
            );
            check_clipped_shapes_for_overflow(
                &last_shapes,
                screen,
                &format!("compact_{lang:?}_{font_px}"),
            );

            // Top-left bar, top-right utility strip, and bottom-left category rail stay full size.
            let rail = hud.category_rail.expect("category rail visible");
            let strip = hud.utility_strip.expect("utility strip visible");
            let pill = hud.top_left_pill.expect("top left pill visible");
            assert!(rail.width() >= 38.0 && strip.height() >= 36.0 && pill.height() >= 28.0);

            // Main panels honor compact bounds.
            let outliner = hud.outliner_card.expect("outliner visible");
            let overlay = hud.bottom_overlay.expect("bottom overlay visible");
            assert!(outliner.width() <= 320.5);
            if (font_px - 14.0).abs() < 0.01 {
                assert!(outliner.width() <= 250.5, "got {}", outliner.width());
            }
            assert!(overlay.width() <= 840.5 && overlay.height() <= 376.5);
        }
    }
}

fn right_click_events_at(pos: Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn collect_row_square_rects(
    shapes: &[egui::epaint::ClippedShape],
    row_center_y: f32,
    min_side: f32,
    max_side: f32,
) -> Vec<Rect> {
    fn visit(
        shape: &egui::epaint::Shape,
        row_center_y: f32,
        min_side: f32,
        max_side: f32,
        out: &mut Vec<Rect>,
    ) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, row_center_y, min_side, max_side, out);
                }
            }
            egui::epaint::Shape::Rect(rect_shape) => {
                let r = rect_shape.rect;
                if (r.center().y - row_center_y).abs() <= max_side * 0.5
                    && r.width() >= min_side
                    && r.width() <= max_side
                    && (r.width() - r.height()).abs() <= 1.5
                {
                    out.push(r);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, row_center_y, min_side, max_side, &mut out);
    }
    out
}

#[test]
fn inline_dye_square_swatch_opens_palette_and_clears_on_right_click() {
    use mirage_housing::editor::document::ExteriorSection;

    let catalog = mock_united_catalog();
    let (_tmp, repo, mut session) = setup_test_session("inline_dye_square");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Exterior;
    let mut ext_fix = catalog.default_exterior_for(HousingDistrict::LavenderBeds, HouseSize::Large);
    ext_fix.roof_stain = 1;
    session.document.exterior = Some(ExteriorSection {
        fixtures: ext_fix.clone(),
        ..ExteriorSection::default()
    });

    let mut harness = FixturesHarness::new(&repo, &catalog);
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    for width in [400.0f32, 700.0, 1100.0] {
        harness.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0));
        let (shapes, _) = harness.run(&session, Vec::new(), &mut ui_state);
        check_clipped_shapes_for_overflow(&shapes, harness.screen, &format!("inline_ext_{width}"));
        let texts = collect_rendered_texts(&shapes);
        assert!(
            !texts
                .iter()
                .any(|(t, _, _)| t == "염색 없음" || t == "No Color")
        );
    }

    harness.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let (ext_shapes, _) = harness.run(&session, Vec::new(), &mut ui_state);
    let ext_texts = collect_rendered_texts(&ext_shapes);
    let roof_label_rect = ext_texts
        .iter()
        .find(|(t, _, _)| t == "지붕")
        .map(|(_, r, _)| *r)
        .expect("roof slot label");
    let roof_btn_rect = ext_texts
        .iter()
        .find(|(t, _, _)| t.contains("라벤더 기본 지붕"))
        .map(|(_, r, _)| *r)
        .expect("roof dropdown label");
    let row_squares = collect_row_square_rects(&ext_shapes, roof_btn_rect.center().y, 14.0, 26.0);
    assert!(
        row_squares
            .iter()
            .any(|r| r.right() <= roof_label_rect.left() + 2.0),
        "roof slot must still render its left item icon even when an inline dye slot is present: squares={row_squares:?}, label={roof_label_rect:?}"
    );
    let roof_swatch_rect = row_squares
        .iter()
        .copied()
        .filter(|r| r.left() >= roof_btn_rect.right())
        .min_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("inline dye swatch on right of roof dropdown");
    let roof_swatch_pos = roof_swatch_rect.center();

    let _ = harness.run(&session, click_events_at(roof_swatch_pos), &mut ui_state);
    let (popup_shapes, _) = harness.run(&session, Vec::new(), &mut ui_state);
    let popup_texts = collect_rendered_texts(&popup_shapes);
    assert!(
        popup_texts
            .iter()
            .any(|(t, _, _)| t.contains("염색 없음 (0)")),
        "left-clicking inline dye square must open dye palette popover"
    );

    let (_, clear_cmds) = harness.run(
        &session,
        right_click_events_at(roof_swatch_pos),
        &mut ui_state,
    );
    let mut expected_cleared = ext_fix;
    expected_cleared.roof_stain = 0;
    assert_eq!(
        clear_cmds,
        vec![EditorUiCommand::SetExteriorFixtures {
            fixtures: Box::new(expected_cleared),
        }]
    );

    // Interior Window/Door rows also use inline square dye swatches (single row, no "염색 없음" row).
    session.document.shell.active_scope = ZoneScope::Interior;
    session.document.interior.fixtures.window_style = 301;
    session.document.interior.fixtures.window_stain = 1;
    let mut harness_int = FixturesHarness::new(&repo, &catalog);
    let mut ui_state_int = EditorUiState::new();
    ui_state_int.ui_lang = UiLanguage::Ko;

    let (int_shapes, _) = harness_int.run(&session, Vec::new(), &mut ui_state_int);
    check_clipped_shapes_for_overflow(&int_shapes, harness_int.screen, "inline_int_1100");
    let int_texts = collect_rendered_texts(&int_shapes);
    assert!(
        !int_texts
            .iter()
            .any(|(t, _, _)| t == "염색 없음" || t == "No Color")
    );
    let win_label_rect = int_texts
        .iter()
        .find(|(t, _, _)| t == "창문")
        .map(|(_, r, _)| *r)
        .expect("interior window slot label");
    let win_btn_rect = int_texts
        .iter()
        .find(|(t, _, _)| t.contains("라벤더 실내 창문"))
        .map(|(_, r, _)| *r)
        .expect("interior window dropdown label");
    let int_row_squares =
        collect_row_square_rects(&int_shapes, win_btn_rect.center().y, 14.0, 26.0);
    assert!(
        int_row_squares
            .iter()
            .any(|r| r.right() <= win_label_rect.left() + 2.0),
        "interior window slot must render its left item icon alongside inline dye swatch"
    );
    let win_swatch_rect = int_row_squares
        .iter()
        .copied()
        .filter(|r| r.left() >= win_btn_rect.right())
        .min_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("inline dye swatch on right of interior window dropdown");
    let win_swatch_pos = win_swatch_rect.center();
    let (_, int_clear_cmds) = harness_int.run(
        &session,
        right_click_events_at(win_swatch_pos),
        &mut ui_state_int,
    );
    let mut expected_int = session.document.interior.fixtures.clone();
    expected_int.window_stain = 0;
    assert_eq!(
        int_clear_cmds,
        vec![EditorUiCommand::SetInteriorFixtures {
            fixtures: Box::new(expected_int),
        }]
    );
}

#[test]
fn interior_window_door_locks_when_united_exterior_is_active() {
    use crate::db::StoredHouseExterior;
    use mirage_housing::editor::document::ExteriorSection;

    let catalog = mock_united_catalog();
    let mut united_ext = StoredHouseExterior::default();
    united_ext.apply_united_parts([101, 102, 103, 104, 105, 106, 107, 108]);

    let (_tmp, repo, mut session) = setup_test_session("united_int_lock");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Interior;
    session.document.interior.fixtures.window_style = 301;
    session.document.exterior = Some(ExteriorSection {
        fixtures: united_ext,
        ..ExteriorSection::default()
    });

    let mut harness = FixturesHarness::new(&repo, &catalog);
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    let (shapes, cmds) = harness.run(&session, Vec::new(), &mut ui_state);
    assert!(cmds.is_empty());
    let texts = collect_rendered_texts(&shapes);
    assert!(
        texts
            .iter()
            .any(|(t, _, _)| t.contains("창문·출입문 스타일과 염색이 외장재에 고정됩니다")),
        "active united exterior must show locked window/door notice in interior fixtures"
    );
    assert!(
        !texts.iter().any(|(t, _, _)| t.contains("라벤더 실내 창문")),
        "editable interior window dropdown must not render while united exterior is active"
    );
}

#[test]
fn theme_tokens_and_sizing_contract() {
    use crate::ui::editor::theme::{self, Thumb};

    for (actual, expected) in [
        (theme::sp::XS, 2.0),
        (theme::sp::S, 4.0),
        (theme::sp::M, 6.0),
        (theme::sp::L, 8.0),
        (theme::sp::XL, 12.0),
    ] {
        assert_eq!(actual, expected);
    }
    assert_eq!(
        (
            theme::radius::CTRL,
            theme::radius::CARD,
            theme::radius::SHELL
        ),
        (4, 6, 10)
    );

    for (color, expected_alpha) in [
        (theme::GLASS_HUD_BG, 190),
        (theme::GLASS_OVERLAY_BG, 212),
        (theme::GLASS_SECTION_BG, 10),
        (theme::GLASS_INPUT_BG, 225),
        (theme::GLASS_INPUT_HOVER_BG, 240),
        (theme::GLASS_INPUT_STROKE, 28),
        (theme::GLASS_BORDER, 20),
        (theme::GLASS_HAIRLINE, 16),
        (theme::GLASS_ROW_HOVER, 14),
        (theme::GLASS_DANGER_BG, 228),
        (theme::GLASS_FILL_SUBTLE, 13),
        (theme::GLASS_FILL_HOVER, 26),
        (theme::GLASS_FILL_PRESSED, 36),
        (theme::GLASS_ACCENT_TINT, 46),
        (theme::GLASS_ACCENT_TINT_HOVER, 64),
        (theme::GLASS_DANGER_TINT, 30),
        (theme::GLASS_DANGER_TINT_HOVER, 52),
        (theme::GLASS_DANGER_TINT_PRESSED, 70),
    ] {
        assert_eq!(color.a(), expected_alpha);
    }
    assert_eq!(theme::GLASS_PANEL_BG, theme::GLASS_HUD_BG);

    assert_ne!(theme::GLASS_TEXT, theme::GLASS_TEXT_DIM);
    assert_ne!(theme::GLASS_TEXT_DIM, theme::GLASS_MUTED);
    assert_ne!(theme::GLASS_MUTED, theme::GLASS_DISABLED);
    assert_eq!(theme::GLASS_WARN_TEXT, Color32::from_rgb(240, 150, 110));
    assert_eq!(theme::GLASS_DANGER_TEXT, Color32::from_rgb(255, 198, 198));
    assert_eq!(
        (theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z),
        (
            Color32::from_rgb(240, 108, 108),
            Color32::from_rgb(108, 216, 138),
            Color32::from_rgb(104, 176, 248),
        )
    );

    assert_eq!(
        (
            theme::thumb(Thumb::Row),
            theme::thumb(Thumb::Card),
            theme::thumb(Thumb::Tile),
        ),
        (16.0, 24.0, 44.0)
    );
}

#[test]
fn theme_frames_and_control_height_contract() {
    use crate::ui::editor::theme;

    let shell = theme::shell_frame();
    assert_eq!(shell.fill, theme::GLASS_HUD_BG);
    assert_eq!(
        shell.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let overlay = theme::overlay_frame();
    assert_eq!(overlay.fill, theme::GLASS_OVERLAY_BG);
    assert_eq!(
        overlay.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let section = theme::section_frame();
    assert_eq!(section.fill, theme::GLASS_SECTION_BG);
    assert_eq!(section.stroke, egui::Stroke::NONE);
    assert_eq!(
        section.corner_radius,
        egui::CornerRadius::same(theme::radius::CARD)
    );

    let selected = theme::selected_section_frame();
    assert_eq!(selected.fill, theme::GLASS_ACCENT_TINT);
    assert_eq!(selected.stroke, egui::Stroke::NONE);

    let banner = theme::banner_frame(theme::GLASS_AMBER);
    assert_eq!(banner.fill, theme::GLASS_BAR_BG);
    assert_eq!(banner.stroke.color, theme::GLASS_AMBER);

    let modal = theme::modal_frame();
    assert_eq!(
        modal.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let ctx = egui::Context::default();
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                apply_panel_compact_style(ui.style_mut(), DEFAULT_FONT_SIZE_PX);
                let ch = theme::control_h(ui);
                assert!((18.0..=24.0).contains(&ch));
                assert_eq!(theme::row_h(ui), (ch + 2.0).round());
                assert_eq!(theme::icon_btn_side(ui), ch);
            });
        },
    );
}

#[test]
fn theme_shared_widgets_render_and_interact_cleanly() {
    use crate::ui::editor::theme::{self, ButtonTone};

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 420.0));
    let mut seg_val = 0u8;
    let run_pass = |seg_val: &mut u8, events: Vec<egui::Event>| {
        let mut changed = false;
        let mut seg_target = Pos2::ZERO;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    apply_panel_compact_style(ui.style_mut(), DEFAULT_FONT_SIZE_PX);
                    theme::shell_frame().show(ui, |ui| {
                        let seg_resp = ui.scope(|ui| {
                            theme::segmented(
                                ui,
                                seg_val,
                                &[
                                    (0u8, "Alpha", "First"),
                                    (1u8, "Beta", "Second"),
                                    (2u8, "Gamma", "Third"),
                                ],
                            )
                        });
                        changed = seg_resp.inner;
                        seg_target = seg_resp.response.rect.center();

                        theme::section_header(ui, Some(IconKind::Info), "Theme Section", |ui| {
                            let _ = theme::icon_btn(
                                ui,
                                IconKind::Trash,
                                ButtonTone::Danger,
                                true,
                                "Delete",
                            );
                        });
                        theme::hairline(ui);
                        theme::section_frame().show(ui, |ui| {
                            let b1 =
                                theme::toned_button(ui, "Primary", ButtonTone::Primary, true, true);
                            let b2 = theme::toned_button(
                                ui,
                                "Secondary",
                                ButtonTone::Secondary,
                                false,
                                true,
                            );
                            let b3 =
                                theme::toned_button(ui, "Ghost", ButtonTone::Ghost, false, true);
                            let b4 =
                                theme::toned_button(ui, "Danger", ButtonTone::Danger, false, false);
                            theme::paint_left_accent_bar(
                                ui.painter(),
                                b1.rect,
                                theme::GLASS_ACCENT,
                            );
                            assert!(theme::hover_row_visible(ui, b2.rect, true));
                            assert!(!theme::hover_row_visible(ui, b3.rect, false));
                            assert!(b1.sense.senses_click());
                            assert!(!b4.sense.senses_click());
                        });

                        let _ = theme::swatch_chip(
                            ui,
                            Color32::from_rgb(180, 90, 60),
                            false,
                            true,
                            18.0,
                        );
                        let _ = theme::swatch_chip(ui, Color32::TRANSPARENT, true, false, 18.0);

                        theme::labeled_row(ui, "Offset", 60.0, |ui, width| {
                            theme::apply_recessed_input_visuals(ui);
                            assert_eq!(ui.visuals().widgets.hovered.expansion, 0.0);
                            assert_eq!(ui.visuals().widgets.active.expansion, 0.0);
                            assert_eq!(
                                ui.visuals().widgets.hovered.bg_stroke.color,
                                theme::GLASS_BTN_STROKE
                            );
                            assert_eq!(
                                ui.visuals().widgets.active.bg_stroke.color,
                                theme::GLASS_ACCENT
                            );
                            let mut text = String::from("0.25");
                            ui.add(egui::TextEdit::singleline(&mut text).desired_width(width));
                        });

                        assert!(!theme::empty_state(
                            ui,
                            IconKind::Search,
                            "Nothing here",
                            Some("Clear")
                        ));
                    });
                });
            },
        );
        (out, changed, seg_target)
    };

    let (_, changed_init, seg_target) = run_pass(&mut seg_val, Vec::new());
    assert!(!changed_init);

    // Click second segment ("Beta")
    let (out, changed, _) = run_pass(
        &mut seg_val,
        vec![
            egui::Event::PointerMoved(seg_target),
            egui::Event::PointerButton {
                pos: seg_target,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: seg_target,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(changed);
    assert_eq!(seg_val, 1);
    assert!(!out.shapes.is_empty());
}

#[test]
fn outliner_d4_hover_target_and_row_cache_invariants() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_d4");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 10)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(2, 1002, Transform3D::default(), 11)
        .expect("spawn 2");
    let (id3, _) = session
        .spawn_object(3, 1003, Transform3D::default(), 12)
        .expect("spawn 3");
    let scope = session.active_scope();

    // Lock id1; select [id1, id2]; id3 stays unselected.
    session.document.interior.furniture[0].locked = true;
    session.select(&[id1, id2], SelectionMode::Replace, true);

    let objs = &session.document.interior.furniture;
    // Hovered row in multi-selection -> batch target with Delete enabled (id2 is unlocked)
    let target_in_sel = compute_row_action_target(&objs[0], false, &session, scope);
    assert_eq!(
        target_in_sel,
        RowActionTarget {
            batch_count: Some(2),
            target_ids: vec![id1, id2],
            can_delete: true,
        }
    );

    // Hovered row outside multi-selection -> single target (id3 only)
    let target_outside = compute_row_action_target(&objs[2], false, &session, scope);
    assert_eq!(
        target_outside,
        RowActionTarget {
            batch_count: None,
            target_ids: vec![id3],
            can_delete: true,
        }
    );

    // Single locked item selected -> single target, delete disabled
    session.select(&[id1], SelectionMode::Replace, true);
    let target_single_locked = compute_row_action_target(
        &session.document.interior.furniture[0],
        false,
        &session,
        scope,
    );
    assert_eq!(
        target_single_locked,
        RowActionTarget {
            batch_count: None,
            target_ids: vec![id1],
            can_delete: false,
        }
    );

    // Multi-selection where all items are locked (id1 locked, id2 via group lock) -> can_delete false
    let gid = session.document.allocate_group_id();
    session
        .document
        .interior
        .groups
        .push(mock_group(gid.0.get(), "Locked G"));
    session.document.interior.groups[0].locked = true;
    session.document.interior.furniture[1].group_id = Some(gid);
    session.select(&[id1, id2], SelectionMode::Replace, true);
    let target_all_locked = compute_row_action_target(
        &session.document.interior.furniture[1],
        true,
        &session,
        scope,
    );
    assert!(!target_all_locked.can_delete);
    assert_eq!(target_all_locked.batch_count, Some(2));

    // Headless hover over selected row in draw_outliner_drawer_measured caches rows and tracks group collapse
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    let card_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(266.0, 326.0));
    let ctx = egui::Context::default();
    let mut render_once = |sess: &EditorSession, st: &mut EditorUiState| {
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(card_rect),
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, st.font_size_px);
                let mut data = EditorUiContext {
                    session: sess,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let _ = draw_outliner_drawer_measured(ui, st, &mut data, &mut cmds);
                });
            },
        );
        cmds
    };

    let _ = render_once(&session, &mut ui_state);
    // Group row + 2 group members (id2 in group) + 2 ungrouped (id1, id3) = 4 rows
    assert_eq!(ui_state.outliner.cached_rows.len(), 4);

    // Collapsing the group without bumping history revision must invalidate cached_rows
    session.document.interior.groups[0].collapsed = true;
    let _ = render_once(&session, &mut ui_state);
    assert_eq!(ui_state.outliner.cached_rows.len(), 3);
}

#[test]
fn outliner_d4_hover_buttons_emit_batch_and_single_commands() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_d4_clicks");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 10)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(2, 1002, Transform3D::default(), 11)
        .expect("spawn 2");
    let (id3, _) = session
        .spawn_object(3, 1003, Transform3D::default(), 12)
        .expect("spawn 3");
    session.select(&[id1, id2], SelectionMode::Replace, true);

    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    let card_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(266.0, 260.0));
    let ctx = egui::Context::default();

    let mut run_rows = |events: Vec<egui::Event>| -> Vec<EditorUiCommand> {
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(card_rect),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let objs = &session.document.interior.furniture;
                    draw_object_row(
                        ui,
                        &objs[0],
                        false,
                        None,
                        &mut ui_state,
                        &mut data,
                        &mut cmds,
                    );
                    draw_object_row(
                        ui,
                        &objs[2],
                        false,
                        None,
                        &mut ui_state,
                        &mut data,
                        &mut cmds,
                    );
                });
            },
        );
        cmds
    };

    // Frame 1: prime layout, then hover & click the Trash N button on row 0 (selected id1)
    let _ = run_rows(Vec::new());
    let row_h = outliner_row_height(14.0);
    let btn_side = (row_h - 2.0).clamp(16.0, 24.0);
    // Row 0 starts around top margin (~8px); hover over row 0 center first so hover buttons appear
    let row0_hover = Pos2::new(120.0, 8.0 + row_h * 0.5);
    let _ = run_rows(vec![egui::Event::PointerMoved(row0_hover)]);
    // Click near the rightmost button (Trash N) on row 0
    let row0_trash = Pos2::new(card_rect.right() - 16.0, 8.0 + row_h * 0.5);
    let cmds_sel_del = run_rows(vec![
        egui::Event::PointerMoved(row0_trash),
        egui::Event::PointerButton {
            pos: row0_trash,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: row0_trash,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(
        cmds_sel_del.contains(&EditorUiCommand::DeleteSelected),
        "expected DeleteSelected when clicking Trash on multi-selected row, got {cmds_sel_del:?}"
    );

    // Click Eye button on row 0 (two buttons left of Trash N)
    let row0_eye = Pos2::new(row0_trash.x - btn_side * 2.5 - 10.0, row0_hover.y);
    let cmds_sel_hide = run_rows(vec![
        egui::Event::PointerMoved(row0_eye),
        egui::Event::PointerButton {
            pos: row0_eye,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: row0_eye,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(
        cmds_sel_hide.contains(&EditorUiCommand::SetObjectsHidden {
            ids: vec![id1, id2],
            hidden: true,
        }),
        "expected SetObjectsHidden for [id1, id2], got {cmds_sel_hide:?}"
    );

    // Hover & click Trash on row 1 (unselected id3) -> DeleteObjects(vec![id3])
    let row1_y = 8.0 + row_h + 3.0 + row_h * 0.5;
    let _ = run_rows(vec![egui::Event::PointerMoved(Pos2::new(120.0, row1_y))]);
    let row1_trash = Pos2::new(card_rect.right() - 16.0, row1_y);
    let cmds_unsel_del = run_rows(vec![
        egui::Event::PointerMoved(row1_trash),
        egui::Event::PointerButton {
            pos: row1_trash,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: row1_trash,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(
        cmds_unsel_del.contains(&EditorUiCommand::DeleteObjects(vec![id3])),
        "expected DeleteObjects([id3]) when clicking Trash on unselected row, got {cmds_unsel_del:?}"
    );
}

#[test]
fn outliner_rows_and_footer_stay_inside_card_width() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_width_overflow");
    for i in 0..40u32 {
        let _ = session.spawn_object(
            (i + 1) as u16,
            1001 + i,
            Transform3D::default(),
            100 + u64::from(i),
        );
    }
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let report = mirage_housing::editor::validation::ValidationReport {
        error_object_count: 13,
        total_errors: 13,
        ..Default::default()
    };
    for font_px in [12.0f32, 14.0, 16.0, 18.0] {
        let inner = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(231.0, 300.0));
        let ctx = egui::Context::default();
        let mut ui_state = EditorUiState::new();
        ui_state.set_font_size_px(font_px);
        let mut measured = None;
        let mut list_ui_right = 0.0;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, font_px);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: Some(&report),
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    crate::ui::editor::apply_panel_compact_style(child.style_mut(), font_px);
                    measured = Some(draw_outliner_drawer_measured(
                        &mut child,
                        &mut ui_state,
                        &mut data,
                        &mut cmds,
                    ));
                    list_ui_right = child.min_rect().right();
                });
            },
        );
        let m = measured.unwrap();
        for (name, right) in [
            ("header", m.header.right()),
            ("list", m.list.right()),
            ("footer", m.footer.right()),
            ("card content", list_ui_right),
        ] {
            assert!(
                right <= inner.right() + 0.5,
                "outliner {name} overflows card at {font_px}px: right={right} > {}",
                inner.right()
            );
        }
    }
}

#[test]
fn preset_menu_keeps_shortcuts_out_of_labels() {
    use crate::keybinds::{KeyBindings, KeyCombo, ShortcutAction};
    use crate::ui::editor::top_bar::{PresetMenuAction, preset_menu_entries};
    let defaults = KeyBindings::default();
    for lang in [UiLanguage::Ko, UiLanguage::En, UiLanguage::Ja] {
        let entries = preset_menu_entries(lang, &defaults);
        assert_eq!(entries.len(), 15);
        assert_eq!(entries.iter().filter(|e| e.is_none()).count(), 4);
        for (action, label, shortcut) in entries.iter().flatten() {
            assert!(
                !label.contains("Ctrl"),
                "{lang:?}: shortcut leaked into label {label:?}"
            );
            assert!(
                !label.to_ascii_lowercase().contains("world.db"),
                "{lang:?}: unexpected world.db menu option {label:?}"
            );
            assert!(shortcut.is_empty() || shortcut.starts_with("Ctrl+"));
            if *action == PresetMenuAction::Open {
                assert_eq!(shortcut, "Ctrl+O");
            }
            if *action == PresetMenuAction::Settings {
                assert_eq!(shortcut, "Ctrl+,");
            }
        }
    }
    let mut custom = defaults;
    custom.assign(ShortcutAction::OpenSettings, KeyCombo::ctrl(b'P' as u16));
    let entries = preset_menu_entries(UiLanguage::En, &custom);
    let settings_shortcut = entries
        .iter()
        .flatten()
        .find(|(action, _, _)| *action == PresetMenuAction::Settings)
        .map(|(_, _, s)| s.as_str());
    assert_eq!(settings_shortcut, Some("Ctrl+P"));
}

#[test]
fn presets_drawer_import_button_emits_json_import_directly() {
    use crate::ui::editor::presets_drawer::draw_presets_drawer;
    let (_tmp, repo, session) = setup_test_session("presets-import");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(crate::ui::build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(360.0, 640.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    let mut frame_texts = Vec::new();
    let mut import_pos = None;
    let out1 = egui_ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            let mut data = EditorUiContext {
                session: &session,
                repo: &repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 1,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: true,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let mut commands = Vec::new();
            egui::CentralPanel::default().show(ctx, |ui| {
                draw_presets_drawer(ui, &mut ui_state, &data, &mut commands);
            });
            let _ = &mut data;
        },
    );
    for clipped in &out1.shapes {
        if let egui::Shape::Text(text) = &clipped.shape {
            let s = text.galley.text();
            if s == "가져오기" {
                import_pos = Some(text.visual_bounding_rect().center());
            }
            frame_texts.push(s.to_owned());
        }
    }
    assert!(
        !frame_texts.iter().any(|t| t.contains("world.db")),
        "unexpected world.db text in presets drawer: {frame_texts:?}"
    );
    let click_pos = import_pos.expect("import button text rendered");
    let mut commands = Vec::new();
    let click_events = |pressed| {
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for pressed in [true, false] {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: click_events(pressed),
                ..Default::default()
            },
            |ctx| {
                let data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 2,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: true,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(ctx, |ui| {
                    draw_presets_drawer(ui, &mut ui_state, &data, &mut commands);
                });
            },
        );
    }
    assert_eq!(commands, vec![EditorUiCommand::ImportJsonFile]);
}

#[test]
fn scroll_hover_gate_suppresses_hover_during_scroll_and_partial_clip() {
    use crate::ui::editor::theme;
    let ctx = egui::Context::default();
    let list_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 140.0));
    let step = |time: f64, events: Vec<egui::Event>| -> (Option<usize>, bool, bool) {
        let mut hovered_row = None;
        let mut sliver_raw_hit = false;
        let mut sliver_gated_hit = false;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(list_rect),
                time: Some(time),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(egui_ctx, |ui| {
                        theme::VScroll::new("mp_test_scroll_hover")
                            .max_height(list_rect.height())
                            .auto_shrink([false, false])
                            .hover_gate(true)
                            .show(ui, |ui| {
                                let clip = ui.clip_rect();
                                let sliver = Rect::from_min_size(
                                    Pos2::new(clip.left(), clip.top() - 14.0),
                                    Vec2::new(ui.available_width(), 22.0),
                                );
                                sliver_raw_hit = ui.rect_contains_pointer(sliver);
                                sliver_gated_hit = theme::row_hovered_in_scroll(ui, sliver);
                                for idx in 0..20 {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 22.0),
                                        egui::Sense::hover(),
                                    );
                                    if rect.intersects(ui.clip_rect())
                                        && theme::row_hovered_in_scroll(ui, rect)
                                    {
                                        hovered_row = Some(idx);
                                    }
                                }
                            });
                    });
            },
        );
        (hovered_row, sliver_raw_hit, sliver_gated_hit)
    };

    let cursor_row1 = Pos2::new(60.0, 32.0);
    let _ = step(1.0, vec![egui::Event::PointerMoved(cursor_row1)]);
    let (hovered_idle, _, _) = step(1.05, vec![egui::Event::PointerMoved(cursor_row1)]);
    assert_eq!(
        hovered_idle,
        Some(1),
        "unscrolled visible row under pointer must hover"
    );

    // Wheel scroll with stationary pointer immediately suppresses hover reveal.
    let (hovered_wheel, _, _) = step(
        1.07,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -30.0),
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        hovered_wheel, None,
        "wheel scrolling must suppress row hover"
    );

    // Drain egui's exponential smooth-scroll frames at 60 FPS; hover must stay suppressed.
    for k in 1..=15 {
        let t = 1.07 + 0.016 * (k as f64);
        let (h, _, _) = step(t, Vec::new());
        assert_eq!(
            h, None,
            "smooth-scroll settle frame {k} must stay suppressed"
        );
    }

    // Even after grace window elapses, stationary pointer does NOT pop hover back in.
    let (hovered_settled, _, _) = step(1.60, Vec::new());
    assert_eq!(
        hovered_settled, None,
        "stationary pointer after scroll must remain suppressed"
    );

    // Deliberate pointer movement (>= 3px) re-enables hover on the newly aligned row;
    // half-clipped sliver stays false even when raw rect_contains_pointer is true.
    let cursor_moved = Pos2::new(66.0, 34.0);
    let (hovered_moved, _, _) = step(1.62, vec![egui::Event::PointerMoved(cursor_moved)]);
    assert!(
        hovered_moved.is_some(),
        "deliberate pointer move must restore row hover"
    );

    let (_, sliver_raw, sliver_gated) =
        step(1.64, vec![egui::Event::PointerMoved(Pos2::new(66.0, 3.0))]);
    assert!(
        sliver_raw,
        "pointer must actually sit inside top 8px sliver"
    );
    assert!(
        !sliver_gated,
        "half-clipped sliver row at top edge must not trigger hover"
    );
}

#[test]
fn vscroll_handle_stays_clamped_inside_track_at_extremes() {
    use crate::ui::editor::theme;

    let track = Rect::from_min_max(Pos2::new(100.0, 11.0), Pos2::new(106.0, 309.0));
    let inner_h = 300.0;
    let content_h = 13_090.0; // 595 items
    let max_offset = content_h - inner_h;

    let top_handle = theme::compute_vscroll_handle_rect(track, inner_h, content_h, 0.0);
    assert_eq!(top_handle.top(), track.top());
    assert!(top_handle.bottom() <= track.bottom());
    assert!(top_handle.height() >= theme::SCROLL_HANDLE_MIN_H - 0.01);

    let mid_handle =
        theme::compute_vscroll_handle_rect(track, inner_h, content_h, max_offset * 0.5);
    assert!(mid_handle.top() > track.top());
    assert!(mid_handle.bottom() < track.bottom());

    let bot_handle = theme::compute_vscroll_handle_rect(track, inner_h, content_h, max_offset);
    assert!((bot_handle.bottom() - track.bottom()).abs() <= 0.01);
    assert!(bot_handle.top() >= track.top());
    assert!(bot_handle.height() >= theme::SCROLL_HANDLE_MIN_H - 0.01);

    let ctx = egui::Context::default();
    crate::ui::apply_editor_visuals(&ctx);
    assert!(!ctx.style().spacing.scroll.floating);
}

struct WorkspaceTestFrame<'a> {
    screen: Rect,
    events: Vec<egui::Event>,
    frame_index: u64,
    mode: WorkspaceMode,
    tool: EditTool,
    coord_space: CoordSpace,
    status_toast: Option<crate::ui::editor::StatusToast<'a>>,
    session: &'a EditorSession,
    repo: &'a PresetRepository,
    catalog_state: &'a CatalogLoadState,
}

fn run_workspace_test_frame(
    egui_ctx: &egui::Context,
    frame: WorkspaceTestFrame<'_>,
    atlas: &mut IconAtlasCache,
    ui_state: &mut EditorUiState,
) -> (Vec<egui::epaint::ClippedShape>, Vec<EditorUiCommand>) {
    let mut cmds = Vec::new();
    let out = egui_ctx.run(
        RawInput {
            screen_rect: Some(frame.screen),
            events: frame.events,
            ..Default::default()
        },
        |ctx| {
            let mut data = EditorUiContext {
                session: frame.session,
                repo: frame.repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: frame.catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: frame.frame_index,
                mode: frame.mode,
                tool: frame.tool,
                coord_space: frame.coord_space,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: frame.status_toast,
                gizmo_overlay: None,
            };
            cmds = draw_editor_workspace(ctx, ui_state, &mut data, |_| {}, None).commands;
        },
    );
    (out.shapes, cmds)
}

#[test]
fn view_mode_shows_restore_toast_and_hover_pill() {
    let (_tmp, repo, session) = setup_test_session("view_mode_overlay");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    let toast = crate::ui::editor::StatusToast {
        message: "HUD 숨김 · Tab 또는 Esc로 복귀",
        is_warning: false,
    };
    let mut toast_shapes = Vec::new();
    let mut toast_cmds = Vec::new();
    for pass in 0..2 {
        (toast_shapes, toast_cmds) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: Vec::new(),
                frame_index: 1 + pass,
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: Some(toast),
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    assert!(toast_cmds.is_empty());
    assert!(
        collect_rendered_texts(&toast_shapes)
            .iter()
            .any(|(t, _, _)| t.contains("HUD 숨김"))
    );

    let corner = Pos2::new(screen.right() - 40.0, screen.top() + 20.0);
    let mut hover_shapes = Vec::new();
    for pass in 0..2 {
        (hover_shapes, _) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: vec![egui::Event::PointerMoved(corner)],
                frame_index: 2 + pass,
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    let click_pos = collect_rendered_texts(&hover_shapes)
        .into_iter()
        .find(|(t, _, _)| t == "HUD 표시")
        .expect("hovering corner reveals Show HUD pill")
        .1
        .center();
    let (_, restore_cmds) = run_workspace_test_frame(
        &egui_ctx,
        WorkspaceTestFrame {
            screen,
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            frame_index: 4,
            mode: WorkspaceMode::View,
            tool: EditTool::Select,
            coord_space: CoordSpace::World,
            status_toast: None,
            session: &session,
            repo: &repo,
            catalog_state: &catalog_state,
        },
        &mut atlas,
        &mut ui_state,
    );
    assert!(
        restore_cmds
            .iter()
            .any(|c| matches!(c, EditorUiCommand::SetWorkspaceMode(WorkspaceMode::Edit))),
        "clicking Show HUD must emit SetWorkspaceMode(Edit): {restore_cmds:?}"
    );
}

#[test]
fn top_bar_shows_rotate_and_axis_labels_and_single_stepper_stays_world() {
    let (_tmp, repo, mut session) = setup_test_session("top_bar_and_stepper");
    let (id1, _) = session
        .spawn_object(
            1,
            1001,
            Transform3D {
                pos: [0.0, 0.0, 0.0],
                rotation_rad: std::f32::consts::FRAC_PI_4,
            },
            100,
        )
        .unwrap();
    session.select(&[id1], SelectionMode::Replace, true);

    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;

    let mut edit_shapes = Vec::new();
    for pass in 0..2 {
        (edit_shapes, _) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: vec![egui::Event::PointerMoved(Pos2::new(10.0, 400.0))],
                frame_index: 1 + pass,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Rotate,
                coord_space: CoordSpace::Local,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    let edit_texts = collect_rendered_texts(&edit_shapes);
    assert!(edit_texts.iter().any(|(t, _, _)| t == "회전 기즈모"));
    assert!(edit_texts.iter().any(|(t, _, _)| t == "가구 축"));
    let plus_pos = edit_texts
        .iter()
        .find(|(t, rect, _)| t == "+" && rect.left() > screen.width() * 0.7)
        .expect("single-object inspector X + button")
        .1
        .center();
    let (_, step_cmds) = run_workspace_test_frame(
        &egui_ctx,
        WorkspaceTestFrame {
            screen,
            events: vec![
                egui::Event::PointerMoved(plus_pos),
                egui::Event::PointerButton {
                    pos: plus_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: plus_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            frame_index: 3,
            mode: WorkspaceMode::Edit,
            tool: EditTool::Rotate,
            coord_space: CoordSpace::Local,
            status_toast: None,
            session: &session,
            repo: &repo,
            catalog_state: &catalog_state,
        },
        &mut atlas,
        &mut ui_state,
    );
    assert!(
        step_cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::TranslateSelected {
                space: CoordSpace::World,
                ..
            }
        )),
        "single-object +/- stepper must use CoordSpace::World even in Item Axis mode: {step_cmds:?}"
    );
}

fn collect_filled_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(Rect, Color32)> {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, out);
                }
            }
            egui::epaint::Shape::Rect(rect_shape) if rect_shape.fill != Color32::TRANSPARENT => {
                out.push((rect_shape.rect, rect_shape.fill));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, &mut out);
    }
    out
}

fn collect_path_bounds(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, out);
                }
            }
            egui::epaint::Shape::Path(path) if !path.points.is_empty() => {
                out.push(path.visual_bounding_rect());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, &mut out);
    }
    out
}

fn render_options_modal_shapes(
    egui_ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    screen: Rect,
    events: Vec<egui::Event>,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) -> Vec<egui::epaint::ClippedShape> {
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut last_shapes = Vec::new();
    let mut pending_events = events;

    ui_state.options_modal_open = true;
    for pass in 0..2u64 {
        let out = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: std::mem::take(&mut pending_events),
                ..Default::default()
            },
            |ctx| {
                let data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1 + pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_state.font_size_px);
                let mut actions = UiActions::default();
                let mut opt_args = OptionsModalArgs {
                    display: OptionsDisplayInfo {
                        width: screen.width() as u32,
                        height: screen.height() as u32,
                        is_borderless: true,
                        effective_ppp: 1.0,
                    },
                    camera: &mut camera,
                    options: &mut options,
                    limit_inactive_fps: &mut limit_inactive_fps,
                    wheel_mode: &mut wheel_mode,
                    locks: SyncUiLocks::default(),
                    actions: &mut actions,
                };
                draw_options_modal(ctx, ui_state, &data, &mut opt_args);
            },
        );
        last_shapes = out.shapes;
    }
    last_shapes
}

#[derive(Debug)]
struct KeybindGeometryMetrics {
    header_to_first_row_gap: Option<f32>,
    camera_step_01: f32,
    camera_step_12: f32,
    max_label_keycap_dy: f32,
    max_zebra_label_dy: f32,
    max_reset_icon_dy: f32,
    checked_rows: usize,
    checked_zebra_actions: Vec<crate::keybinds::ShortcutAction>,
    checked_reset_icons: usize,
}

struct KeybindRenderShapes<'a> {
    texts: &'a [(String, Rect, Rect)],
    rects: &'a [(Rect, Color32)],
    paths: &'a [Rect],
}

fn assert_keybind_zebra_bg(
    rects: &[(Rect, Color32)],
    label_rect: Rect,
    keycap_text_rect: Rect,
    keycap_box: Rect,
    label_text: &str,
    tag: &str,
) -> f32 {
    let zebra_fill = crate::ui::editor::theme::GLASS_SECTION_BG.gamma_multiply(0.7);
    let zebra_bg = rects
        .iter()
        .filter(|(r, fill)| {
            *fill == zebra_fill
                && r.width() >= 250.0
                && r.left() <= label_rect.left()
                && r.right() >= keycap_box.right()
        })
        .map(|(r, _)| *r)
        .min_by(|a, b| {
            let da = (a.center().y - label_rect.center().y).abs();
            let db = (b.center().y - label_rect.center().y).abs();
            da.total_cmp(&db)
        })
        .unwrap_or_else(|| panic!("{tag}: missing zebra background rect for {label_text:?}"));

    let z_label_dy = (zebra_bg.center().y - label_rect.center().y).abs();
    let z_keycap_dy = (zebra_bg.center().y - keycap_text_rect.center().y).abs();
    assert!(
        z_label_dy <= 2.0 && z_keycap_dy <= 2.0,
        "{tag} [{label_text}]: zebra bg cy={:.2} vs label cy={:.2} (dy={z_label_dy:.2}) / keycap cy={:.2} (dy={z_keycap_dy:.2})",
        zebra_bg.center().y,
        label_rect.center().y,
        keycap_text_rect.center().y
    );
    assert!(
        zebra_bg.top() <= label_rect.top() + 0.5 && label_rect.bottom() <= zebra_bg.bottom() + 0.5,
        "{tag} [{label_text}]: label {label_rect:?} extends outside zebra bg {zebra_bg:?}"
    );
    assert!(
        zebra_bg.top() <= keycap_box.top() + 0.5 && keycap_box.bottom() <= zebra_bg.bottom() + 0.5,
        "{tag} [{label_text}]: keycap box {keycap_box:?} extends outside zebra bg {zebra_bg:?}"
    );
    z_label_dy.max(z_keycap_dy)
}

fn assert_keybind_reset_icon(
    paths: &[Rect],
    label_rect: Rect,
    keycap_box: Rect,
    label_text: &str,
    tag: &str,
) -> f32 {
    let mut icon_bounds: Option<Rect> = None;
    let mut path_count = 0usize;
    for &pr in paths {
        let c = pr.center();
        if c.x >= keycap_box.left() - 36.0
            && c.x <= keycap_box.left()
            && (c.y - label_rect.center().y).abs() <= 18.0
        {
            path_count += 1;
            icon_bounds = Some(match icon_bounds {
                Some(acc) => acc.union(pr),
                None => pr,
            });
        }
    }
    let icon_rect = icon_bounds.unwrap_or_else(|| {
        panic!("{tag} [{label_text}]: missing Undo reset icon for modified keybind")
    });
    assert!(
        path_count >= 2,
        "{tag} [{label_text}]: expected Undo icon paths >= 2, got {path_count}"
    );
    let dy = (icon_rect.center().y - label_rect.center().y).abs();
    assert!(
        dy <= 1.5,
        "{tag} [{label_text}]: reset icon cy={:.2} vs label cy={:.2} (delta={dy:.2} > 1.5)",
        icon_rect.center().y,
        label_rect.center().y
    );
    dy
}

fn assert_keybind_row_geometry(
    action: crate::keybinds::ShortcutAction,
    idx_in_group: usize,
    ui_state: &EditorUiState,
    rendered: &KeybindRenderShapes<'_>,
    tag: &str,
) -> (Rect, Rect, f32, Option<f32>, Option<f32>) {
    let label_text = action.label(ui_state.ui_lang);
    let key_text = ui_state
        .keybinds
        .combo(action)
        .map_or_else(|| "-".to_owned(), |c| c.display_label());
    let keycap_fill = crate::ui::editor::theme::GLASS_FILL_SUBTLE;

    let (_, label_rect, label_clip) = *rendered
        .texts
        .iter()
        .find(|(t, _, _)| t == label_text)
        .unwrap_or_else(|| panic!("{tag}: missing keybind label {label_text:?}"));

    let keycap_boxes: Vec<Rect> = rendered
        .rects
        .iter()
        .filter(|(r, fill)| *fill == keycap_fill && r.width() >= 86.0 && r.height() >= 18.0)
        .map(|(r, _)| *r)
        .collect();

    let (keycap_text_rect, keycap_box) = rendered
        .texts
        .iter()
        .filter(|(t, r, _)| t == &key_text && r.left() >= label_rect.right() - 1.0)
        .filter_map(|(_, r, _)| {
            keycap_boxes
                .iter()
                .copied()
                .find(|box_r| box_r.contains(r.center()))
                .map(|box_r| (*r, box_r))
        })
        .min_by(|(a, _), (b, _)| {
            let da = (a.center().y - label_rect.center().y).abs();
            let db = (b.center().y - label_rect.center().y).abs();
            da.total_cmp(&db)
        })
        .unwrap_or_else(|| panic!("{tag}: missing keycap {key_text:?} for action {label_text:?}"));

    let label_keycap_dy = (label_rect.center().y - keycap_text_rect.center().y).abs();
    assert!(
        label_keycap_dy <= 1.5,
        "{tag} [{label_text}]: label cy={:.2} vs keycap text cy={:.2} (delta={label_keycap_dy:.2} > 1.5)",
        label_rect.center().y,
        keycap_text_rect.center().y
    );
    let box_dy = (label_rect.center().y - keycap_box.center().y).abs();
    assert!(
        box_dy <= 1.5,
        "{tag} [{label_text}]: label cy={:.2} vs keycap box cy={:.2} (delta={box_dy:.2} > 1.5)",
        label_rect.center().y,
        keycap_box.center().y
    );

    // `egui::Frame` only paints its background rect when the row intersects the scroll viewport.
    let row_visible = label_clip.intersects(label_rect) && label_clip.intersects(keycap_box);
    let zebra_dy = (idx_in_group % 2 == 1 && row_visible).then(|| {
        assert_keybind_zebra_bg(
            rendered.rects,
            label_rect,
            keycap_text_rect,
            keycap_box,
            label_text,
            tag,
        )
    });
    let reset_dy = (ui_state.keybinds.combo(action) != Some(action.default_combo())).then(|| {
        assert_keybind_reset_icon(rendered.paths, label_rect, keycap_box, label_text, tag)
    });

    (
        label_rect,
        keycap_box,
        label_keycap_dy.max(box_dy),
        zebra_dy,
        reset_dy,
    )
}

fn assert_keybind_tab_geometry(
    shapes: &[egui::epaint::ClippedShape],
    ui_state: &EditorUiState,
    tag: &str,
) -> KeybindGeometryMetrics {
    use crate::keybinds::{ShortcutAction, ShortcutGroup};

    let lang = ui_state.ui_lang;
    let texts = collect_rendered_texts(shapes);
    let rects = collect_filled_rects(shapes);
    let paths = collect_path_bounds(shapes);

    let cam_header_text = ShortcutGroup::Camera.label(lang);
    let cam_header = texts
        .iter()
        .find(|(t, _, _)| t == cam_header_text)
        .map(|(_, r, _)| *r);

    let mut header_to_first_row_gap = None;
    let mut camera_step_01 = 0.0f32;
    let mut camera_step_12 = 0.0f32;
    let mut max_label_keycap_dy = 0.0f32;
    let mut max_zebra_label_dy = 0.0f32;
    let mut max_reset_icon_dy = 0.0f32;
    let mut checked_rows = 0usize;
    let mut checked_zebra_actions = Vec::new();
    let mut checked_reset_icons = 0usize;

    let rendered = KeybindRenderShapes {
        texts: &texts,
        rects: &rects,
        paths: &paths,
    };
    for group in ShortcutGroup::ALL {
        let group_actions: Vec<ShortcutAction> = ShortcutAction::ALL
            .into_iter()
            .filter(|a| a.group() == group)
            .collect();
        let mut row_rects: Vec<(Rect, Rect)> = Vec::with_capacity(group_actions.len());
        for (idx, &action) in group_actions.iter().enumerate() {
            let (lbl_r, box_r, lk_dy, z_dy, rst_dy) =
                assert_keybind_row_geometry(action, idx, ui_state, &rendered, tag);
            checked_rows += 1;
            max_label_keycap_dy = max_label_keycap_dy.max(lk_dy);
            if let Some(dy) = z_dy {
                checked_zebra_actions.push(action);
                max_zebra_label_dy = max_zebra_label_dy.max(dy);
            }
            if let Some(dy) = rst_dy {
                checked_reset_icons += 1;
                max_reset_icon_dy = max_reset_icon_dy.max(dy);
            }
            row_rects.push((lbl_r, box_r));
        }

        if group == ShortcutGroup::Camera {
            if let Some(header_rect) = cam_header {
                let first_top = row_rects[0].0.top().min(row_rects[0].1.top());
                let gap = first_top - header_rect.bottom();
                assert!(
                    (0.0..24.0).contains(&gap),
                    "{tag}: camera header bottom={:.2} to first row top={:.2} gap={gap:.2} must be in [0, 24)",
                    header_rect.bottom(),
                    first_top
                );
                header_to_first_row_gap = Some(gap);
            }
            camera_step_01 = row_rects[1].0.center().y - row_rects[0].0.center().y;
            camera_step_12 = row_rects[2].0.center().y - row_rects[1].0.center().y;
            assert!(
                (camera_step_01 - camera_step_12).abs() <= 2.0,
                "{tag}: camera row steps must be uniform (step01={camera_step_01:.2}, step12={camera_step_12:.2})"
            );
        }

        let mut prev_single_step: Option<f32> = None;
        for pair in row_rects.windows(2) {
            let step = pair[1].0.center().y - pair[0].0.center().y;
            assert!(
                step > 18.0 && step <= 48.0,
                "{tag} ({group:?}): row center step={step:.2} must be in (18, 48]"
            );
            if (pair[0].0.height() - pair[1].0.height()).abs() <= 1.0 && pair[0].0.height() <= 24.0
            {
                if let Some(prev) = prev_single_step {
                    assert!(
                        (step - prev).abs() <= 2.0,
                        "{tag} ({group:?}): non-uniform row steps {prev:.2} vs {step:.2}"
                    );
                }
                prev_single_step = Some(step);
            } else {
                prev_single_step = None;
            }
        }
    }

    KeybindGeometryMetrics {
        header_to_first_row_gap,
        camera_step_01,
        camera_step_12,
        max_label_keycap_dy,
        max_zebra_label_dy,
        max_reset_icon_dy,
        checked_rows,
        checked_zebra_actions,
        checked_reset_icons,
    }
}

fn assert_interface_tab_client_copy(
    fonts: &egui::FontDefinitions,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) {
    let expected_copy = [
        (
            UiLanguage::Ko,
            "클라이언트 차이에 따라 누락된 가구 등은 플레이스홀더로 표시됩니다.",
        ),
        (
            UiLanguage::En,
            "Furnishings missing due to client differences are displayed as placeholders.",
        ),
        (
            UiLanguage::Ja,
            "クライアントの違いにより存在しない調度品などはプレースホルダーとして表示されます。",
        ),
    ];
    let modal_screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    for (lang, expected_notice) in expected_copy {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts.clone());
        let mut ui_state = EditorUiState::new();
        ui_state.ui_lang = lang;
        ui_state.options_tab = OptionsTab::Interface;

        let shapes = render_options_modal_shapes(
            &ctx,
            &mut ui_state,
            modal_screen,
            Vec::new(),
            session,
            repo,
            atlas,
        );
        let texts = collect_rendered_texts(&shapes);
        assert!(
            texts
                .iter()
                .all(|(t, _, _)| !t.contains("7.x") && !t.contains("7.58")),
            "Interface tab ({lang:?}) must not render '7.x' or '7.58' version copy: {:?}",
            texts
                .iter()
                .filter(|(t, _, _)| t.contains("7.x") || t.contains("7.58"))
                .map(|(t, _, _)| t.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            texts.iter().any(|(t, _, _)| t == expected_notice),
            "Interface tab ({lang:?}) missing expected placeholder copy {expected_notice:?}"
        );
    }
}

struct KeybindLayoutCase {
    size: Vec2,
    font_px: f32,
    lang: UiLanguage,
    modified: bool,
}

fn assert_keybind_layout_scroll_case(
    case: &KeybindLayoutCase,
    expected_zebra_actions: &std::collections::BTreeSet<crate::keybinds::ShortcutAction>,
    fonts: &egui::FontDefinitions,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) {
    use std::collections::BTreeSet;

    use crate::keybinds::{KeyCombo, ShortcutAction};

    let screen = Rect::from_min_size(Pos2::ZERO, case.size);
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts.clone());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = case.lang;
    ui_state.set_font_size_px(case.font_px);
    ui_state.options_tab = OptionsTab::CameraControls;
    if case.modified {
        ui_state.keybinds.bindings.insert(
            ShortcutAction::CameraForward,
            Some(KeyCombo::bare(b'I' as u16)),
        );
        ui_state.keybinds.bindings.insert(
            ShortcutAction::SavePresetAs,
            Some(KeyCombo::ctrl_shift(b'K' as u16)),
        );
    }

    let tag = format!(
        "keybind-layout {:.0}x{:.0}@{:.0}px {:?} modified={}",
        case.size.x, case.size.y, case.font_px, case.lang, case.modified
    );
    let scroll_hover = Pos2::new(screen.center().x + 80.0, screen.center().y);
    let mut verified_zebras = BTreeSet::new();
    let mut peak_lk_dy = 0.0f32;
    let mut peak_zebra_dy = 0.0f32;
    let mut peak_reset_dy = 0.0f32;
    let mut first_metrics = None;
    let mut measured_header_gap = None;

    for scroll_step in 0..12 {
        let events = if scroll_step == 0 {
            vec![egui::Event::PointerMoved(scroll_hover)]
        } else {
            vec![
                egui::Event::PointerMoved(scroll_hover),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -220.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let shapes =
            render_options_modal_shapes(&ctx, &mut ui_state, screen, events, session, repo, atlas);
        let metrics = assert_keybind_tab_geometry(&shapes, &ui_state, &tag);
        assert_eq!(metrics.checked_rows, ShortcutAction::ALL.len());
        if let Some(gap) = metrics.header_to_first_row_gap {
            assert!(gap < 24.0);
            measured_header_gap.get_or_insert(gap);
        }
        assert!((metrics.camera_step_01 - metrics.camera_step_12).abs() <= 2.0);
        assert!(metrics.max_label_keycap_dy <= 1.5);
        assert!(metrics.max_zebra_label_dy <= 2.0);
        assert!(metrics.max_reset_icon_dy <= 1.5);
        if case.modified {
            assert_eq!(metrics.checked_reset_icons, 2);
        }
        peak_lk_dy = peak_lk_dy.max(metrics.max_label_keycap_dy);
        peak_zebra_dy = peak_zebra_dy.max(metrics.max_zebra_label_dy);
        peak_reset_dy = peak_reset_dy.max(metrics.max_reset_icon_dy);
        verified_zebras.extend(metrics.checked_zebra_actions.iter().copied());
        if first_metrics.is_none() {
            first_metrics = Some(metrics);
        }
    }

    let header_gap = measured_header_gap
        .unwrap_or_else(|| panic!("{tag}: camera header never became visible while scrolling"));
    assert_eq!(
        &verified_zebras, expected_zebra_actions,
        "{tag}: every odd zebra row across all 5 groups must be scrolled into view and verified"
    );
    let first = first_metrics.expect("at least one scroll frame");
    println!(
        "[{tag}] header_gap={header_gap:.2}pt cam_steps=({:.2},{:.2})pt max_label_keycap_dy={peak_lk_dy:.2}pt max_zebra_dy={peak_zebra_dy:.2}pt max_reset_dy={peak_reset_dy:.2}pt zebras={}/{}",
        first.camera_step_01,
        first.camera_step_12,
        verified_zebras.len(),
        expected_zebra_actions.len()
    );
}

#[test]
fn quick_no_assets_options_modal_keybind_alignment_and_client_copy() {
    use std::collections::BTreeSet;

    use crate::keybinds::{ShortcutAction, ShortcutGroup};

    let (_tmp, repo, session) = setup_test_session("options_keybind_and_copy");
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    assert_interface_tab_client_copy(&fonts, &session, &repo, &mut atlas);

    let expected_zebra_actions: BTreeSet<ShortcutAction> = ShortcutGroup::ALL
        .into_iter()
        .flat_map(|g| {
            ShortcutAction::ALL
                .into_iter()
                .filter(move |a| a.group() == g)
                .enumerate()
                .filter_map(|(i, a)| (i % 2 == 1).then_some(a))
        })
        .collect();

    let cases = [
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: false,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(1280.0, 720.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(680.0, 760.0),
            font_px: 14.0,
            lang: UiLanguage::En,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ja,
            modified: false,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 20.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
    ];
    for case in &cases {
        assert_keybind_layout_scroll_case(
            case,
            &expected_zebra_actions,
            &fonts,
            &session,
            &repo,
            &mut atlas,
        );
    }
}

fn run_options_camera_frame(
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    camera: &mut Camera,
    events: Vec<egui::Event>,
    frame_index: u64,
    session: &EditorSession,
    repo: &PresetRepository,
) -> Vec<egui::epaint::ClippedShape> {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let mut options = RenderOptions::default();
    let mut limit_inactive_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |egui_ctx| {
            let data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, ui_state.font_size_px);
            let mut actions = UiActions::default();
            let mut opt_args = OptionsModalArgs {
                display: OptionsDisplayInfo {
                    width: 1280,
                    height: 720,
                    is_borderless: true,
                    effective_ppp: 1.0,
                },
                camera,
                options: &mut options,
                limit_inactive_fps: &mut limit_inactive_fps,
                wheel_mode: &mut wheel_mode,
                locks: SyncUiLocks::default(),
                actions: &mut actions,
            };
            draw_options_modal(egui_ctx, ui_state, &data, &mut opt_args);
        },
    )
    .shapes
}

#[test]
fn quick_no_assets_camera_move_speed_slider_steps_by_one() {
    let (_tmp, repo, session) = setup_test_session("options_move_speed_slider");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());

    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::En;
    ui_state.options_modal_open = true;
    ui_state.options_tab = OptionsTab::CameraControls;

    let mut camera = Camera {
        move_speed: 6.0,
        ..Camera::default()
    };
    let mut frame_index = 1u64;
    let mut step = |events: Vec<egui::Event>, cam: &mut Camera| {
        let idx = frame_index;
        frame_index += 1;
        run_options_camera_frame(&ctx, &mut ui_state, cam, events, idx, &session, &repo)
    };

    let _ = step(Vec::new(), &mut camera);
    let shapes = step(Vec::new(), &mut camera);
    let texts = collect_rendered_texts(&shapes);
    let label_rect = texts
        .iter()
        .find(|(t, _, _)| t == "Camera Move Speed")
        .expect("Camera Move Speed label visible")
        .1;
    let value_rect = texts
        .iter()
        .find(|(t, r, _)| t == "6.0" && (r.center().y - label_rect.center().y).abs() < 6.0)
        .expect("Camera Move Speed 6.0 readout visible")
        .1;

    let rail_rect = collect_filled_rects(&shapes)
        .into_iter()
        .filter(|(r, _)| {
            r.top() >= label_rect.bottom()
                && r.top() <= label_rect.bottom() + 40.0
                && r.left() >= label_rect.left() - 4.0
                && r.right() <= value_rect.right() + 4.0
                && r.width() >= (value_rect.right() - label_rect.left()) * 0.8
                && r.height() <= 16.0
        })
        .map(|(r, _)| r)
        .next()
        .expect("Camera Move Speed slider rail rect visible");

    let slider_y = rail_rect.center().y;
    let left_x = rail_rect.left() + 1.0;
    let right_x = rail_rect.right() - 1.0;
    let start_pos = Pos2::new(left_x, slider_y);
    let _ = step(vec![egui::Event::PointerMoved(start_pos)], &mut camera);
    let _ = step(
        vec![egui::Event::PointerButton {
            pos: start_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut camera,
    );
    assert_eq!(camera.move_speed, 1.0);

    let mut visited = std::collections::BTreeSet::new();
    visited.insert(camera.move_speed.round() as i32);
    let mut prev = camera.move_speed;
    const SAMPLES: usize = 80;
    for i in 1..=SAMPLES {
        let frac = i as f32 / SAMPLES as f32;
        let x = left_x + (right_x - left_x) * frac;
        let _ = step(
            vec![egui::Event::PointerMoved(Pos2::new(x, slider_y))],
            &mut camera,
        );
        let speed = camera.move_speed;
        assert!(
            (1.0..=40.0).contains(&speed),
            "move_speed out of 1..=40 at step {i}: {speed}"
        );
        assert!(
            (speed - speed.round()).abs() < 1e-6,
            "move_speed must snap to 1.0 integers at step {i}, got {speed}"
        );
        assert!(
            speed >= prev,
            "move_speed must be non-decreasing during rightward drag: {prev} -> {speed}"
        );
        prev = speed;
        visited.insert(speed.round() as i32);
    }
    let _ = step(
        vec![egui::Event::PointerButton {
            pos: Pos2::new(right_x, slider_y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut camera,
    );
    assert_eq!(camera.move_speed, 40.0);
    let expected: std::collections::BTreeSet<i32> = (1..=40).collect();
    assert_eq!(
        visited, expected,
        "dragging move speed slider must visit every 1.0 integer step from 1 to 40"
    );
}

#[test]
fn interactive_switch_toggle_uses_alt_state_and_one_slot_trigger() {
    use crate::catalog::types::{SgbSwitchSpec, SpecialBehavior, SwitchPolarity};
    use crate::ui::editor::inspector_panel::{
        binary_switch_button_state, next_binary_switch_state,
    };

    let off_to_on = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OffToOn,
    };
    assert_eq!(next_binary_switch_state(0, off_to_on), 2);
    assert_eq!(next_binary_switch_state(2, off_to_on), 0);
    assert_eq!(next_binary_switch_state(1, off_to_on), 2);
    assert_eq!(
        binary_switch_button_state(0, off_to_on, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(2, off_to_on, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    let on_to_off_holo = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OnToOff,
    };
    assert_eq!(
        binary_switch_button_state(0, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(1, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    let on_to_off_lamp = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OnToOff,
    };
    assert_eq!(next_binary_switch_state(0, on_to_off_lamp), 1);
    assert_eq!(next_binary_switch_state(1, on_to_off_lamp), 0);
    assert_eq!(next_binary_switch_state(2, on_to_off_lamp), 1);
    assert_eq!(
        binary_switch_button_state(0, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );
    assert_eq!(
        binary_switch_button_state(1, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    assert_eq!(
        binary_switch_button_state(0, on_to_off_holo, SpecialBehavior::Food),
        ("inspector.switch_state_default", false)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_holo, SpecialBehavior::Food),
        ("inspector.switch_state_empty", true)
    );

    let toggle = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::Toggle,
    };
    assert_eq!(
        binary_switch_button_state(0, toggle, SpecialBehavior::None),
        ("inspector.switch_state_default", false)
    );
    assert_eq!(
        binary_switch_button_state(2, toggle, SpecialBehavior::None),
        ("inspector.switch_state_alt", true)
    );

    let one_slot = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OffToOn,
    };
    assert_eq!(next_binary_switch_state(0, one_slot), 1);
    assert_eq!(next_binary_switch_state(1, one_slot), 0);
    assert_eq!(next_binary_switch_state(2, one_slot), 1);

    let door_ctrl = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::ClosedToOpen,
    };
    assert_eq!(next_binary_switch_state(0, door_ctrl), 1);
    assert_eq!(next_binary_switch_state(1, door_ctrl), 0);
    assert_eq!(
        binary_switch_button_state(0, door_ctrl, SpecialBehavior::None),
        ("inspector.switch_state_closed", false)
    );
    assert_eq!(
        binary_switch_button_state(1, door_ctrl, SpecialBehavior::None),
        ("inspector.switch_state_open", true)
    );

    let door_tl = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::ClosedToOpen,
    };
    assert_eq!(next_binary_switch_state(0, door_tl), 2);
    assert_eq!(next_binary_switch_state(2, door_tl), 0);
    assert_eq!(
        binary_switch_button_state(0, door_tl, SpecialBehavior::None),
        ("inspector.switch_state_closed", false)
    );
    assert_eq!(
        binary_switch_button_state(2, door_tl, SpecialBehavior::None),
        ("inspector.switch_state_open", true)
    );
}

#[test]
fn group_action_buttons_and_viewport_drill_down_match_selection_states() {
    use crate::ui::editor::inspector_panel::{GroupActionButtons, group_action_buttons};
    use mirage_housing::editor::selection::{SelectionGroupSummary, SelectionState};

    let (_tmp, _repo, mut session) = setup_test_session("grp_ui");
    let mut ids = Vec::new();
    for i in 0..5u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                900 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .expect("spawn");
        ids.push(id);
    }
    let [a1, a2, b1, b2, free] = [ids[0], ids[1], ids[2], ids[3], ids[4]];
    session.select(&[a1, a2], SelectionMode::Replace, true);
    session.group_selected("A".into(), 10).unwrap();
    session.select(&[b1, b2], SelectionMode::Replace, true);
    session.group_selected("B".into(), 11).unwrap();

    let scope = session.active_scope();
    let btns = |doc: &mirage_housing::editor::document::PresetDocument, sel: &[ObjectId], multi| {
        let s = SelectionGroupSummary::from_selection(doc, scope, sel);
        group_action_buttons(&s, multi)
    };
    assert_eq!(
        btns(&session.document, &[free], false),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: None
        }
    );
    assert_eq!(
        btns(&session.document, &[b1, free], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2], true),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1], false),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2, free], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2, b1, b2], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, b1], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );

    // Viewport selection never drills down (`drill_down = false` always expands full root group);
    // Outliner selection (`drill_down = true`) can still select an individual member.
    session.selection.clear();
    assert_eq!(
        SelectionState::expand_with_groups(&session.document, scope, &[a1], false),
        vec![a1, a2]
    );
    session.select(&[a1], SelectionMode::Replace, false);
    assert_eq!(session.selection.ordered_ids(), &[a1, a2]);
    session.select(&[a1], SelectionMode::Replace, true);
    assert_eq!(session.selection.ordered_ids(), &[a1]);
    assert_eq!(
        SelectionState::expand_with_groups(&session.document, scope, &[a2], false),
        vec![a2, a1]
    );

    // Ungrouped multi-select & orphan group_id fallback.
    let orphan_gid = GroupId::new(999).expect("non-zero");
    session.document.interior.furniture[4].group_id = Some(orphan_gid);
    let (free2, _) = session
        .spawn_object(6, 906, Transform3D::default(), 12)
        .unwrap();
    assert_eq!(
        btns(&session.document, &[free, free2], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.group_selection_tip"),
            ungroup_tip_key: None,
        }
    );
}

struct OutlinerDrawerTestHarness {
    ctx: egui::Context,
    catalog_state: CatalogLoadState,
    atlas: IconAtlasCache,
    ui_state: EditorUiState,
    inner: Rect,
}

impl OutlinerDrawerTestHarness {
    fn new(inner: Rect) -> Self {
        let mut ui_state = EditorUiState::new();
        ui_state.set_font_size_px(14.0);
        Self {
            ctx: egui::Context::default(),
            catalog_state: CatalogLoadState::Idle,
            atlas: IconAtlasCache::new(),
            ui_state,
            inner,
        }
    }

    fn run_frame(
        &mut self,
        repo: &PresetRepository,
        session: &EditorSession,
        modifiers: egui::Modifiers,
        events: Vec<egui::Event>,
    ) -> (Rect, Vec<EditorUiCommand>) {
        use crate::ui::editor::outliner_drawer::draw_outliner_drawer_measured;

        let mut cmds = Vec::new();
        let mut list_rect = Rect::NOTHING;
        let _ = self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 420.0))),
                modifiers,
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &self.catalog_state,
                    icon_atlas: &mut self.atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(self.inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    crate::ui::editor::apply_panel_compact_style(child.style_mut(), 14.0);
                    let m = draw_outliner_drawer_measured(
                        &mut child,
                        &mut self.ui_state,
                        &mut data,
                        &mut cmds,
                    );
                    list_rect = m.list;
                });
            },
        );
        (list_rect, cmds)
    }

    fn run_frame_texts(
        &mut self,
        repo: &PresetRepository,
        session: &EditorSession,
        modifiers: egui::Modifiers,
        events: Vec<egui::Event>,
    ) -> (Rect, Vec<EditorUiCommand>, Vec<(String, Rect, Rect)>) {
        use crate::ui::editor::outliner_drawer::draw_outliner_drawer_measured;

        let mut cmds = Vec::new();
        let mut list_rect = Rect::NOTHING;
        let out = self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 420.0))),
                modifiers,
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &self.catalog_state,
                    icon_atlas: &mut self.atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(self.inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    crate::ui::editor::apply_panel_compact_style(child.style_mut(), 14.0);
                    let m = draw_outliner_drawer_measured(
                        &mut child,
                        &mut self.ui_state,
                        &mut data,
                        &mut cmds,
                    );
                    list_rect = m.list;
                });
            },
        );
        let texts = collect_rendered_texts(&out.shapes);
        (list_rect, cmds, texts)
    }

    fn click_row(
        &mut self,
        repo: &PresetRepository,
        session: &mut EditorSession,
        list_rect: Rect,
        row_idx: usize,
        modifiers: egui::Modifiers,
    ) -> Vec<EditorUiCommand> {
        let row_h = outliner_row_height(14.0);
        let step_y = row_h + OUTLINER_ROW_SPACING_Y;
        let pos = Pos2::new(
            list_rect.left() + 70.0,
            list_rect.top() + row_h * 0.5 + step_y * row_idx as f32,
        );
        let (_, cmds) = self.run_frame(
            repo,
            session,
            modifiers,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                },
            ],
        );
        for cmd in &cmds {
            if let EditorUiCommand::SelectObjects {
                ids,
                mode,
                drill_down,
            } = cmd
            {
                session.select(ids, *mode, *drill_down);
            }
        }
        cmds
    }

    fn find_eye_toggle(
        &mut self,
        repo: &PresetRepository,
        session: &EditorSession,
    ) -> EditorUiCommand {
        let (list_rect, _) = self.run_frame(repo, session, egui::Modifiers::NONE, Vec::new());
        let row_h = outliner_row_height(14.0);
        let btn_side = (row_h - 2.0).clamp(18.0, 24.0);
        let group_y = list_rect.top() + row_h * 0.5;
        let _ = self.run_frame(
            repo,
            session,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(Pos2::new(
                list_rect.left() + 60.0,
                group_y,
            ))],
        );
        let mut x = list_rect.right() - 8.0;
        while x > list_rect.right() - (btn_side * 4.5 + 24.0) {
            let pos = Pos2::new(x, group_y);
            let (_, cmds) = self.run_frame(
                repo,
                session,
                egui::Modifiers::NONE,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if let Some(cmd) = cmds
                .into_iter()
                .find(|c| matches!(c, EditorUiCommand::ToggleGroupHidden { .. }))
            {
                return cmd;
            }
            x -= btn_side * 0.5;
        }
        panic!("Expected ToggleGroupHidden hit on group Eye button");
    }
}

#[test]
fn outliner_group_hide_toggle_uses_effective_visibility_and_keeps_total_count() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_group_hide");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 10)
        .unwrap();
    let (id2, _) = session
        .spawn_object(2, 1002, Transform3D::default(), 11)
        .unwrap();
    session.select(&[id1, id2], SelectionMode::Replace, true);
    let gid = session
        .group_selected("Group A".into(), 12)
        .unwrap()
        .unwrap();
    session.document.interior.groups[0].collapsed = true;

    let mut harness = OutlinerDrawerTestHarness::new(Rect::from_min_size(
        Pos2::new(10.0, 10.0),
        Vec2::new(260.0, 300.0),
    ));

    assert_eq!(
        harness.find_eye_toggle(&repo, &session),
        EditorUiCommand::ToggleGroupHidden {
            id: gid,
            hidden: true,
        }
    );

    // Hide all members + group.hidden -> cached row still tracks total_members == 2 and all_hidden == true.
    for obj in &mut session.document.interior.furniture {
        obj.hidden = true;
    }
    session.document.interior.groups[0].hidden = true;
    let rows = build_outliner_rows(
        &harness.ui_state.outliner,
        &session.document.interior.furniture,
        &session.document.interior.groups,
        ZoneScope::Interior,
        None,
        None,
    );
    assert_eq!(
        rows,
        vec![OutlinerRow::Group {
            group_idx: 0,
            member_ids: Vec::new(),
            total_members: 2,
            all_hidden: true,
        }]
    );
    // Invalidate cache by clearing cached_key (mimicking revision bump)
    harness.ui_state.outliner.cached_key = None;
    assert_eq!(
        harness.find_eye_toggle(&repo, &session),
        EditorUiCommand::ToggleGroupHidden {
            id: gid,
            hidden: false,
        }
    );

    // Stale group.hidden == true while a member is visible -> Eye treats group as visible and hides it.
    session.document.interior.furniture[0].hidden = false;
    harness.ui_state.outliner.cached_key = None;
    assert_eq!(
        harness.find_eye_toggle(&repo, &session),
        EditorUiCommand::ToggleGroupHidden {
            id: gid,
            hidden: true,
        }
    );
}

#[test]
fn outliner_group_ctrl_and_shift_multi_select() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_group_multi");
    let mut ids = Vec::new();
    for i in 0..7u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                1200 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .unwrap();
        ids.push(id);
    }
    let [a1, a2, b1, b2, c1, c2, u1] = [ids[0], ids[1], ids[2], ids[3], ids[4], ids[5], ids[6]];
    for (pair, name, ts) in [
        (&[a1, a2][..], "Group A", 10),
        (&[b1, b2][..], "Group B", 11),
        (&[c1, c2][..], "Group C", 12),
    ] {
        session.select(pair, SelectionMode::Replace, true);
        session.group_selected(name.into(), ts).unwrap().unwrap();
    }
    for g in &mut session.document.interior.groups {
        g.collapsed = true;
    }
    session.selection.clear();

    let mut harness = OutlinerDrawerTestHarness::new(Rect::from_min_size(
        Pos2::new(10.0, 10.0),
        Vec2::new(260.0, 320.0),
    ));
    let (list_rect, _) = harness.run_frame(&repo, &session, egui::Modifiers::NONE, Vec::new());

    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };

    // Row 0 = Group A, Row 1 = Group B, Row 2 = Group C, Row 3 = u1.
    // 1. Plain click Group A -> Replace with [a1, a2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 0, egui::Modifiers::NONE);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Replace,
            drill_down: true,
        }),
        "step 1 got {cmds:?}"
    );

    // 2. Ctrl+click Group B -> Add [b1, b2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 1, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![b1, b2],
            mode: SelectionMode::Add,
            drill_down: true,
        }),
        "step 2 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2, b1, b2]);

    // 3. Ctrl+click Group A when all selected -> Remove [a1, a2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 0, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Remove,
            drill_down: true,
        }),
        "step 3 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[b1, b2]);

    // 4. Ctrl+click Group A when only subset [a1] is selected -> Add [a1, a2] (not toggle!)
    session.select(&[a1], SelectionMode::Replace, true);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 0, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Add,
            drill_down: true,
        }),
        "step 4 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2]);

    // 5. Shift+click Group C from Group A across collapsed Group B -> Add [a1, a2, b1, b2, c1, c2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 2, shift);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![a1, a2, b1, b2, c1, c2],
            mode: SelectionMode::Add,
            drill_down: true,
        }),
        "step 5 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2, b1, b2, c1, c2]);

    // 6. Plain click Group A, Shift+click ungrouped object u1 (row 3) -> selects A + B + C + u1
    harness.click_row(&repo, &mut session, list_rect, 0, egui::Modifiers::NONE);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 3, shift);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![a1, a2, b1, b2, c1, c2, u1],
            mode: SelectionMode::Add,
            drill_down: true,
        }),
        "step 6 got {cmds:?}"
    );

    // 7. Reverse: plain click u1 (row 3), Shift+click Group B (row 1) -> selects B + C + u1
    harness.click_row(&repo, &mut session, list_rect, 3, egui::Modifiers::NONE);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 1, shift);
    assert!(
        cmds.contains(&EditorUiCommand::SelectObjects {
            ids: vec![b1, b2, c1, c2, u1],
            mode: SelectionMode::Add,
            drill_down: true,
        }),
        "step 7 got {cmds:?}"
    );
}

#[test]
fn inspector_group_button_uses_sequential_creation_order_names() {
    use crate::ui::editor::inspector_panel::draw_inspector_panel;

    let (_tmp, repo, mut session) = setup_test_session("inspector_seq_group_names");
    let mut ids = Vec::new();
    for i in 0..9u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                1400 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .unwrap();
        ids.push(id);
    }

    let inner = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(280.0, 420.0));
    let ctx = egui::Context::default();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.set_font_size_px(14.0);
    ui_state.ui_lang = UiLanguage::Ko;

    let run_inspector = |sess: &EditorSession,
                         ui_st: &mut EditorUiState,
                         atl: &mut IconAtlasCache,
                         events: Vec<egui::Event>|
     -> Vec<EditorUiCommand> {
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 500.0))),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session: sess,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atl,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 1,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    crate::ui::editor::apply_panel_compact_style(child.style_mut(), 14.0);
                    draw_inspector_panel(&mut child, ui_st, &mut data, &mut cmds);
                });
            },
        );
        cmds
    };

    let mut click_group_button = |sess: &mut EditorSession, ui_st: &mut EditorUiState| -> String {
        let _ = run_inspector(sess, ui_st, &mut atlas, Vec::new());
        let x = inner.left() + 15.0;
        let mut y = inner.top() + 36.0;
        while y < inner.top() + 140.0 {
            let pos = Pos2::new(x, y);
            let cmds = run_inspector(
                sess,
                ui_st,
                &mut atlas,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if let Some(EditorUiCommand::GroupSelected { name }) = cmds
                .into_iter()
                .find(|c| matches!(c, EditorUiCommand::GroupSelected { .. }))
            {
                return name;
            }
            y += 6.0;
        }
        panic!("Expected GroupSelected command when clicking multi-inspector Group button");
    };

    // 3 items -> "그룹 1", 2 items -> "그룹 2", 4 items -> "그룹 3" (sequential regardless of count).
    for (slice, expected) in [
        (&ids[0..3], "그룹 1"),
        (&ids[3..5], "그룹 2"),
        (&ids[5..9], "그룹 3"),
    ] {
        session.select(slice, SelectionMode::Replace, true);
        let name = click_group_button(&mut session, &mut ui_state);
        assert_eq!(name, expected);
        session.group_selected(name, 100).unwrap().unwrap();
    }

    ui_state.ui_lang = UiLanguage::En;
    let (extra_a, _) = session
        .spawn_object(20, 1420, Transform3D::default(), 200)
        .unwrap();
    let (extra_b, _) = session
        .spawn_object(21, 1421, Transform3D::default(), 201)
        .unwrap();
    session.select(&[extra_a, extra_b], SelectionMode::Replace, true);
    let en_name = click_group_button(&mut session, &mut ui_state);
    assert_eq!(en_name, "Group 4");
}

#[test]
fn outliner_height_stays_unchanged_when_selecting_object() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_fixed_h");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .unwrap();
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1920.0, 1080.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(res_w, res_h));
        for font_px in [14.0f32, 20.0f32] {
            let egui_ctx = egui::Context::default();
            egui_ctx.set_fonts(fonts.clone());
            let mut ui_state = EditorUiState::new();
            ui_state.set_font_size_px(font_px);

            session.selection.clear();
            let (_, hud_unsel) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                1,
            );
            let out_unsel = hud_unsel.outliner_card.expect("outliner when unselected");
            assert!(hud_unsel.inspector_card.is_none());

            session.select(&[id1], SelectionMode::Replace, true);
            let (_, hud_sel) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                2,
            );
            let out_sel = hud_sel.outliner_card.expect("outliner when selected");
            let insp_sel = hud_sel.inspector_card.expect("inspector when selected");
            assert!(
                (out_sel.height() - out_unsel.height()).abs() < 1e-3,
                "{res_w}x{res_h}@{font_px}: outliner height shrank from {} to {}",
                out_unsel.height(),
                out_sel.height()
            );
            assert!(
                insp_sel.top() > out_sel.bottom() && insp_sel.bottom() <= screen.bottom(),
                "{res_w}x{res_h}@{font_px}: inspector overlapped or clipped"
            );
        }
    }
}

fn find_rendered_text_y(texts: &[(String, Rect, Rect)], needle: &str) -> Option<f32> {
    texts
        .iter()
        .find(|(t, rect, clip)| t == needle && clip.intersects(*rect))
        .map(|(_, rect, _)| rect.center().y)
}

#[test]
fn outliner_auto_scrolls_selected_object_to_middle_without_fighting_manual_scroll() {
    let row_h = outliner_row_height(14.0);
    assert_eq!(
        compute_centered_scroll_offset(0, 80, row_h, 1.0, 220.0),
        0.0
    );
    let mid_expected = compute_centered_scroll_offset(50, 80, row_h, 1.0, 220.0);
    let stride = row_h + 1.0;
    assert!(((50.0 * stride + row_h * 0.5) - (mid_expected + 110.0)).abs() < 1e-3);
    assert!(compute_centered_scroll_offset(79, 80, row_h, 1.0, 220.0) >= mid_expected);

    let (_tmp, repo, mut session) = setup_test_session("outliner_auto_scroll");
    let mut ids = Vec::with_capacity(80);
    for idx in 0..80 {
        let (id, _) = session
            .spawn_object(10, 1010, Transform3D::default(), 100 + idx)
            .unwrap();
        session.document.interior.furniture[idx as usize].label = format!("Obj {idx:02}");
        ids.push(id);
    }
    session.selection.clear();

    let mut harness =
        OutlinerDrawerTestHarness::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(260.0, 340.0)));
    harness.ctx.set_fonts(build_ui_font_definitions());

    // Frame 1: unselected -> starts at top.
    let (list_rect, _, texts1) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    assert!(find_rendered_text_y(&texts1, "Obj 00").is_some());
    assert!(find_rendered_text_y(&texts1, "Obj 50").is_none());

    // Frame 2: externally selecting Obj 50 centers it in the visible list viewport.
    session.select(&[ids[50]], SelectionMode::Replace, true);
    let (_, _, texts2) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    let y50 = find_rendered_text_y(&texts2, "Obj 50").expect("Obj 50 scrolled into view");
    assert!(
        (y50 - list_rect.center().y).abs() <= row_h,
        "Obj 50 y={y50} should be centered near {}",
        list_rect.center().y
    );

    // Frame 3: manual scroll back to top must NOT snap back while selection is unchanged.
    let wheel_up = vec![
        egui::Event::PointerMoved(list_rect.center()),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, 5000.0),
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, wheel_up);
    let (_, _, texts3) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    assert!(find_rendered_text_y(&texts3, "Obj 00").is_some());
    assert!(find_rendered_text_y(&texts3, "Obj 50").is_none());

    // Frame 4: in-outliner selection click suppresses auto-scroll once, then clears flag.
    harness.ui_state.outliner.suppress_next_auto_scroll = true;
    session.select(&[ids[70]], SelectionMode::Replace, true);
    let (_, _, texts4) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    assert!(!harness.ui_state.outliner.suppress_next_auto_scroll);
    assert!(find_rendered_text_y(&texts4, "Obj 00").is_some());
    assert!(find_rendered_text_y(&texts4, "Obj 70").is_none());

    // Frame 5: subsequent external selection of Obj 65 centers Obj 65.
    session.select(&[ids[65]], SelectionMode::Replace, true);
    let (_, _, texts5) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    let y65 = find_rendered_text_y(&texts5, "Obj 65").expect("Obj 65 scrolled into view");
    assert!(
        (y65 - list_rect.center().y).abs() <= row_h,
        "Obj 65 y={y65} should be centered near {}",
        list_rect.center().y
    );
}

#[test]
fn outliner_auto_scroll_centers_collapsed_group_for_selected_member() {
    let (_tmp, repo, mut session) = setup_test_session("outliner_scroll_group");
    let mut ids = Vec::with_capacity(60);
    for idx in 0..60 {
        let (id, _) = session
            .spawn_object(10, 1010, Transform3D::default(), 200 + idx)
            .unwrap();
        session.document.interior.furniture[idx as usize].label = format!("Item {idx:02}");
        ids.push(id);
    }
    session.select(&ids[40..44], SelectionMode::Replace, true);
    session
        .group_selected("Target Collapsed Group".to_owned(), 300)
        .unwrap()
        .unwrap();
    session.document.interior.groups[0].collapsed = true;
    session.selection.clear();

    let mut harness =
        OutlinerDrawerTestHarness::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(260.0, 340.0)));
    harness.ctx.set_fonts(build_ui_font_definitions());
    let (list_rect, _, _) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());

    // Select an ungrouped item near the bottom first so group #0 is off-screen, then select member.
    session.select(&[ids[58]], SelectionMode::Replace, true);
    let (_, _, texts_bottom) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    assert!(find_rendered_text_y(&texts_bottom, "Target Collapsed Group (4)").is_none());

    session.select(&[ids[42]], SelectionMode::Replace, true);
    let (_, _, texts_group) =
        harness.run_frame_texts(&repo, &session, egui::Modifiers::NONE, Vec::new());
    let y_group = find_rendered_text_y(&texts_group, "Target Collapsed Group (4)")
        .expect("collapsed group scrolled into view");
    assert!(y_group >= list_rect.top() && y_group <= list_rect.bottom());
}

fn run_single_inspector_pass(
    ctx: &egui::Context,
    session: &EditorSession,
    repo: &PresetRepository,
    catalog: Option<&HousingCatalog>,
    ui_state: &mut EditorUiState,
    auto_attach_wall_mounted: bool,
    events: Vec<egui::Event>,
) -> (Vec<EditorUiCommand>, Vec<(String, Rect, Rect)>) {
    let inner = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(260.0, 420.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut cmds = Vec::new();
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 500.0))),
            events,
            ..Default::default()
        },
        |egui_ctx| {
            apply_font_size_to_context(egui_ctx, ui_state.font_size_px);
            let mut data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 1,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                crate::ui::editor::apply_panel_compact_style(
                    child.style_mut(),
                    ui_state.font_size_px,
                );
                draw_inspector_panel(&mut child, ui_state, &mut data, &mut cmds);
            });
        },
    );
    (cmds, collect_rendered_texts(&out.shapes))
}

#[test]
fn inspector_collapse_button_toggles_body_without_hiding_outliner() {
    let (_tmp, repo, mut session) = setup_test_session("inspector_collapse");
    let (id, _) = session
        .spawn_object(10, 10_010, Transform3D::default(), 10)
        .unwrap();
    session.select(&[id], SelectionMode::Replace, true);

    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);
    let mut atlas = IconAtlasCache::new();

    let open_hud = run_hud_with_debug_frames(
        &egui_ctx,
        screen,
        &mut ui_state,
        &session,
        &repo,
        &mut atlas,
    );
    let open_out = open_hud.outliner_card.expect("outliner visible");
    let open_insp = open_hud.inspector_card.expect("inspector visible");

    // Collapse button sits first in right_to_left Sides header (far right of header row).
    let catalog_state = CatalogLoadState::Idle;
    let click_hud = |pos: Pos2, ui_st: &mut EditorUiState, atl: &mut IconAtlasCache| {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_st.font_size_px);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atl,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 3,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                let _ = draw_floating_hud_measured(ctx, ui_st, &mut data, &mut cmds, |_| {}, None);
            },
        );
    };

    for dx in [18.0f32, 24.0, 14.0, 28.0] {
        if ui_state.inspector_collapsed {
            break;
        }
        click_hud(
            Pos2::new(open_insp.right() - dx, open_insp.top() + 20.0),
            &mut ui_state,
            &mut atlas,
        );
    }
    assert!(ui_state.inspector_collapsed && !ui_state.inspector_pinned);

    let col_hud = run_hud_with_debug_frames(
        &egui_ctx,
        screen,
        &mut ui_state,
        &session,
        &repo,
        &mut atlas,
    );
    let col_out = col_hud.outliner_card.expect("outliner remains visible");
    let col_insp = col_hud
        .inspector_card
        .expect("collapsed inspector header visible");
    assert!((col_out.height() - open_out.height()).abs() < 0.5);
    assert!(col_insp.height() < open_insp.height() - 40.0);

    for dx in [18.0f32, 24.0, 14.0, 28.0] {
        if !ui_state.inspector_collapsed {
            break;
        }
        click_hud(
            Pos2::new(col_insp.right() - dx, col_insp.top() + 20.0),
            &mut ui_state,
            &mut atlas,
        );
    }
    assert!(!ui_state.inspector_collapsed);
}

#[test]
fn inspector_wall_snap_toggle_only_shown_for_wall_mounted_and_emits_global_command() {
    let mut wall_entry = mock_furniture_entry(51, "Flagstone Steps");
    wall_entry.item_id = 36_100;
    wall_entry.category = PlacementCategory::WallMounted;
    let mut floor_entry = mock_furniture_entry(52, "Blank Partition");
    floor_entry.item_id = 36_200;
    floor_entry.category = PlacementCategory::Floor;
    let catalog =
        HousingCatalog::from_furniture_and_pile_limits(vec![wall_entry, floor_entry], vec![]);

    let (_tmp, repo, mut session) = setup_test_session("inspector_wall_snap");
    let (wall_id, _) = session
        .spawn_object(51, 36_100, Transform3D::default(), 1)
        .unwrap();
    let (floor_id, _) = session
        .spawn_object(52, 36_200, Transform3D::default(), 2)
        .unwrap();

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);

    // Select wall-mounted item and click top-right wall-snap toggle while currently ON.
    session.select(&[wall_id], SelectionMode::Replace, true);
    let _ = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );

    let mut emitted_off = false;
    'scan_wall: for y in (42..80).step_by(4) {
        for x in (225..265).step_by(4) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                true,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if cmds
                .iter()
                .any(|c| matches!(c, EditorUiCommand::SetAutoAttachWallMounted(false)))
            {
                emitted_off = true;
                break 'scan_wall;
            }
        }
    }
    assert!(
        emitted_off,
        "clicking wall-snap button should emit SetAutoAttachWallMounted(false)"
    );

    // Clicking again while OFF must re-enable it.
    let mut emitted_on = false;
    for y in (42..80).step_by(4) {
        for x in (225..265).step_by(4) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                false,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if cmds
                .iter()
                .any(|c| matches!(c, EditorUiCommand::SetAutoAttachWallMounted(true)))
            {
                emitted_on = true;
            }
        }
    }
    assert!(
        emitted_on,
        "clicking wall-snap button while OFF should emit SetAutoAttachWallMounted(true)"
    );

    // For a Floor item, scanning that top-right corner must never emit SetAutoAttachWallMounted.
    session.select(&[floor_id], SelectionMode::Replace, true);
    for y in (42..80).step_by(6) {
        for x in (225..265).step_by(6) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                true,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(
                !cmds
                    .iter()
                    .any(|c| matches!(c, EditorUiCommand::SetAutoAttachWallMounted(_))),
                "floor item must not render wall-snap quick toggle"
            );
        }
    }
}

#[test]
fn inspector_header_displays_unique_item_id_and_official_korean_categories() {
    let mut e_wall = mock_furniture_entry(10, "Flagstone Steps");
    e_wall.item_id = 38_123;
    e_wall.category = PlacementCategory::WallMounted;

    let mut e_floor = mock_furniture_entry(11, "Blank Partition");
    e_floor.item_id = 10_011;
    e_floor.category = PlacementCategory::Floor;

    let mut e_tabletop = mock_furniture_entry(12, "Chronometer");
    e_tabletop.item_id = 28_456;
    e_tabletop.category = PlacementCategory::Tabletop;

    let mut e_rug = mock_furniture_entry(13, "Hope Rug");
    e_rug.item_id = 28_789;
    e_rug.category = PlacementCategory::Rug;

    let mut e_yard = mock_furniture_entry(14, "Stone Lantern");
    e_yard.domain = ZoneScope::Exterior;
    e_yard.item_id = 29_001;
    e_yard.category = PlacementCategory::OutdoorFurnishing;

    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![e_wall, e_floor, e_tabletop, e_rug, e_yard],
        vec![],
    );

    let (_tmp, repo, mut session) = setup_test_session("inspector_item_id");
    let (id_wall, _) = session
        .spawn_object(10, 38_123, Transform3D::default(), 1)
        .unwrap();
    // Spawn with item_id == 0 to verify fallback to catalog entry.item_id.
    let (id_floor, _) = session
        .spawn_object(11, 0, Transform3D::default(), 2)
        .unwrap();
    let (id_tabletop, _) = session
        .spawn_object(12, 28_456, Transform3D::default(), 3)
        .unwrap();
    let (id_rug, _) = session
        .spawn_object(13, 28_789, Transform3D::default(), 4)
        .unwrap();
    let _ = session.switch_active_scope(ZoneScope::Exterior);
    let (id_yard, _) = session
        .spawn_object(14, 29_001, Transform3D::default(), 5)
        .unwrap();

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);

    let _ = session.switch_active_scope(ZoneScope::Interior);
    for (id, expected) in [
        (id_wall, "#38123 · 벽걸이"),
        (id_floor, "#10011 · 일반 가구"),
        (id_tabletop, "#28456 · 탁상 소품"),
        (id_rug, "#28789 · 깔개"),
    ] {
        session.select(&[id], SelectionMode::Replace, true);
        let (_, texts) = run_single_inspector_pass(
            &ctx,
            &session,
            &repo,
            Some(&catalog),
            &mut ui_state,
            true,
            Vec::new(),
        );
        assert!(
            texts.iter().any(|(t, _, _)| t == expected),
            "expected caption `{expected}`, got {:?}",
            texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
        );
    }

    let _ = session.switch_active_scope(ZoneScope::Exterior);
    session.select(&[id_yard], SelectionMode::Replace, true);
    let (_, texts) = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "#29001 · 정원용품"),
        "expected outdoor caption `#29001 · 정원용품`, got {:?}",
        texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
    );
}
