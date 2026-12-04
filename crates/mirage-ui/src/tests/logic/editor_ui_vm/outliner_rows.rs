use super::*;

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
            deletable_count: 1,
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
            deletable_count: 1,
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
            deletable_count: 0,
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
    assert_eq!(target_all_locked.deletable_count, 0);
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
                apply_font_size_to_context(egui_ctx, st.prefs.font_size_px);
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
        cmds_sel_del.contains(&EditorUiCommand::Selection(SelectionCmd::DeleteSelected)),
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
        cmds_sel_hide.contains(&EditorUiCommand::Selection(
            SelectionCmd::SetObjectsHidden {
                ids: vec![id1, id2],
                hidden: true,
            }
        )),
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
        cmds_unsel_del.contains(&EditorUiCommand::Selection(SelectionCmd::DeleteObjects(
            vec![id3]
        ))),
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
