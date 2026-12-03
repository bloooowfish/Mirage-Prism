use super::*;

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
    state.prefs.ui_lang = UiLanguage::Ko;
    state.set_font_size_px(14.0);
    state.dock.bottom_dock_open = true;
    state.dock.bottom_tab = BottomDockTab::Catalog;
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
    ui_state.prefs.favorite_stains = vec![17];
    ui_state.modals.dye_fav_menu = Some(DyeFavMenuState {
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
    assert!(ui_state.modals.dye_fav_menu.is_none());

    // Frame 2: right-click trigger button -> returns Some(0)
    ui_state.modals.dye_fav_menu = Some(DyeFavMenuState {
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
    assert!(ui_state.modals.dye_fav_menu.is_none());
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
    assert!(ui_state.dock.bottom_dock_open);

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
        vec![EditorUiCommand::Catalog(CatalogCmd::ArmPlacementGhost {
            scope: ZoneScope::Interior,
            catalog_id: 42,
            item_id: 10_042,
        })]
    );
    assert!(!ui_state.dock.bottom_dock_open);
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
    ui_state.prefs.ui_lang = UiLanguage::Ko;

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
        popup_texts.iter().any(|(t, _, _)| t == "염색 없음")
            && !popup_texts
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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorFixtures {
                fixtures: Box::new(expected_cleared),
            }
        )]
    );

    // Interior Window/Door rows also use inline square dye swatches (single row, no "염색 없음" row).
    session.document.shell.active_scope = ZoneScope::Interior;
    session.document.interior.fixtures.window_style = 301;
    session.document.interior.fixtures.window_stain = 1;
    let mut harness_int = FixturesHarness::new(&repo, &catalog);
    let mut ui_state_int = EditorUiState::new();
    ui_state_int.prefs.ui_lang = UiLanguage::Ko;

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
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetInteriorFixtures {
                fixtures: Box::new(expected_int),
            }
        )]
    );
}

#[test]
fn stain_zero_uses_ui_language_label_even_when_catalog_has_english_no_color() {
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(Vec::new(), Vec::new());
    catalog.add_test_stain(StainEntry {
        id: 0,
        shade: 0,
        sub_order: 0,
        item_id: 0,
        srgb: [72, 78, 92],
        linear_rgb: [0.06, 0.07, 0.1],
        is_metallic: false,
        is_housing_applicable: true,
        name: "No Color".to_owned(),
        alias_name: "No Color".to_owned(),
        name_folded: fold_text("No Color"),
        alias_folded: fold_text("No Color"),
        chosung: String::new(),
    });
    assert_eq!(
        stain_display_name_for(UiLanguage::Ko, 0, Some(&catalog)),
        "염색 없음"
    );
    assert_eq!(
        stain_display_name_for(UiLanguage::En, 0, Some(&catalog)),
        "No Dye"
    );
    assert_eq!(
        stain_display_name_for(UiLanguage::Ja, 0, Some(&catalog)),
        "染色なし"
    );
}

struct HudDyeFrameOut {
    rects: FloatingHudRects,
    texts: Vec<(String, Rect, Rect)>,
    pure_white_swatches: Vec<Pos2>,
    cmds: Vec<EditorUiCommand>,
}

fn run_hud_dye_frame(
    ctx: &egui::Context,
    session: &EditorSession,
    repo: &PresetRepository,
    catalog: &HousingCatalog,
    ui_state: &mut EditorUiState,
    atlas: &mut IconAtlasCache,
    events: Vec<egui::Event>,
) -> HudDyeFrameOut {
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
                frame_index: 2,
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
    let texts = collect_rendered_texts(&out.shapes);
    let mut pure_white_swatches = Vec::new();
    fn visit_swatches(shape: &egui::epaint::Shape, out: &mut Vec<Pos2>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit_swatches(s, out);
                }
            }
            egui::epaint::Shape::Rect(r)
                if r.rect.width() >= 14.0
                    && r.rect.width() <= 28.0
                    && (r.rect.width() - r.rect.height()).abs() < 1.5
                    && r.fill.r() == r.fill.g()
                    && r.fill.g() == r.fill.b()
                    && r.fill.r() >= 120 =>
            {
                out.push(r.rect.center());
            }
            _ => {}
        }
    }
    for s in &out.shapes {
        visit_swatches(&s.shape, &mut pure_white_swatches);
    }
    HudDyeFrameOut {
        rects,
        texts,
        pure_white_swatches,
        cmds,
    }
}

#[test]
fn inspector_dye_flyout_opens_left_stays_open_on_pick_and_closes_on_escape() {
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![mock_furniture_entry(1, "Dyeable Lamp")],
        Vec::new(),
    );
    catalog.add_test_stain(StainEntry {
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
    let (_tmp, repo, mut session) = setup_test_session("insp_dye_flyout");
    let (obj_id, _) = session
        .spawn_object(1, 10_001, Transform3D::default(), 0)
        .unwrap();
    session.select(&[obj_id], SelectionMode::Replace, true);

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut atlas = IconAtlasCache::new();

    let _ = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let f0 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let insp_rect = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "염색 없음" && insp_rect.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("inspector dye trigger");

    // Frame N: open flyout by clicking trigger.
    let _ = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(trigger_pos),
    );
    let f2 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let search_rect = f2
        .texts
        .iter()
        .find(|(t, _, _)| t == "염료 검색")
        .map(|(_, r, _)| *r)
        .expect("simplified dye search hint inside flyout");
    assert!(
        search_rect.right() <= insp_rect.left() + 2.0,
        "flyout should appear to the left of inspector: search={search_rect:?}, insp={insp_rect:?}"
    );
    assert!(
        !f2.texts.iter().any(|(t, _, _)| t.contains("염색 없음 (0)")),
        "reset button should not show (0)"
    );

    // Click Pure White swatch in the flyout; flyout should remain open.
    let swatch_pos = f2
        .pure_white_swatches
        .iter()
        .copied()
        .find(|p| p.x < insp_rect.left())
        .expect("stain swatch in left flyout");
    let f3 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(swatch_pos),
    );
    assert_eq!(
        f3.cmds,
        vec![EditorUiCommand::Appearance(AppearanceCmd::DyeSelected {
            stain: 1
        })]
    );
    let f4 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(
        f4.texts.iter().any(|(t, _, _)| t == "염료 검색"),
        "inspector dye flyout must stay open after picking a swatch for comparison"
    );

    // Pressing Escape closes the flyout.
    let esc_events = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let _ = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        esc_events,
    );
    let f6 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    assert!(
        !f6.texts.iter().any(|(t, _, _)| t == "염료 검색"),
        "Escape should close the inspector dye flyout"
    );
}

fn build_dense_dye_test_catalog() -> HousingCatalog {
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![mock_furniture_entry(1, "Dyeable Lamp")],
        Vec::new(),
    );
    let mut next_id = 1u8;
    for (shade, count) in [(2u8, 8usize), (4, 12), (5, 12), (6, 12), (7, 12)] {
        for sub in 0..count {
            let id = next_id;
            next_id += 1;
            catalog.add_test_stain(StainEntry {
                id,
                shade,
                sub_order: sub as u8,
                item_id: 5700 + u32::from(id),
                srgb: [235, 235, 235],
                linear_rgb: [0.83, 0.83, 0.83],
                is_metallic: false,
                is_housing_applicable: true,
                name: format!("염료 {id}"),
                alias_name: format!("Dye {id}"),
                name_folded: fold_text(&format!("염료 {id}")),
                alias_folded: fold_text(&format!("Dye {id}")),
                chosung: String::new(),
            });
        }
    }
    catalog
}

struct FlyoutRects {
    frames: Vec<Rect>,
    bars: Vec<Rect>,
    swatches: Vec<Rect>,
}

fn collect_flyout_bar_and_swatches(
    shapes: &[egui::epaint::ClippedShape],
    insp_left: f32,
) -> FlyoutRects {
    fn visit_flyout_rects(shape: &egui::epaint::Shape, insp_left: f32, out: &mut FlyoutRects) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit_flyout_rects(s, insp_left, out);
                }
            }
            egui::epaint::Shape::Rect(r) if r.rect.right() < insp_left => {
                if r.rect.width() >= 200.0 && r.rect.height() >= 200.0 {
                    out.frames.push(r.rect);
                } else if (r.rect.width() - 6.0).abs() < 0.6 && r.rect.height() >= 80.0 {
                    out.bars.push(r.rect);
                } else if r.rect.width() >= 19.0
                    && r.rect.width() <= 26.0
                    && (r.rect.width() - r.rect.height()).abs() < 1.5
                    && r.fill.r() >= 120
                {
                    out.swatches.push(r.rect);
                }
            }
            _ => {}
        }
    }
    let mut out = FlyoutRects {
        frames: Vec::new(),
        bars: Vec::new(),
        swatches: Vec::new(),
    };
    for s in shapes {
        visit_flyout_rects(&s.shape, insp_left, &mut out);
    }
    out
}

#[test]
fn dye_flyout_scrollbar_aligns_right_edge_with_swatch_gap() {
    let catalog = build_dense_dye_test_catalog();
    let (_tmp, repo, mut session) = setup_test_session("dye_flyout_scroll_align");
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
        let _ = run_hud_dye_frame(
            &ctx,
            &session,
            &repo,
            &catalog,
            &mut ui_state,
            &mut atlas,
            Vec::new(),
        );
    }
    let f0 = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        Vec::new(),
    );
    let insp_rect = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "염색 없음" && insp_rect.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("inspector dye trigger");

    let _ = run_hud_dye_frame(
        &ctx,
        &session,
        &repo,
        &catalog,
        &mut ui_state,
        &mut atlas,
        click_events_at(trigger_pos),
    );
    for _ in 0..2 {
        let _ = run_hud_dye_frame(
            &ctx,
            &session,
            &repo,
            &catalog,
            &mut ui_state,
            &mut atlas,
            Vec::new(),
        );
    }

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut cmds = Vec::new();
    let final_out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
            let mut data = EditorUiContext {
                session: &session,
                repo: &repo,
                designs: &[],
                placement_hint: None,
                catalog: Some(&catalog),
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 10,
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

    let flyout_shapes = collect_flyout_bar_and_swatches(&final_out.shapes, insp_rect.left());
    let flyout_rect = flyout_shapes
        .frames
        .into_iter()
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("flyout frame rect");
    let bar_rect = flyout_shapes
        .bars
        .into_iter()
        .max_by(|a, b| a.height().total_cmp(&b.height()))
        .expect("dye palette scrollbar track");
    let max_swatch_right = flyout_shapes
        .swatches
        .into_iter()
        .map(|r| r.right())
        .reduce(f32::max)
        .expect("dye swatches in flyout");

    let swatch_scroll_gap = bar_rect.left() - max_swatch_right;
    assert!(
        swatch_scroll_gap >= 8.0,
        "expected comfortable gap between swatch grid and scrollbar, got {swatch_scroll_gap:.1} (bar={bar_rect:?}, swatch_right={max_swatch_right:.1})"
    );
    let inner_right = flyout_rect.right() - 8.0;
    assert!(
        (inner_right - bar_rect.right()).abs() <= 2.5,
        "scrollbar should sit flush with flyout right inner edge ({inner_right:.1} vs bar_right={:.1}, flyout={flyout_rect:?})",
        bar_rect.right()
    );
}
