use super::*;

fn run_gizmo_bar_and_ghost_snap_toggle_for_lang(
    lang: UiLanguage,
    session: &EditorSession,
    repo: &PresetRepository,
    sample_designs: &[DesignSummary],
    atlas: &mut IconAtlasCache,
    fonts: &egui::FontDefinitions,
) {
    let catalog_state = CatalogLoadState::Idle;
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let snap = SnapSettings {
        grid_step: Some(0.25),
        angle_step_deg: Some(15.0),
        free_float: false,
    };
    let active_ghost = Some(GhostState {
        yaw_rad: 0.0,
        elev_y: 0.0,
        surface_snap: true,
    });
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts.clone());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = lang;

    let mut last_shapes = Vec::new();
    for frame in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: sample_designs,
                    placement_hint: Some(crate::ui::editor::PlacementHint::Design {
                        id: "cozy-loft",
                        name: "Cozy Loft Fireplace",
                        count: 6,
                    }),
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: frame,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap,
                    active_ghost,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let _ = draw_editor_workspace(egui_ctx, &mut ui_state, &mut data, |_| {}, None);
            },
        );
        last_shapes = out.shapes;
    }
    let texts = collect_rendered_texts(&last_shapes);
    let gizmo_word = expect_ui_text(lang, "기즈모", "Gizmo", "ギズモ");
    let snap_word = expect_ui_text(lang, "표면스냅", "Surface Snap", "表面スナップ");
    assert!(
        texts.iter().any(|(t, _, _)| t == gizmo_word),
        "{lang:?}: missing '{gizmo_word}' in {:?}",
        texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
    );
    assert!(
        !texts
            .iter()
            .any(|(t, _, _)| t == "1 선택" || t == "2 이동" || t == "3 회전")
    );
    assert!(
        texts
            .iter()
            .any(|(t, _, _)| t.contains("Cozy Loft Fireplace") && t.contains('6'))
    );
    let snap_hits: Vec<Rect> = texts
        .iter()
        .filter(|(t, _, _)| t == snap_word)
        .map(|(_, r, _)| *r)
        .collect();
    assert_eq!(snap_hits.len(), 1);
    assert!(snap_hits[0].top() > screen.height() * 0.5);
    let click_pos = snap_hits[0].center();
    let mut emitted = Vec::new();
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
                session,
                repo,
                designs: sample_designs,
                placement_hint: Some(crate::ui::editor::PlacementHint::Design {
                    id: "cozy-loft",
                    name: "Cozy Loft Fireplace",
                    count: 6,
                }),
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 3,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Move,
                coord_space: CoordSpace::World,
                snap,
                active_ghost,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            emitted =
                draw_editor_workspace(egui_ctx, &mut ui_state, &mut data, |_| {}, None).commands;
        },
    );
    assert!(
        emitted.contains(&EditorUiCommand::Workspace(WorkspaceCmd::SetSnapSettings(
            SnapSettings {
                grid_step: Some(0.25),
                angle_step_deg: Some(15.0),
                free_float: true,
            }
        )))
    );
}

#[test]
fn simplified_gizmo_bar_and_ghost_snap_toggle() {
    let (_tmp, repo, session) = setup_test_session("gizmo_ghost_bar");
    let sample_designs = sample_design_summaries();
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();
    for lang in UiLanguage::ALL {
        run_gizmo_bar_and_ghost_snap_toggle_for_lang(
            lang,
            &session,
            &repo,
            &sample_designs,
            &mut atlas,
            &fonts,
        );
    }
}

fn sample_all_validation_issues(partner_id: ObjectId) -> Vec<ValidationIssue> {
    vec![
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::InvalidTransform,
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::WrongScope {
                expected: ZoneScope::Interior,
                actual: ZoneScope::Exterior,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::OutOfBounds {
                pos: [50.0, 0.0, 0.0],
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::PileLimitOverlap {
                other_id: partner_id,
                other_catalog_id: 10,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::TotalSlotLimitExceeded {
                used: 405,
                limit: 400,
            },
        },
        ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::SpecialCategoryCapExceeded {
                kind: SpecialCapKind::Aquarium,
                used: 11,
                limit: 10,
            },
        },
    ]
}

#[test]
fn validation_outliner_filter_and_localized_issue_texts() {
    let (_tmp, _repo, mut session) = setup_test_session("validation_filter_texts");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [1.0, 0.2, 0.5],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    let (id3, _) = session
        .spawn_object(
            30,
            1030,
            Transform3D {
                pos: [99.0, 0.0, 0.0],
                rotation_rad: 0.0,
            },
            102,
        )
        .expect("spawn 3");

    let gid = GroupId(std::num::NonZeroU64::new(1).expect("non-zero"));
    session.document.interior.furniture[1].group_id = Some(gid);
    let groups = [ObjectGroup {
        id: gid,
        parent_id: None,
        name: "Collapsed Group".to_owned(),
        color_rgb: None,
        collapsed: true,
        hidden: false,
        locked: false,
    }];

    let mut report = ValidationReport::default();
    let mut err_val_2 = ObjectValidation::default();
    err_val_2.push(
        ValidationSeverity::Error,
        ValidationIssueKind::PileLimitOverlap {
            other_id: id1,
            other_catalog_id: 10,
        },
    );
    report.per_object.insert(id2, err_val_2);
    let mut err_val = ObjectValidation::default();
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::OutOfBounds {
            pos: [99.0, 0.0, 0.0],
        },
    );
    report.per_object.insert(id3, err_val);
    report.error_object_count = 2;
    report.total_errors = 2;

    let outliner = OutlinerDrawerState {
        filter: OutlinerFilter::Issues,
        ..OutlinerDrawerState::default()
    };
    let objects = &session.document.interior.furniture;
    let rows = build_outliner_rows(
        &outliner,
        objects,
        &groups,
        ZoneScope::Interior,
        None,
        Some(&report),
    );
    let obj_ids: Vec<ObjectId> = rows
        .iter()
        .filter_map(|r| match r {
            OutlinerRow::Object { obj_idx, .. } => Some(objects[*obj_idx].id),
            OutlinerRow::Group { .. } => None,
        })
        .collect();
    assert_eq!(
        obj_ids,
        vec![id2, id3],
        "Issues filter must surface retail error items (including inside collapsed groups) and exclude ok item {id1:?}"
    );

    let all_issues = sample_all_validation_issues(id1);
    for lang in UiLanguage::ALL {
        for issue in &all_issues {
            let text =
                format_validation_issue(issue, lang, None, ZoneScope::Interior, &session.document);
            assert!(
                !text.trim().is_empty(),
                "{lang:?}: empty text for {issue:?}"
            );
        }
        let tip = format_object_issues_tooltip(
            &all_issues,
            lang,
            None,
            ZoneScope::Interior,
            &session.document,
        );
        assert!(tip.contains('✕'));
        let summary = format_report_summary_tooltip(
            &report,
            true,
            lang,
            None,
            ZoneScope::Interior,
            &session.document,
        );
        assert!(!summary.is_empty());
    }
}

fn check_validation_hud_case(
    case: &MatrixCase,
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    report: &ValidationReport,
    atlas: &mut IconAtlasCache,
) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(case.res_w, case.res_h));
    let catalog_state = CatalogLoadState::Idle;

    let mut hud = FloatingHudRects::default();
    let mut last_shapes = Vec::new();
    for pass in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, case.font_px);
                let mut data = EditorUiContext {
                    session,
                    repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: pass,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: Some(report),
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                let mut cmds = Vec::new();
                hud = draw_floating_hud_measured(
                    egui_ctx,
                    ui_state,
                    &mut data,
                    &mut cmds,
                    |_| {},
                    None,
                );
            },
        );
        last_shapes = out.shapes;
    }
    let tag = format!(
        "val-hud {:.0}x{:.0}@{:.0}px {:?}",
        case.res_w, case.res_h, case.font_px, case.lang
    );
    assert_floating_hud_disjoint(&hud, screen, BottomDockTab::Catalog, &tag);
    check_clipped_shapes_for_overflow(&last_shapes, screen, &tag);

    let texts = collect_rendered_texts(&last_shapes);
    let alert_title = match case.lang {
        UiLanguage::Ko => "배치 규칙 위반",
        UiLanguage::En | UiLanguage::External(_) => "Placement Rule Violation",
        UiLanguage::Ja => "配置ルール違反",
    };
    assert!(
        texts.iter().any(|(t, _, _)| t.contains(alert_title)),
        "{tag}: missing inspector validation alert title '{alert_title}'"
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "1" || t == "✕1"),
        "{tag}: missing footer validation badge count '1'"
    );
}

fn check_validation_options_case(
    case: &MatrixCase,
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    session: &EditorSession,
    repo: &PresetRepository,
    report: &ValidationReport,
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
    ui_state.modals.options_tab = OptionsTab::Interface;
    let opt_out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, case.font_px);
            let data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: 3,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: Some(report),
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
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
            draw_options_modal(egui_ctx, ui_state, &data, &mut opt_args);
        },
    );
    let opt_tag = format!(
        "val-opt {:.0}x{:.0}@{:.0}px {:?}",
        case.res_w, case.res_h, case.font_px, case.lang
    );
    check_clipped_shapes_for_overflow(&opt_out.shapes, screen, &opt_tag);
}

#[test]
fn validation_hud_inspector_outliner_and_options_zero_clip_matrix() {
    let (_tmp, repo, mut session) = setup_test_session("validation_ui_matrix");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [99.0, 0.2, 0.0],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    session.select(&[id2], SelectionMode::Replace, true);

    let mut report = ValidationReport::default();
    let mut err_val = ObjectValidation::default();
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::OutOfBounds {
            pos: [99.0, 0.2, 0.0],
        },
    );
    err_val.push(
        ValidationSeverity::Error,
        ValidationIssueKind::PileLimitOverlap {
            other_id: id1,
            other_catalog_id: 10,
        },
    );
    report.per_object.insert(id2, err_val);
    report.error_object_count = 1;
    report.total_errors = 2;

    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for (res_w, res_h) in [(1280.0f32, 720.0f32), (1707.0, 960.0), (1920.0, 1080.0)] {
        for font_px in [14.0f32, 20.0] {
            for lang in UiLanguage::ALL {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.prefs.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                ui_state.outliner.filter = OutlinerFilter::Issues;
                ui_state.dock.right_dock_open = true;
                ui_state.dock.right_tab = RightDockTab::Scene;
                let case = MatrixCase {
                    res_w,
                    res_h,
                    font_px,
                    lang,
                };
                check_validation_hud_case(
                    &case,
                    &ctx,
                    &mut ui_state,
                    &session,
                    &repo,
                    &report,
                    &mut atlas,
                );
                check_validation_options_case(
                    &case,
                    &ctx,
                    &mut ui_state,
                    &session,
                    &repo,
                    &report,
                    &mut atlas,
                );
            }
        }
    }
}

#[test]
fn global_slot_limit_only_hides_per_object_blame_and_keeps_summary_badge() {
    let (_tmp, repo, mut session) = setup_test_session("global_slot_limit_ui");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    session.select(&[id1], SelectionMode::Replace, true);

    let report = ValidationReport {
        per_object: Default::default(),
        global_issues: vec![ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: ValidationIssueKind::TotalSlotLimitExceeded {
                used: 151,
                limit: 150,
            },
        }],
        error_object_count: 0,
        total_errors: 1,
    };

    let outliner = OutlinerDrawerState {
        filter: OutlinerFilter::Issues,
        ..OutlinerDrawerState::default()
    };
    let rows = build_outliner_rows(
        &outliner,
        &session.document.interior.furniture,
        &[],
        ZoneScope::Interior,
        None,
        Some(&report),
    );
    assert!(
        rows.is_empty(),
        "Global slot limit alone must not mark any single item under OutlinerFilter::Issues"
    );

    let tip = format_report_summary_tooltip(
        &report,
        true,
        UiLanguage::Ko,
        None,
        ZoneScope::Interior,
        &session.document,
    );
    assert!(tip.contains("151") && tip.contains("150"));

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.right_dock_open = true;
    ui_state.dock.right_tab = RightDockTab::Scene;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut last_shapes = Vec::new();
    for pass in 1..=2u64 {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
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
        last_shapes = out.shapes;
    }
    let texts = collect_rendered_texts(&last_shapes);
    assert!(
        !texts.iter().any(|(t, _, _)| t.contains("배치 규칙 위반")),
        "Inspector must not show per-item Placement Rule Violation card for global slot overflow"
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "1" || t == "✕1"),
        "Footer validation badge must still report global slot overflow count '1'"
    );
}
