use super::*;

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
            if let EditorUiCommand::Selection(SelectionCmd::SelectObjects {
                ids,
                mode,
                drill_down,
            }) = cmd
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
            if let Some(cmd) = cmds.into_iter().find(|c| {
                matches!(
                    c,
                    EditorUiCommand::Selection(SelectionCmd::ToggleGroupHidden { .. })
                )
            }) {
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
        EditorUiCommand::Selection(SelectionCmd::ToggleGroupHidden {
            id: gid,
            hidden: true,
        })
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
        EditorUiCommand::Selection(SelectionCmd::ToggleGroupHidden {
            id: gid,
            hidden: false,
        })
    );

    // Stale group.hidden == true while a member is visible -> Eye treats group as visible and hides it.
    session.document.interior.furniture[0].hidden = false;
    harness.ui_state.outliner.cached_key = None;
    assert_eq!(
        harness.find_eye_toggle(&repo, &session),
        EditorUiCommand::Selection(SelectionCmd::ToggleGroupHidden {
            id: gid,
            hidden: true,
        })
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
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Replace,
            drill_down: true,
        })),
        "step 1 got {cmds:?}"
    );

    // 2. Ctrl+click Group B -> Add [b1, b2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 1, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![b1, b2],
            mode: SelectionMode::Add,
            drill_down: true,
        })),
        "step 2 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2, b1, b2]);

    // 3. Ctrl+click Group A when all selected -> Remove [a1, a2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 0, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Remove,
            drill_down: true,
        })),
        "step 3 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[b1, b2]);

    // 4. Ctrl+click Group A when only subset [a1] is selected -> Add [a1, a2] (not toggle!)
    session.select(&[a1], SelectionMode::Replace, true);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 0, ctrl);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![a1, a2],
            mode: SelectionMode::Add,
            drill_down: true,
        })),
        "step 4 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2]);

    // 5. Shift+click Group C from Group A across collapsed Group B -> Add [a1, a2, b1, b2, c1, c2]
    let cmds = harness.click_row(&repo, &mut session, list_rect, 2, shift);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![a1, a2, b1, b2, c1, c2],
            mode: SelectionMode::Add,
            drill_down: true,
        })),
        "step 5 got {cmds:?}"
    );
    assert_eq!(session.selection.ordered_ids(), &[a1, a2, b1, b2, c1, c2]);

    // 6. Plain click Group A, Shift+click ungrouped object u1 (row 3) -> selects A + B + C + u1
    harness.click_row(&repo, &mut session, list_rect, 0, egui::Modifiers::NONE);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 3, shift);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![a1, a2, b1, b2, c1, c2, u1],
            mode: SelectionMode::Add,
            drill_down: true,
        })),
        "step 6 got {cmds:?}"
    );

    // 7. Reverse: plain click u1 (row 3), Shift+click Group B (row 1) -> selects B + C + u1
    harness.click_row(&repo, &mut session, list_rect, 3, egui::Modifiers::NONE);
    let cmds = harness.click_row(&repo, &mut session, list_rect, 1, shift);
    assert!(
        cmds.contains(&EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![b1, b2, c1, c2, u1],
            mode: SelectionMode::Add,
            drill_down: true,
        })),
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
    ui_state.prefs.ui_lang = UiLanguage::Ko;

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
            if let Some(EditorUiCommand::Selection(SelectionCmd::GroupSelected { name })) =
                cmds.into_iter().find(|c| {
                    matches!(
                        c,
                        EditorUiCommand::Selection(SelectionCmd::GroupSelected { .. })
                    )
                })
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

    ui_state.prefs.ui_lang = UiLanguage::En;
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
