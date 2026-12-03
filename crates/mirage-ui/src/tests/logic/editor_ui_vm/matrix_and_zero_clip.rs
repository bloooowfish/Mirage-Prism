use super::*;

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
                ui_state.prefs.ui_lang = lang;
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

pub(in crate::tests::logic) struct MatrixCase {
    pub(in crate::tests::logic) res_w: f32,
    pub(in crate::tests::logic) res_h: f32,
    pub(in crate::tests::logic) font_px: f32,
    pub(in crate::tests::logic) lang: UiLanguage,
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
    ui_state.prefs.ui_lang = case.lang;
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
        ui_state.dock.bottom_tab = btab;
        ui_state.dock.bottom_dock_open = bopen;
        ui_state.dock.right_tab = rtab;
        ui_state.dock.right_dock_open = true;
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
                    apply_font_size_to_context(ctx, ui_state.prefs.font_size_px);
                    let mut cmds = Vec::new();
                    let ui_lang = ui_state.prefs.ui_lang;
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
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;

    ui_state.modals.options_modal_open = true;
    for tab in OptionsTab::ALL {
        ui_state.modals.options_tab = tab;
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
                apply_font_size_to_context(ctx, ui_state.prefs.font_size_px);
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
                    limit_idle_fps: &mut limit_idle_fps,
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
                ui_state.prefs.ui_lang = lang;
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
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.modals.options_modal_open = true;
    ui_state.modals.quit_confirm_open = true;
    ui_state.set_font_size_px(18.0);
    ui_state.dock.inspector_pinned = true;

    for (i, tab) in OptionsTab::ALL.into_iter().enumerate() {
        ui_state.modals.options_tab = tab;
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
                    limit_idle_fps: &mut limit_idle_fps,
                    wheel_mode: &mut wheel_mode,
                    locks: SyncUiLocks::default(),
                    actions: &mut actions,
                };
                draw_options_modal(ctx, &mut ui_state, &data, &mut opt_args);
            },
        );
    }
}
