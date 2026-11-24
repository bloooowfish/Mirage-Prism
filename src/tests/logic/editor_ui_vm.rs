use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Color32, FontFamily, FontId, Pos2, RawInput, Rect, TextStyle, TextureId, Vec2};

use crate::assets::env::WeatherCatalog;
use crate::assets::exd_fast::ExhLang;
use crate::catalog::CatalogLoadState;
use crate::catalog::search::{CatalogQuery, CatalogSort, fold_text, search_furniture};
use crate::catalog::types::{
    CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior, StainEntry,
};
use crate::db::EstateSummaryRow;
use crate::editor::EditorSession;
use crate::editor::document::{ObjectGroup, PlacedObject, PresetDocument, PresetId, Transform3D};
use crate::editor::repo::PresetRepository;
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::renderer::RenderOptions;
use crate::renderer::camera::Camera;
use crate::scene::ids::{GroupId, HouseSize, HousingDistrict, ObjectId, ZoneScope};
use crate::ui::editor::catalog_drawer::{
    CATALOG_GRID_SPACING, CatalogLangChoices, CatalogTileFlags, catalog_grid_tile_height,
    catalog_role_label, catalog_sort_label, draw_catalog_toolbar_measured, draw_grid_tile,
};
use crate::ui::editor::dye_picker::{
    DyePickerEnv, DyeSearchSlot, collect_favorite_entries_with, draw_stain_swatch_popover,
    shade_group_label, stain_color32, stain_display_name,
};
use crate::ui::editor::fixtures_drawer::floors_for_size;
use crate::ui::editor::icons::{IconKind, paint_icon};
use crate::ui::editor::options_modal::{OptionsDisplayInfo, OptionsModalArgs, draw_options_modal};
use crate::ui::editor::outliner_drawer::{
    OUTLINER_ROW_SPACING_Y, OutlinerRow, build_outliner_rows, draw_group_row, draw_object_row,
    outliner_row_height, sort_object_indices_with,
};
use crate::ui::editor::ui_prefs::{
    MAX_FAVORITE_FURNITURE, MAX_FAVORITE_STAINS, UiPreferences, load_ui_prefs, prefs_path,
    save_ui_prefs,
};
use crate::ui::editor::{
    BottomDockTab, CatalogFavMenuState, DEFAULT_FONT_SIZE_PX, DebugTabDrawer, DyeFavMenuState,
    EditorUiCommand, EditorUiContext, EditorUiState, EnvUiLocks, FixtureFloorTab, LeftDrawerTab,
    MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX, OptionsTab, OutlinerDrawerState, OutlinerFilter,
    OutlinerSort, PendingUnsavedAction, RecoveryPromptState, RightDockTab,
    apply_font_size_to_context, apply_font_size_to_style, clamp_font_size, draw_editor_workspace,
    small_font_size, top_bar_height,
};
use crate::ui::icon_atlas::{ICON_ATLAS_USER_ID, IconAtlasCache};
use crate::ui::panels::SyncUiLocks;
use crate::ui::{UiActions, build_ui_font_definitions};
use crate::window::arbitration::{EditTool, GhostState, WorkspaceMode};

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
    assert!(state.bottom_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Scene);
    assert!(state.right_dock_open);
    assert!(!state.inspector_expanded);

    // Clicking active bottom tab collapses bottom dock without disturbing right dock
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(!state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Catalog);
    assert!(state.right_dock_open);

    // Clicking another bottom tab re-opens bottom dock and switches tab
    state.toggle_tab(LeftDrawerTab::Presets);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Presets);

    state.select_tab(LeftDrawerTab::Fixtures);
    assert!(state.bottom_dock_open);
    assert_eq!(state.bottom_tab, BottomDockTab::Fixtures);

    // Focus catalog search always opens Bottom Dock on Catalog and arms focus flag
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
    assert!(state.bottom_dock_open);

    state.toggle_tab(LeftDrawerTab::RenderCam);
    assert!(state.right_dock_open);
    assert_eq!(state.right_tab, RightDockTab::Atmosphere);

    // DebugCompare falls back cleanly to Scene when no debug closure is provided
    state.select_tab(LeftDrawerTab::DebugCompare);
    assert_eq!(state.effective_right_tab(true), RightDockTab::DebugCompare);
    assert_eq!(state.effective_right_tab(false), RightDockTab::Scene);
}

#[test]
fn modal_lifecycle_and_dismiss_cascade() {
    let mut state = EditorUiState::new();
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

    state.options_modal_open = true;
    state.open_world_db_browser(
        "world.db".to_owned(),
        vec![EstateSummaryRow {
            land_ident: 34000003,
            territory_type_id: 340,
            plot_size: 2,
            is_apartment: false,
            is_fc_room: false,
            renovation_row_id: 18,
            estate_name: "Test Mansion".to_owned(),
            owner_name: "Tester".to_owned(),
            ward_index: Some(1),
            plot_index: Some(3),
            room_number: None,
            indoor_count: 120,
            outdoor_count: 10,
        }],
    );
    state.open_new_preset_modal(HouseSize::Medium, HousingDistrict::Mist);
    state.open_save_as_modal("My House");
    state.quit_confirm_open = true;
    state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    assert!(state.has_open_modal());
    assert_eq!(state.save_as_modal.name, "My House (사본)");

    // Cascade order: unsaved -> quit_confirm -> save_as -> new_preset -> world_db -> options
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
    assert!(!state.world_db_browser.open);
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

    state.set_world_db_error("read failed".to_owned());
    assert!(state.world_db_browser.open);
    assert_eq!(state.world_db_browser.error.as_deref(), Some("read failed"));

    let cmd_a = EditorUiCommand::ArmPlacementGhost {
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
    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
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
                options: &options,
                weather_catalog: &weather_catalog,
                env_locks: EnvUiLocks::default(),
                show_light_helpers: false,
                show_snap_grid: true,
                dpi_scale: 1.0,
                status_toast: None,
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
    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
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
                        catalog_id: 1,
                        yaw_rad: 0.0,
                        elev_y: 0.0,
                        surface_snap: true,
                    }),
                    options: &options,
                    weather_catalog: &weather_catalog,
                    env_locks: EnvUiLocks::default(),
                    show_light_helpers: true,
                    show_snap_grid: true,
                    dpi_scale: 1.25,
                    status_toast: Some("Saved"),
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

        assert!(edit_rect.width() > 400.0 && edit_rect.width() < screen.width());
        assert!(edit_rect.height() > 400.0 && edit_rect.height() < screen.height());
        assert!(edit_rect.top() >= 36.0);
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

    // Toggling favorites persists while preserving font_size_px, ui_scale_override, and sibling favs
    let mut state = EditorUiState::new();
    state.set_font_size_px(16.0);
    state.ui_scale_override = Some(1.25);
    state.toggle_favorite_stain(0, &tmp.0);
    assert!(state.favorite_stains.is_empty());
    state.toggle_favorite_stain(12, &tmp.0);
    state.toggle_favorite_stain(5, &tmp.0);
    state.toggle_favorite_furniture(0, &tmp.0);
    assert!(state.favorite_furniture.is_empty());
    state.toggle_favorite_furniture(420, &tmp.0);
    state.toggle_favorite_furniture(88, &tmp.0);
    assert_eq!(state.favorite_stains, vec![12, 5]);
    assert_eq!(state.favorite_furniture, vec![420, 88]);
    assert_eq!(
        load_ui_prefs(&tmp.0),
        Some(UiPreferences {
            font_size_px: 16.0,
            ui_scale_override: Some(1.25),
            favorite_stains: vec![12, 5],
            favorite_furniture: vec![420, 88],
        })
    );
    state.toggle_favorite_stain(12, &tmp.0);
    state.toggle_favorite_furniture(420, &tmp.0);
    assert_eq!(state.favorite_stains, vec![5]);
    assert_eq!(state.favorite_furniture, vec![88]);
    let reloaded = load_ui_prefs(&tmp.0).expect("reload");
    assert_eq!(reloaded.favorite_stains, vec![5]);
    assert_eq!(reloaded.favorite_furniture, vec![88]);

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
        special: SpecialBehavior::None,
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

    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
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

        assert!(tile_h > 70.0 + small_font_size(px) * 2.0);
        assert!(out_h >= px + 10.0);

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
                    options: &options,
                    weather_catalog: &weather_catalog,
                    env_locks: EnvUiLocks::default(),
                    show_light_helpers: false,
                    show_snap_grid: false,
                    dpi_scale: 1.0,
                    status_toast: None,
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
                            draw_group_row(ui, &group, &[id1], px, &data, &mut cmds);
                            for _ in 1..rows {
                                draw_object_row(
                                    ui,
                                    &obj1,
                                    true,
                                    &[id1],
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
        IconKind::PanelRight,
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
        IconKind::FontSize,
        IconKind::HudHide,
        IconKind::Star,
        IconKind::StarOutline,
        IconKind::Gear,
    ];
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
    ] {
        let lbl = match flt {
            OutlinerFilter::All => "전체",
            OutlinerFilter::Hidden => "숨김",
            OutlinerFilter::Locked => "잠금",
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
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![10, 11, 12, 20, 21, 22]);

    // Kind keeps deterministic group order and groups identical catalog_ids regardless of localized labels
    outliner.sort = OutlinerSort::Kind;
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![11, 10, 12, 21, 22, 20]);

    // HeightDesc keeps group order and sorts members + ungrouped descending by Y, tie-broken by id
    outliner.sort = OutlinerSort::HeightDesc;
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![11, 12, 10, 21, 20, 22]);

    // HeightAsc sorts ascending by Y, tie-broken by id
    outliner.sort = OutlinerSort::HeightAsc;
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
    assert_eq!(row_group_ids(&rows), vec![1, 2]);
    assert_eq!(row_obj_ids(&rows), vec![10, 11, 12, 22, 20, 21]);

    // Hidden & Locked filters narrow rows properly
    outliner.sort = OutlinerSort::PlacementOrder;
    outliner.filter = OutlinerFilter::Hidden;
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
    assert_eq!(row_obj_ids(&rows), vec![20]);

    outliner.filter = OutlinerFilter::Locked;
    let rows = build_outliner_rows(&outliner, &objects, &groups, ZoneScope::Interior, None);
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
    let tmp = TempRepoDir::new("dye_rc");
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut ui_state = EditorUiState::new();
    ui_state.favorite_stains = vec![17];
    ui_state.dye_fav_menu = Some(DyeFavMenuState {
        popup_salt: "test_dye".to_owned(),
        stain_id: 17,
        pos: Pos2::new(60.0, 60.0),
    });
    let dye_env = DyePickerEnv {
        catalog: None,
        presets_root: &tmp.0,
    };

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
        CatalogRole::ALL.map(catalog_role_label),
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
        ["화면 · 창", "그래픽 · 품질", "인터페이스", "카메라 · 조작"]
    );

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
    let weather_catalog = WeatherCatalog::default();
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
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
                let options_snapshot = options;
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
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
                    options: &options_snapshot,
                    weather_catalog: &weather_catalog,
                    env_locks: EnvUiLocks::default(),
                    show_light_helpers: false,
                    show_snap_grid: false,
                    dpi_scale: 1.25,
                    status_toast: None,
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
                    },
                    camera: &mut camera,
                    options: &mut options,
                    limit_inactive_fps: &mut limit_inactive_fps,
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
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 720.0));
    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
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
    let mut recorded_right_edges = Vec::new();
    let mut recorded_bottom_edges = Vec::new();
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
                    options: &options,
                    weather_catalog: &weather_catalog,
                    env_locks: EnvUiLocks::default(),
                    show_light_helpers: false,
                    show_snap_grid: false,
                    dpi_scale: 1.25,
                    status_toast: None,
                };
                let out = draw_editor_workspace(
                    ctx,
                    &mut ui_state,
                    &mut data,
                    |ui| {
                        // Deliberately inject a very wide non-wrapping label to verify strict panel containment
                        ui.add(
                            egui::Label::new(
                                "WIDE_UNWRAPPED_TEST_CONTENT_1234567890_ABCDEFGHIJKLMN",
                            )
                            .extend(),
                        );
                    },
                    None,
                );
                assert!(
                    out.viewport_rect.left().abs() < 0.5,
                    "left edge must stay completely open: got {}",
                    out.viewport_rect.left()
                );
                recorded_right_edges.push(out.viewport_rect.right());
                recorded_bottom_edges.push(out.viewport_rect.bottom());
            },
        );
    }
    // Every tab must preserve the exact same right dock and bottom dock edges (never pushed by overflowing children)
    let first_r = recorded_right_edges[0];
    for edge in recorded_right_edges {
        assert!(
            (edge - first_r).abs() < 0.5,
            "right dock edge drifted across tabs: {edge} vs {first_r}"
        );
    }
    let first_b = recorded_bottom_edges[0];
    for edge in recorded_bottom_edges {
        assert!(
            (edge - first_b).abs() < 0.5,
            "bottom dock edge drifted across tabs: {edge} vs {first_b}"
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

    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let weather_catalog = WeatherCatalog::default();
    let options = RenderOptions::default();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();

    let mut run_frame = |state: &mut EditorUiState, sess: &EditorSession, frame: u64| -> Rect {
        let mut vp = Rect::NOTHING;
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut data = EditorUiContext {
                    session: sess,
                    repo: &repo,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    options: &options,
                    weather_catalog: &weather_catalog,
                    env_locks: EnvUiLocks::default(),
                    show_light_helpers: false,
                    show_snap_grid: false,
                    dpi_scale: 1.0,
                    status_toast: None,
                };
                let out = draw_editor_workspace(ctx, state, &mut data, |_| {}, None);
                vp = out.viewport_rect;
            },
        );
        vp
    };

    // (a) Both docks open across all 3 bottom tabs (Catalog, Fixtures, Presets)
    let mut both_open = Rect::NOTHING;
    for (idx, btab) in [
        BottomDockTab::Catalog,
        BottomDockTab::Fixtures,
        BottomDockTab::Presets,
    ]
    .into_iter()
    .enumerate()
    {
        ui_state.select_bottom_tab(btab);
        both_open = run_frame(&mut ui_state, &session, idx as u64 + 1);
        assert!(both_open.left().abs() < 0.5);
        assert!(both_open.right() < screen.width() - 250.0);
        assert!(both_open.bottom() < screen.height() - 180.0);
    }

    // (b) Bottom dock collapsed -> viewport height expands significantly
    ui_state.bottom_dock_open = false;
    let bottom_collapsed = run_frame(&mut ui_state, &session, 10);
    assert!(bottom_collapsed.left().abs() < 0.5);
    assert!(bottom_collapsed.height() > both_open.height() + 150.0);
    assert!(bottom_collapsed.bottom() >= screen.height() - 40.0);

    // (c) Right dock collapsed -> viewport width expands significantly (28px collapsed strip only)
    ui_state.bottom_dock_open = true;
    ui_state.right_dock_open = false;
    let right_collapsed = run_frame(&mut ui_state, &session, 11);
    assert!(right_collapsed.left().abs() < 0.5);
    assert!(right_collapsed.width() > both_open.width() + 240.0);
    assert!(right_collapsed.right() >= screen.width() - 34.0);

    // (d) Right dock split Outliner + Inspector with active selection, then expanded Inspector
    ui_state.right_dock_open = true;
    ui_state.select_right_tab(RightDockTab::Scene);
    session.select(&[id1], SelectionMode::Replace, true);
    ui_state.inspector_expanded = false;
    let split_vp = run_frame(&mut ui_state, &session, 12);
    assert!((split_vp.right() - both_open.right()).abs() < 0.5);

    ui_state.inspector_expanded = true;
    let expanded_vp = run_frame(&mut ui_state, &session, 13);
    assert!((expanded_vp.right() - both_open.right()).abs() < 0.5);
}

#[test]
fn ui_font_fallback_covers_japanese_korean_and_european_glyphs() {
    let defs = build_ui_font_definitions();
    let has_malgun = std::path::Path::new(r"C:\Windows\Fonts\malgun.ttf").exists();
    let has_jp_font = [
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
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
        expected_prefix.push("jp_fallback");
        assert_eq!(
            defs.font_data
                .get("jp_fallback")
                .expect("jp_fallback font data")
                .index,
            0
        );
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

    let ctx = egui::Context::default();
    ctx.set_fonts(defs);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0));
    let samples = [
        "金屏風EX",
        "星芒祭のポスター2022",
        "星芒祭の卓上絵画2025",
        "守護天節のポスター2016",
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
