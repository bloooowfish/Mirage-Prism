use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Color32, FontFamily, Pos2, RawInput, Rect, TextStyle, TextureId, Vec2};

use crate::assets::env::WeatherCatalog;
use crate::catalog::CatalogLoadState;
use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::db::EstateSummaryRow;
use crate::editor::EditorSession;
use crate::editor::document::{ObjectGroup, PresetDocument, PresetId, Transform3D};
use crate::editor::repo::PresetRepository;
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::renderer::RenderOptions;
use crate::scene::ids::{GroupId, HouseSize, HousingDistrict, ZoneScope};
use crate::ui::editor::catalog_drawer::{
    CATALOG_GRID_SPACING, CATALOG_LIST_SPACING_Y, catalog_grid_tile_height,
    catalog_list_row_height, draw_grid_tile, draw_list_row,
};
use crate::ui::editor::dye_picker::{shade_group_label, stain_color32, stain_display_name};
use crate::ui::editor::fixtures_drawer::floors_for_size;
use crate::ui::editor::icons::{IconKind, paint_icon};
use crate::ui::editor::outliner_drawer::{
    OUTLINER_ROW_SPACING_Y, draw_group_row, draw_object_row, outliner_row_height,
};
use crate::ui::editor::ui_prefs::{UiPreferences, load_ui_prefs, prefs_path, save_ui_prefs};
use crate::ui::editor::{
    CatalogViewMode, DEFAULT_FONT_SIZE_PX, DebugTabDrawer, EditorUiCommand, EditorUiContext,
    EditorUiState, EnvUiLocks, FixtureFloorTab, LeftDrawerTab, MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX,
    OutlinerFilter, PendingUnsavedAction, RecoveryPromptState, apply_font_size_to_context,
    apply_font_size_to_style, clamp_font_size, draw_editor_workspace, small_font_size,
    top_bar_height,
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
    };
    save_ui_prefs(&tmp.0, &prefs);
    assert!(prefs_path(&tmp.0).exists());
    assert_eq!(load_ui_prefs(&tmp.0), Some(prefs));

    // Out-of-bounds values are clamped cleanly on save and load
    let extreme = UiPreferences {
        font_size_px: 99.0,
        ui_scale_override: Some(8.0),
    };
    save_ui_prefs(&tmp.0, &extreme);
    assert_eq!(
        load_ui_prefs(&tmp.0),
        Some(UiPreferences {
            font_size_px: MAX_FONT_SIZE_PX,
            ui_scale_override: Some(2.5),
        })
    );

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
        let list_h = catalog_list_row_height(px);
        let tile_w = 88.0f32;
        let tile_h = catalog_grid_tile_height(tile_w, px);
        let out_h = outliner_row_height(px);

        assert!(list_h > px + small_font_size(px) + 6.0);
        assert!(tile_h > 70.0 + small_font_size(px) * 2.0);
        assert!(out_h >= px + 10.0);

        let rows = 5usize;
        let mut measured = [0.0f32; 3];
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
                            ui.spacing_mut().item_spacing.y = CATALOG_LIST_SPACING_Y;
                            for _ in 0..rows {
                                let _ = draw_list_row(ui, &mut data, &entry, false, list_h, px);
                            }
                        })
                        .response
                        .rect
                        .height();
                    measured[1] = ui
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
                                            false,
                                            px,
                                        );
                                    },
                                );
                            }
                        })
                        .response
                        .rect
                        .height();
                    measured[2] = ui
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
            rows as f32 * list_h + (rows - 1) as f32 * CATALOG_LIST_SPACING_Y,
            rows as f32 * tile_h + (rows - 1) as f32 * CATALOG_GRID_SPACING,
            rows as f32 * out_h + (rows - 1) as f32 * OUTLINER_ROW_SPACING_Y,
        ];
        for (idx, kind) in ["catalog_list", "catalog_grid", "outliner"]
            .into_iter()
            .enumerate()
        {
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
        IconKind::ChevronDown,
        IconKind::ChevronRight,
        IconKind::Close,
        IconKind::Eye,
        IconKind::EyeOff,
        IconKind::Lock,
        IconKind::Unlock,
        IconKind::Pin,
        IconKind::PinActive,
        IconKind::Sun,
        IconKind::GridView,
        IconKind::ListView,
        IconKind::Ungroup,
        IconKind::Check,
        IconKind::NoDye,
        IconKind::FontSize,
        IconKind::HudHide,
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
