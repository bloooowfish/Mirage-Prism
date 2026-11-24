use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Pos2, RawInput, Rect, TextureId, Vec2};

use crate::assets::env::WeatherCatalog;
use crate::catalog::CatalogLoadState;
use crate::db::EstateSummaryRow;
use crate::editor::EditorSession;
use crate::editor::document::{PresetDocument, PresetId, Transform3D};
use crate::editor::repo::PresetRepository;
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::renderer::RenderOptions;
use crate::scene::ids::{HouseSize, HousingDistrict};
use crate::ui::editor::dye_picker::{shade_group_label, stain_color32, stain_display_name};
use crate::ui::editor::fixtures_drawer::floors_for_size;
use crate::ui::editor::{
    CatalogViewMode, DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, EnvUiLocks,
    FixtureFloorTab, LeftDrawerTab, OutlinerFilter, PendingUnsavedAction, RecoveryPromptState,
    draw_editor_workspace,
};
use crate::ui::icon_atlas::{ICON_ATLAS_USER_ID, IconAtlasCache};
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
    assert_eq!(state.active_tab, LeftDrawerTab::Catalog);
    assert!(state.drawer_open);

    // Clicking active tab collapses drawer
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(!state.drawer_open);
    assert_eq!(state.active_tab, LeftDrawerTab::Catalog);

    // Clicking another tab re-opens and switches
    state.toggle_tab(LeftDrawerTab::Presets);
    assert!(state.drawer_open);
    assert_eq!(state.active_tab, LeftDrawerTab::Presets);

    // Focus catalog search always opens Catalog and arms focus flag
    state.toggle_tab(LeftDrawerTab::Presets);
    assert!(!state.drawer_open);
    state.focus_catalog_search();
    assert!(state.drawer_open);
    assert_eq!(state.active_tab, LeftDrawerTab::Catalog);
    assert!(state.focus_catalog_search);

    // DebugCompare falls back cleanly when no debug closure is provided
    state.select_tab(LeftDrawerTab::DebugCompare);
    assert_eq!(state.effective_tab(true), LeftDrawerTab::DebugCompare);
    assert_eq!(state.effective_tab(false), LeftDrawerTab::Catalog);
}

#[test]
fn modal_lifecycle_and_dismiss_cascade() {
    let mut state = EditorUiState::new();
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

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
    state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    assert!(state.has_open_modal());
    assert_eq!(state.save_as_modal.name, "My House (사본)");

    // Cascade order: unsaved -> save_as -> new_preset -> world_db
    assert!(state.dismiss_top_modal());
    assert!(state.unsaved_prompt.is_none());
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.save_as_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.new_preset_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.world_db_browser.open);
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());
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
    assert_eq!(stain_display_name(42, None), "Stain #42");
    assert_ne!(stain_color32(0, None), stain_color32(1, None));
}

#[test]
fn filter_state_and_command_invariants() {
    let mut state = EditorUiState::new();
    state.catalog.view_mode = CatalogViewMode::List;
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
}
