use super::*;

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
                ui_state.prefs.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                ui_state.dock.bottom_dock_open = true;
                ui_state.dock.bottom_tab = BottomDockTab::Fixtures;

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

#[test]
fn united_exterior_locks_individual_slots_and_unequips_cleanly() {
    use crate::model::StoredHouseExterior;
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
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let (shapes, cmds) = harness.run(&session, Vec::new(), &mut ui_state);
    assert!(cmds.is_empty());
    let texts = collect_rendered_texts(&shapes);
    let active_united_heading = texts
        .iter()
        .find(|(t, _, _)| t.contains("적용 중인 일체형 외벽"))
        .map(|(_, r, _)| *r)
        .expect("right card heading rendered");
    let left_col_plot = texts
        .iter()
        .find(|(t, _, _)| t.contains("주변 환경"))
        .map(|(_, r, _)| *r)
        .expect("left column plot/surroundings heading rendered");
    assert!(
        left_col_plot.left() < 300.0 && active_united_heading.left() > left_col_plot.right(),
        "plot/surroundings card ({left_col_plot:?}) must stay in column 1 to the left of active card ({active_united_heading:?})"
    );
    assert!(
        !texts
            .iter()
            .any(|(t, _, _)| t.contains("일체형 외벽 프리셋")),
        "duplicate left-column united preset picker must be omitted while united exterior is active"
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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorFixtures {
                fixtures: Box::new(expected_default.clone()),
            }
        )]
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
        (left_col_plot.left() - picker_lbl_rect_restored.left()).abs() < 4.0,
        "column 1 left position shifted from {} to {}",
        left_col_plot.left(),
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
    ui_state.prefs.ui_lang = UiLanguage::En;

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
                    crate::ui::editor::app_modals::draw_modals(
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
        ui_state.modals.pending_size_change,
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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::ConfirmHouseSizeReset {
                size: HouseSize::Small,
                district: HousingDistrict::LavenderBeds,
            }
        )]
    );
    assert!(ui_state.modals.pending_size_change.is_none());

    // Cancel and Escape dismiss cleanly across all 3 languages without emitting commands.
    for lang in UiLanguage::ALL {
        ui_state.prefs.ui_lang = lang;
        ui_state.modals.pending_size_change = Some((HouseSize::Medium, HousingDistrict::Mist));
        let (modal_shapes, modal_cmds) =
            run_fixtures_and_modals(Vec::new(), &mut ui_state, &session);
        assert!(modal_cmds.is_empty());
        check_clipped_shapes_for_overflow(&modal_shapes, screen, "size-confirm-modal");
        assert!(ui_state.dismiss_top_modal());
        assert!(ui_state.modals.pending_size_change.is_none());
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
    ui_state.prefs.ui_lang = UiLanguage::En;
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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorSurroundings(ExteriorSurroundings::FlatStudio)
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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorSurroundings(ExteriorSurroundings::Ward {
                district: HousingDistrict::LavenderBeds,
                plot_number: 3,
            })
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
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.modals.new_preset_modal.open = true;
    ui_state.modals.new_preset_modal.size = HouseSize::Medium;
    ui_state.modals.new_preset_modal.renovation_row_id = 3; // Large -> must auto-reset when mismatched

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
                crate::ui::editor::app_modals::draw_modals(egui_ctx, ui_state, &data, &mut cmds);
            },
        );
        (out.shapes, cmds)
    };

    let (_shapes1, _) = run_ui(Vec::new(), &mut ui_state);
    assert_eq!(
        ui_state.modals.new_preset_modal.renovation_row_id, 0,
        "incompatible renovation must reset when modal size mismatches"
    );
    // Close modal so it does not eat pointer input to the background fixtures panel.
    ui_state.modals.new_preset_modal.open = false;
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
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.right_tab = RightDockTab::Atmosphere;
    ui_state.dock.right_dock_open = true;
    ui_state.dock.bottom_dock_open = false;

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
                    apply_font_size_to_context(ctx, ui_state.prefs.font_size_px);
                    let mut cmds = Vec::new();
                    let ui_lang = ui_state.prefs.ui_lang;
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
    options.postfx.enable_dof = true;
    options.postfx.enable_motion_blur = true;
    let enabled_texts = render_fx(false, &mut options);
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "초점 거리"));
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "조리개값"));
    assert!(enabled_texts.iter().any(|(t, _, _)| t == "블러 강도"));
}

#[test]
fn interior_window_door_locks_when_united_exterior_is_active() {
    use crate::model::StoredHouseExterior;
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
    ui_state.prefs.ui_lang = UiLanguage::Ko;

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

struct HudFlyoutStep {
    rects: FloatingHudRects,
    texts: Vec<(String, Rect, Rect)>,
    cmds: Vec<EditorUiCommand>,
}

fn run_hud_flyout_step(
    ctx: &egui::Context,
    session: &EditorSession,
    repo: &PresetRepository,
    catalog: &HousingCatalog,
    ui_state: &mut EditorUiState,
    atlas: &mut IconAtlasCache,
    events: Vec<egui::Event>,
) -> HudFlyoutStep {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let mut cmds = Vec::new();
    let mut rects = FloatingHudRects::default();
    let catalog_state = CatalogLoadState::Idle;
    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |egui_ctx| {
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
            let mut data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: Some(catalog),
                catalog_state: &catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 4,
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
            rects =
                draw_floating_hud_measured(egui_ctx, ui_state, &mut data, &mut cmds, |_| {}, None);
        },
    );
    HudFlyoutStep {
        rects,
        texts: collect_rendered_texts(&out.shapes),
        cmds,
    }
}

#[test]
fn partition_wallpaper_picker_opens_left_flyout_and_stays_open_on_pick() {
    use crate::catalog::types::MaterialChoiceEntry;

    let mut entry = mock_furniture_entry(1, "Blank Partition");
    entry.special = SpecialBehavior::MaterialSlot { vase_kind: 3 };
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(vec![entry], Vec::new());
    catalog.add_test_vase_material(
        3,
        (2001, 2067),
        MaterialChoiceEntry {
            vase_flower_row_id: 2001,
            sub_id: 2001,
            flower_kind: 1,
            color_idx: 0,
            item_id: 20_001,
            icon_id: 0,
            preview_picture_icon_id: None,
            name: "Riviera Interior Wall".to_owned(),
            alias_name: "Riviera Interior Wall".to_owned(),
            name_folded: fold_text("Riviera Interior Wall"),
            alias_folded: fold_text("Riviera Interior Wall"),
            chosung: String::new(),
        },
    );

    let (_tmp, repo, mut session) = setup_test_session("part_wall_flyout");
    let (obj_id, _) = session
        .spawn_object(1, 10_001, Transform3D::default(), 0)
        .unwrap();
    session.select(&[obj_id], SelectionMode::Replace, true);

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut atlas = IconAtlasCache::new();

    for _ in 0..2 {
        let _ = run_hud_flyout_step(
            &ctx,
            &session,
            &repo,
            &catalog,
            &mut ui_state,
            &mut atlas,
            Vec::new(),
        );
    }
    let f0 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let insp = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "비어 있음" && insp.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("partition wallpaper dropdown");

    let _ = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(trigger_pos),
    );
    let f2 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let item_rect = f2
        .texts
        .iter()
        .find(|(t, r, _)| t == "Riviera Interior Wall" && r.right() <= insp.left() + 2.0)
        .map(|(_, r, _)| *r)
        .expect("partition wallpaper option rendered in left flyout");

    let f3 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(item_rect.center()),
    );
    assert!(
        f3.cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::Appearance(AppearanceCmd::SetObjectCustomData {
                id,
                material_item_key: 2001,
                ..
            }) if *id == obj_id
        )),
        "picking partition wallpaper must emit SetObjectCustomData: {:?}",
        f3.cmds
    );
    let f4 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(
        f4.texts
            .iter()
            .any(|(t, r, _)| t == "Riviera Interior Wall" && r.right() <= insp.left() + 2.0),
        "partition wallpaper flyout should stay open on pick for live comparison"
    );
}

#[test]
fn interior_wall_picker_opens_beside_bottom_overlay_without_inline_ids() {
    use crate::catalog::types::{FixtureEntry, FixtureSlotKind};

    let mut catalog = mock_united_catalog();
    catalog.fixtures.push(FixtureEntry {
        domain: ZoneScope::Interior,
        kind: FixtureSlotKind::InteriorWall,
        fixture_id: 66_054,
        item_id: 66_054,
        plot_size: None,
        united_part_ids: None,
        dye_count: 0,
        icon_id: 0,
        name: "Storm Interior Wall".to_owned(),
        alias_name: "Storm Interior Wall".to_owned(),
        name_folded: fold_text("Storm Interior Wall"),
        alias_folded: fold_text("Storm Interior Wall"),
        chosung: String::new(),
    });

    let (_tmp, repo, mut session) = setup_test_session("int_wall_flyout");
    session.document.shell.active_scope = ZoneScope::Interior;

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.bottom_dock_open = true;
    ui_state.dock.bottom_tab = BottomDockTab::Fixtures;
    let mut atlas = IconAtlasCache::new();

    for _ in 0..2 {
        let _ = run_hud_flyout_step(
            &ctx,
            &session,
            &repo,
            &catalog,
            &mut ui_state,
            &mut atlas,
            Vec::new(),
        );
    }
    let f0 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(!f0.texts.iter().any(|(t, _, _)| t.contains("기본값 (0)")));
    let overlay = f0.rects.bottom_overlay.expect("fixtures overlay visible");
    let wall_lbl = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "내벽" && overlay.contains(r.center()))
        .map(|(_, r, _)| *r)
        .expect("interior wall slot label");
    let wall_btn_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| {
            t == "기본값"
                && overlay.contains(r.center())
                && (r.center().y - wall_lbl.center().y).abs() < 8.0
        })
        .map(|(_, r, _)| r.center())
        .expect("interior wall dropdown trigger");

    let _ = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(wall_btn_pos),
    );
    let f2 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(
        !f2.texts.iter().any(|(t, _, _)| t.contains("(#66054)")),
        "fixture picker list should omit inline (#id) suffix"
    );
    let wall_opt_rect = f2
        .texts
        .iter()
        .find(|(t, _, _)| t == "Storm Interior Wall")
        .map(|(_, r, _)| *r)
        .expect("clean Storm Interior Wall option");
    assert!(
        wall_opt_rect.left() >= overlay.right() - 2.0,
        "interior wall picker should float cleanly beside fixtures overlay: opt={wall_opt_rect:?}, overlay={overlay:?}"
    );

    let f3 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(wall_opt_rect.center()),
    );
    assert!(
        f3.cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::Appearance(AppearanceCmd::SetInteriorFixtures { fixtures })
                if fixtures.ground_walls == 66_054
        )),
        "picking interior wall must emit SetInteriorFixtures(ground_walls = 66_054): {:?}",
        f3.cmds
    );
    let f4 = run_hud_flyout_step(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(
        f4.texts
            .iter()
            .any(|(t, r, _)| t == "Storm Interior Wall" && r.left() >= overlay.right() - 2.0),
        "interior wall flyout should stay open beside panel on pick for live comparison"
    );
}
