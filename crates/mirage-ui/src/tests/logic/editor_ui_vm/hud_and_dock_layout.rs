use super::*;

#[test]
fn side_panel_bounds_never_detach_from_resize_edge() {
    let (_tmp, repo, session) = setup_test_session("sidepanel_clip");
    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.set_font_size_px(18.0);
    ui_state.dock.inspector_pinned = true;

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
                apply_font_size_to_context(ctx, ui_state.prefs.font_size_px);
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

pub(in crate::tests::logic) fn assert_floating_hud_disjoint(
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

pub(in crate::tests::logic) fn run_dock_layout_measured(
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
                apply_font_size_to_context(ctx, state.prefs.font_size_px);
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
            assert!(hud.category_rail.expect("rail").height() <= 430.0);
            assert_floating_hud_disjoint(
                &hud,
                screen,
                ui_state.dock.bottom_tab,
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
            ui_state.dock.inspector_collapsed = false;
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

            ui_state.dock.inspector_collapsed = true;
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
        }
    }
}

#[test]
fn atmosphere_panel_coexists_with_inspector_when_selected() {
    let (_tmp, repo, mut session) = setup_test_session("atmosphere_inspector_coexist");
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
            ui_state.select_bottom_tab(BottomDockTab::Catalog);
            ui_state.select_right_tab(RightDockTab::Atmosphere);
            let tag = format!("{res_w:.0}x{res_h:.0}@{font_px:.0}px");

            session.select(&[id1], SelectionMode::Replace, true);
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
            let atmo = hud.right_panel.expect("atmosphere panel visible");
            let insp = hud
                .inspector_card
                .expect("inspector remains visible below atmosphere when selected");
            assert!(hud.outliner_card.is_none());
            assert!(
                atmo.bottom() < insp.top(),
                "{tag} atmosphere+inspector overlap: {atmo:?} vs {insp:?}"
            );
            assert_floating_hud_disjoint(
                &hud,
                screen,
                BottomDockTab::Catalog,
                &format!("{tag} atmosphere"),
            );

            session.select(&[], SelectionMode::Replace, true);
            ui_state.dock.inspector_pinned = false;
            let (_vp2, hud_no_sel) = run_dock_layout_measured(
                &egui_ctx,
                screen,
                &mut ui_state,
                &session,
                &repo,
                &mut atlas,
                13,
            );
            assert!(hud_no_sel.right_panel.is_some());
            assert!(hud_no_sel.inspector_card.is_none());
            assert_floating_hud_disjoint(
                &hud_no_sel,
                screen,
                BottomDockTab::Catalog,
                &format!("{tag} atmosphere_no_sel"),
            );
        }
    }
}

pub(in crate::tests::logic) fn run_hud_with_debug_frames(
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
                apply_font_size_to_context(ctx, ui_state.prefs.font_size_px);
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
            assert_floating_hud_disjoint(&hud, screen, ui_state.dock.bottom_tab, &tag);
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
            ui_state.dock.inspector_collapsed = true;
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
                ui_state.dock.bottom_tab,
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
            ui_state.dock.inspector_collapsed = false;
            ui_state.dock.inspector_pinned = true;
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
                ui_state.dock.bottom_tab,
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
        let inner_gap = b.atmosphere.left() - b.outliner.right();
        if let Some(dbg_rect) = b.debug {
            assert!(b.atmosphere.right() < dbg_rect.left());
            assert!(dbg_rect.right() < b.fixtures.left());
        } else {
            assert!(b.atmosphere.right() < b.fixtures.left());
        }
        assert!(b.fixtures.right() < b.controls.left());
        let group_gap = b.controls.left() - b.fixtures.right();
        assert!(group_gap > inner_gap + 4.0);
        assert!(b.controls.right() < b.hud_hide.left());
        assert!(b.hud_hide.right() < b.settings.left());
    }
}

#[test]
fn utility_strip_fixtures_tooltip_follows_active_scope() {
    use crate::housing_scene::ids::ZoneScope;

    let (_tmp, repo, mut session) = setup_test_session("utility_strip_scope_tip");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    egui_ctx.style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let mut run_hover = |sess: &EditorSession, state: &mut EditorUiState, frame_base: u64| {
        let mut fix_center = Pos2::ZERO;
        for step in 0..5u64 {
            let events = if step == 2 {
                vec![egui::Event::PointerMoved(fix_center)]
            } else {
                Vec::new()
            };
            let out = egui_ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    time: Some((frame_base + step) as f64),
                    focused: true,
                    ..Default::default()
                },
                |ctx| {
                    let mut data = EditorUiContext {
                        session: sess,
                        repo: &repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: &mut atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: frame_base + step,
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
                    let hud =
                        draw_floating_hud_measured(ctx, state, &mut data, &mut cmds, |_| {}, None);
                    fix_center = hud.utility_buttons.fixtures.center();
                },
            );
            if step == 4 {
                return collect_rendered_texts(&out.shapes);
            }
        }
        Vec::new()
    };

    session
        .switch_active_scope(ZoneScope::Exterior)
        .expect("large plot supports exterior");
    let ext_texts = run_hover(&session, &mut ui_state, 10);
    assert!(
        ext_texts
            .iter()
            .any(|(t, _, _)| t.contains(UiLanguage::Ko.t("hud.tab.exterior_tip"))),
        "expected exterior tooltip, got: {ext_texts:?}"
    );
    assert!(
        !ext_texts
            .iter()
            .any(|(t, _, _)| t.contains(UiLanguage::Ko.t("hud.fixtures_renovation"))),
        "interior tooltip leaked in exterior mode: {ext_texts:?}"
    );

    session
        .switch_active_scope(ZoneScope::Interior)
        .expect("large plot supports interior");
    let int_texts = run_hover(&session, &mut ui_state, 20);
    assert!(
        int_texts
            .iter()
            .any(|(t, _, _)| t.contains(UiLanguage::Ko.t("hud.fixtures_renovation"))),
        "expected interior tooltip, got: {int_texts:?}"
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
            ui_state.prefs.ui_lang = lang;
            ui_state.set_font_size_px(font_px);
            ui_state.dock.bottom_dock_open = true;
            ui_state.dock.bottom_tab = BottomDockTab::Catalog;
            ui_state.dock.right_dock_open = true;
            ui_state.dock.right_tab = RightDockTab::Scene;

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
                        apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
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
            assert!(outliner.width() <= 340.5);
            if (font_px - 14.0).abs() < 0.01 {
                assert!(outliner.width() <= 276.5, "got {}", outliner.width());
            }
            assert!(overlay.width() <= 840.5 && overlay.height() <= 376.5);
        }
    }
}
