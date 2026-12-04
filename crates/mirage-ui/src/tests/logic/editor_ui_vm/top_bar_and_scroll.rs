use super::*;

#[test]
fn scroll_hover_gate_suppresses_hover_during_scroll_and_partial_clip() {
    use crate::ui::editor::theme;
    let ctx = egui::Context::default();
    let list_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 140.0));
    let step = |time: f64, events: Vec<egui::Event>| -> (Option<usize>, bool, bool) {
        let mut hovered_row = None;
        let mut sliver_raw_hit = false;
        let mut sliver_gated_hit = false;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(list_rect),
                time: Some(time),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(egui_ctx, |ui| {
                        theme::VScroll::new("mp_test_scroll_hover")
                            .max_height(list_rect.height())
                            .auto_shrink([false, false])
                            .hover_gate(true)
                            .show(ui, |ui| {
                                let clip = ui.clip_rect();
                                let sliver = Rect::from_min_size(
                                    Pos2::new(clip.left(), clip.top() - 14.0),
                                    Vec2::new(ui.available_width(), 22.0),
                                );
                                sliver_raw_hit = ui.rect_contains_pointer(sliver);
                                sliver_gated_hit = theme::row_hovered_in_scroll(ui, sliver);
                                for idx in 0..20 {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 22.0),
                                        egui::Sense::hover(),
                                    );
                                    if rect.intersects(ui.clip_rect())
                                        && theme::row_hovered_in_scroll(ui, rect)
                                    {
                                        hovered_row = Some(idx);
                                    }
                                }
                            });
                    });
            },
        );
        (hovered_row, sliver_raw_hit, sliver_gated_hit)
    };

    let cursor_row1 = Pos2::new(60.0, 32.0);
    let _ = step(1.0, vec![egui::Event::PointerMoved(cursor_row1)]);
    let (hovered_idle, _, _) = step(1.05, vec![egui::Event::PointerMoved(cursor_row1)]);
    assert_eq!(
        hovered_idle,
        Some(1),
        "unscrolled visible row under pointer must hover"
    );

    // Wheel scroll with stationary pointer immediately suppresses hover reveal.
    let (hovered_wheel, _, _) = step(
        1.07,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -30.0),
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        hovered_wheel, None,
        "wheel scrolling must suppress row hover"
    );

    // Drain egui's exponential smooth-scroll frames at 60 FPS; hover must stay suppressed.
    for k in 1..=15 {
        let t = 1.07 + 0.016 * (k as f64);
        let (h, _, _) = step(t, Vec::new());
        assert_eq!(
            h, None,
            "smooth-scroll settle frame {k} must stay suppressed"
        );
    }

    // Even after grace window elapses, stationary pointer does NOT pop hover back in.
    let (hovered_settled, _, _) = step(1.60, Vec::new());
    assert_eq!(
        hovered_settled, None,
        "stationary pointer after scroll must remain suppressed"
    );

    // Deliberate pointer movement (>= 3px) re-enables hover on the newly aligned row;
    // half-clipped sliver stays false even when raw rect_contains_pointer is true.
    let cursor_moved = Pos2::new(66.0, 34.0);
    let (hovered_moved, _, _) = step(1.62, vec![egui::Event::PointerMoved(cursor_moved)]);
    assert!(
        hovered_moved.is_some(),
        "deliberate pointer move must restore row hover"
    );

    let (_, sliver_raw, sliver_gated) =
        step(1.64, vec![egui::Event::PointerMoved(Pos2::new(66.0, 3.0))]);
    assert!(
        sliver_raw,
        "pointer must actually sit inside top 8px sliver"
    );
    assert!(
        !sliver_gated,
        "half-clipped sliver row at top edge must not trigger hover"
    );
}

#[test]
fn vscroll_handle_stays_clamped_inside_track_at_extremes() {
    use crate::ui::editor::theme;

    let track = Rect::from_min_max(Pos2::new(100.0, 11.0), Pos2::new(106.0, 309.0));
    let inner_h = 300.0;
    let content_h = 13_090.0; // 595 items
    let max_offset = content_h - inner_h;

    let top_handle = theme::compute_vscroll_handle_rect(track, inner_h, content_h, 0.0);
    assert_eq!(top_handle.top(), track.top());
    assert!(top_handle.bottom() <= track.bottom());
    assert!(top_handle.height() >= theme::SCROLL_HANDLE_MIN_H - 0.01);

    let mid_handle =
        theme::compute_vscroll_handle_rect(track, inner_h, content_h, max_offset * 0.5);
    assert!(mid_handle.top() > track.top());
    assert!(mid_handle.bottom() < track.bottom());

    let bot_handle = theme::compute_vscroll_handle_rect(track, inner_h, content_h, max_offset);
    assert!((bot_handle.bottom() - track.bottom()).abs() <= 0.01);
    assert!(bot_handle.top() >= track.top());
    assert!(bot_handle.height() >= theme::SCROLL_HANDLE_MIN_H - 0.01);

    let ctx = egui::Context::default();
    crate::ui::apply_editor_visuals(&ctx);
    assert!(!ctx.style().spacing.scroll.floating);
}

#[test]
fn view_mode_shows_restore_toast_and_hover_pill() {
    let (_tmp, repo, session) = setup_test_session("view_mode_overlay");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let toast = crate::ui::editor::StatusToast {
        message: "HUD 숨김 · Tab 또는 Esc로 복귀",
        is_warning: false,
    };
    let mut toast_shapes = Vec::new();
    let mut toast_cmds = Vec::new();
    for pass in 0..2 {
        (toast_shapes, toast_cmds) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: Vec::new(),
                frame_index: 1 + pass,
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: Some(toast),
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    assert!(toast_cmds.is_empty());
    assert!(
        collect_rendered_texts(&toast_shapes)
            .iter()
            .any(|(t, _, _)| t.contains("HUD 숨김"))
    );

    let corner = Pos2::new(screen.right() - 40.0, screen.top() + 20.0);
    let mut hover_shapes = Vec::new();
    for pass in 0..2 {
        (hover_shapes, _) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: vec![egui::Event::PointerMoved(corner)],
                frame_index: 2 + pass,
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    let click_pos = collect_rendered_texts(&hover_shapes)
        .into_iter()
        .find(|(t, _, _)| t == "HUD 표시")
        .expect("hovering corner reveals Show HUD pill")
        .1
        .center();
    let (_, restore_cmds) = run_workspace_test_frame(
        &egui_ctx,
        WorkspaceTestFrame {
            screen,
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
            frame_index: 4,
            mode: WorkspaceMode::View,
            tool: EditTool::Select,
            coord_space: CoordSpace::World,
            status_toast: None,
            session: &session,
            repo: &repo,
            catalog_state: &catalog_state,
        },
        &mut atlas,
        &mut ui_state,
    );
    assert!(
        restore_cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::Workspace(WorkspaceCmd::SetWorkspaceMode(WorkspaceMode::Edit))
        )),
        "clicking Show HUD must emit SetWorkspaceMode(Edit): {restore_cmds:?}"
    );
}

#[test]
fn top_bar_shows_rotate_and_axis_labels_and_single_stepper_stays_world() {
    let (_tmp, repo, mut session) = setup_test_session("top_bar_and_stepper");
    let (id1, _) = session
        .spawn_object(
            1,
            1001,
            Transform3D {
                pos: [0.0, 0.0, 0.0],
                rotation_rad: std::f32::consts::FRAC_PI_4,
            },
            100,
        )
        .unwrap();
    session.select(&[id1], SelectionMode::Replace, true);

    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let mut edit_shapes = Vec::new();
    for pass in 0..2 {
        (edit_shapes, _) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: vec![egui::Event::PointerMoved(Pos2::new(10.0, 400.0))],
                frame_index: 1 + pass,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Rotate,
                coord_space: CoordSpace::Local,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
    }
    let edit_texts = collect_rendered_texts(&edit_shapes);
    assert!(edit_texts.iter().any(|(t, _, _)| t == "회전 기즈모"));
    assert!(edit_texts.iter().any(|(t, _, _)| t == "가구 축"));
    let axis_rect = |axis: &str| {
        edit_texts
            .iter()
            .find(|(t, rect, _)| t == axis && rect.left() > screen.width() * 0.7)
            .unwrap_or_else(|| panic!("inspector {axis} axis label"))
            .1
    };
    let rx = axis_rect("X");
    let ry = axis_rect("Y");
    let rz = axis_rect("Z");
    assert!(
        (ry.center().y - rx.center().y).abs() < 4.0 && (rz.center().y - rx.center().y).abs() < 4.0,
        "X/Y/Z axis cells should share one compact row: X={rx:?}, Y={ry:?}, Z={rz:?}"
    );
    assert!(
        !edit_texts
            .iter()
            .any(|(t, rect, _)| t == "+" && rect.left() > screen.width() * 0.7),
        "single-object X/Y/Z move +/- stepper buttons should be removed"
    );

    let rot_rect = edit_texts
        .iter()
        .find(|(t, rect, _)| t.contains("45.0") && rect.left() > screen.width() * 0.7)
        .expect("single-object rotation yaw readout")
        .1;
    let mut emitted_rotate = false;
    for step_idx in 1..20 {
        let rot_plus_pos = Pos2::new(
            rot_rect.right() + (step_idx as f32) * 8.0,
            rot_rect.center().y,
        );
        if rot_plus_pos.x >= screen.right() - 6.0 {
            break;
        }
        let (_, rot_cmds) = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: click_events_at(rot_plus_pos),
                frame_index: 2 + step_idx,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Rotate,
                coord_space: CoordSpace::Local,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            &mut ui_state,
        );
        if rot_cmds.iter().any(|c| {
            matches!(
                c,
                EditorUiCommand::Transform(TransformCmd::RotateSelected {
                    pivot: mirage_housing::editor::transforms::RotationPivot::IndividualOrigins,
                    ..
                })
            )
        }) {
            emitted_rotate = true;
            break;
        }
    }
    assert!(
        emitted_rotate,
        "single-object rotation + stepper must emit RotateSelected with IndividualOrigins pivot"
    );
}

#[test]
fn quick_no_assets_status_toast_uses_horizontal_width_and_wraps_only_at_max_cap() {
    let (_tmp, repo, session) = setup_test_session("status_toast_width");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let mut run_toast = |message: &str, is_warning: bool, start_frame: u64| {
        let mut shapes = Vec::new();
        for pass in 0..2 {
            (shapes, _) = run_workspace_test_frame(
                &egui_ctx,
                WorkspaceTestFrame {
                    screen,
                    events: Vec::new(),
                    frame_index: start_frame + pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Select,
                    coord_space: CoordSpace::World,
                    status_toast: Some(crate::ui::editor::StatusToast {
                        message,
                        is_warning,
                    }),
                    session: &session,
                    repo: &repo,
                    catalog_state: &catalog_state,
                },
                &mut atlas,
                &mut ui_state,
            );
        }
        shapes
    };

    // Short toast first so any stale egui Area width cache is exercised.
    run_toast("저장됨", false, 1);

    let msg = "열림: Foundation Test Large (리테일 배치 위반 3개)";
    let shapes = run_toast(msg, true, 3);
    let (_, rect, _) = collect_rendered_texts(&shapes)
        .into_iter()
        .find(|(t, _, _)| t.contains("Foundation Test Large"))
        .expect("warning toast text must render");
    assert!(
        rect.width() > 220.0,
        "toast must lay out horizontally instead of wrapping narrowly: {rect:?}"
    );
    assert!(
        rect.height() < 40.0,
        "medium toast should stay single-line on 1440px viewport: {rect:?}"
    );
    assert!(rect.left() >= screen.left() && rect.right() <= screen.right());

    let long_msg = "이것은 아주 긴 상태 알림 메시지 테스트입니다. 가로 최대 폭 620픽셀을 초과할 때만 자연스럽게 여러 줄로 줄바꿈되어야 하며 화면 밖으로 벗어나지 않아야 합니다. Repeating words to exceed the 620px cap reliably across fonts.";
    let long_shapes = run_toast(long_msg, false, 5);
    let (_, long_rect, _) = collect_rendered_texts(&long_shapes)
        .into_iter()
        .find(|(t, _, _)| t.contains("이것은 아주 긴 상태 알림"))
        .expect("long toast text must render");
    assert!(
        long_rect.width() <= 620.0,
        "long toast must respect max width cap: {long_rect:?}"
    );
    assert!(
        long_rect.height() > 24.0,
        "long toast must wrap vertically once exceeding max width: {long_rect:?}"
    );
    assert!(long_rect.left() >= screen.left() && long_rect.right() <= screen.right());
}
