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
    let mut harness = HudCatalogHarness::new(&repo, &catalog);
    harness.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let _ = harness.step(&session, &mut state, Vec::new());
    let f1 = harness.step(&session, &mut state, Vec::new());
    assert!(f1.rects.category_rail.is_some() && f1.rects.bottom_overlay.is_some());
    assert!(
        f1.texts.iter().any(|(t, _, _)| t == "건축·구조"),
        "expected outdoor YardStructure filter badge in HUD header"
    );
    assert!(
        f1.texts.iter().any(|(t, _, _)| t.contains("Glade Gazebo")),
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

    let mut click_pos = Pos2::new(60.0, 60.0);
    for (pass, events) in [Vec::new(), click_events_at(Pos2::ZERO)]
        .into_iter()
        .enumerate()
    {
        let ev = if pass == 0 {
            events
        } else {
            click_events_at(click_pos)
        };
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: ev,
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
                    frame_index: (pass + 1) as u64,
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
                    if pass == 0 {
                        let top_left = ui.cursor().min;
                        click_pos = Pos2::new(top_left.x + 40.0, top_left.y + 40.0);
                    }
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
        if pass == 0 {
            assert!(ui_state.dock.bottom_dock_open);
        } else {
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
    }
}
