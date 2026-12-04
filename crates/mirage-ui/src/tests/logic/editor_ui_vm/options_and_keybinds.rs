use super::*;

fn collect_filled_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(Rect, Color32)> {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, out);
                }
            }
            egui::epaint::Shape::Rect(rect_shape) if rect_shape.fill != Color32::TRANSPARENT => {
                out.push((rect_shape.rect, rect_shape.fill));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, &mut out);
    }
    out
}

fn collect_path_bounds(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, out);
                }
            }
            egui::epaint::Shape::Path(path) if !path.points.is_empty() => {
                out.push(path.visual_bounding_rect());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, &mut out);
    }
    out
}

fn render_options_modal_shapes(
    egui_ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    screen: Rect,
    events: Vec<egui::Event>,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) -> Vec<egui::epaint::ClippedShape> {
    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut last_shapes = Vec::new();
    let mut pending_events = events;

    ui_state.modals.options_modal_open = true;
    for pass in 0..2u64 {
        let out = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: std::mem::take(&mut pending_events),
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
                    frame_index: 1 + pass,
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
                        width: screen.width() as u32,
                        height: screen.height() as u32,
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
        last_shapes = out.shapes;
    }
    last_shapes
}

#[derive(Debug)]
struct KeybindGeometryMetrics {
    header_to_first_row_gap: Option<f32>,
    camera_step_01: f32,
    camera_step_12: f32,
    max_label_keycap_dy: f32,
    max_zebra_label_dy: f32,
    max_reset_icon_dy: f32,
    checked_rows: usize,
    checked_zebra_actions: Vec<crate::keybinds::ShortcutAction>,
    checked_reset_icons: usize,
}

struct KeybindRenderShapes<'a> {
    texts: &'a [(String, Rect, Rect)],
    rects: &'a [(Rect, Color32)],
    paths: &'a [Rect],
}

fn assert_keybind_zebra_bg(
    rects: &[(Rect, Color32)],
    label_rect: Rect,
    keycap_text_rect: Rect,
    keycap_box: Rect,
    label_text: &str,
    tag: &str,
) -> f32 {
    let zebra_fill = crate::ui::editor::theme::GLASS_SECTION_BG.gamma_multiply(0.7);
    let zebra_bg = rects
        .iter()
        .filter(|(r, fill)| {
            *fill == zebra_fill
                && r.width() >= 250.0
                && r.left() <= label_rect.left()
                && r.right() >= keycap_box.right()
        })
        .map(|(r, _)| *r)
        .min_by(|a, b| {
            let da = (a.center().y - label_rect.center().y).abs();
            let db = (b.center().y - label_rect.center().y).abs();
            da.total_cmp(&db)
        })
        .unwrap_or_else(|| panic!("{tag}: missing zebra background rect for {label_text:?}"));

    let z_label_dy = (zebra_bg.center().y - label_rect.center().y).abs();
    let z_keycap_dy = (zebra_bg.center().y - keycap_text_rect.center().y).abs();
    assert!(
        z_label_dy <= 2.0 && z_keycap_dy <= 2.0,
        "{tag} [{label_text}]: zebra bg cy={:.2} vs label cy={:.2} (dy={z_label_dy:.2}) / keycap cy={:.2} (dy={z_keycap_dy:.2})",
        zebra_bg.center().y,
        label_rect.center().y,
        keycap_text_rect.center().y
    );
    assert!(
        zebra_bg.top() <= label_rect.top() + 0.5 && label_rect.bottom() <= zebra_bg.bottom() + 0.5,
        "{tag} [{label_text}]: label {label_rect:?} extends outside zebra bg {zebra_bg:?}"
    );
    assert!(
        zebra_bg.top() <= keycap_box.top() + 0.5 && keycap_box.bottom() <= zebra_bg.bottom() + 0.5,
        "{tag} [{label_text}]: keycap box {keycap_box:?} extends outside zebra bg {zebra_bg:?}"
    );
    z_label_dy.max(z_keycap_dy)
}

fn assert_keybind_reset_icon(
    paths: &[Rect],
    label_rect: Rect,
    keycap_box: Rect,
    label_text: &str,
    tag: &str,
) -> f32 {
    let mut icon_bounds: Option<Rect> = None;
    let mut path_count = 0usize;
    for &pr in paths {
        let c = pr.center();
        if c.x >= keycap_box.left() - 36.0
            && c.x <= keycap_box.left()
            && (c.y - label_rect.center().y).abs() <= 18.0
        {
            path_count += 1;
            icon_bounds = Some(match icon_bounds {
                Some(acc) => acc.union(pr),
                None => pr,
            });
        }
    }
    let icon_rect = icon_bounds.unwrap_or_else(|| {
        panic!("{tag} [{label_text}]: missing Undo reset icon for modified keybind")
    });
    assert!(
        path_count >= 2,
        "{tag} [{label_text}]: expected Undo icon paths >= 2, got {path_count}"
    );
    let dy = (icon_rect.center().y - label_rect.center().y).abs();
    assert!(
        dy <= 1.5,
        "{tag} [{label_text}]: reset icon cy={:.2} vs label cy={:.2} (delta={dy:.2} > 1.5)",
        icon_rect.center().y,
        label_rect.center().y
    );
    dy
}

fn assert_keybind_row_geometry(
    action: crate::keybinds::ShortcutAction,
    idx_in_group: usize,
    ui_state: &EditorUiState,
    rendered: &KeybindRenderShapes<'_>,
    tag: &str,
) -> (Rect, Rect, f32, Option<f32>, Option<f32>) {
    let label_text = action.label(ui_state.prefs.ui_lang);
    let key_text = ui_state
        .prefs
        .keybinds
        .combo(action)
        .map_or_else(|| "-".to_owned(), |c| c.display_label());
    let keycap_fill = crate::ui::editor::theme::GLASS_FILL_SUBTLE;

    let (_, label_rect, label_clip) = *rendered
        .texts
        .iter()
        .find(|(t, _, _)| t == label_text)
        .unwrap_or_else(|| panic!("{tag}: missing keybind label {label_text:?}"));

    let keycap_boxes: Vec<Rect> = rendered
        .rects
        .iter()
        .filter(|(r, fill)| *fill == keycap_fill && r.width() >= 86.0 && r.height() >= 18.0)
        .map(|(r, _)| *r)
        .collect();

    let (keycap_text_rect, keycap_box) = rendered
        .texts
        .iter()
        .filter(|(t, r, _)| t == &key_text && r.left() >= label_rect.right() - 1.0)
        .filter_map(|(_, r, _)| {
            keycap_boxes
                .iter()
                .copied()
                .find(|box_r| box_r.contains(r.center()))
                .map(|box_r| (*r, box_r))
        })
        .min_by(|(a, _), (b, _)| {
            let da = (a.center().y - label_rect.center().y).abs();
            let db = (b.center().y - label_rect.center().y).abs();
            da.total_cmp(&db)
        })
        .unwrap_or_else(|| panic!("{tag}: missing keycap {key_text:?} for action {label_text:?}"));

    let label_keycap_dy = (label_rect.center().y - keycap_text_rect.center().y).abs();
    assert!(
        label_keycap_dy <= 1.5,
        "{tag} [{label_text}]: label cy={:.2} vs keycap text cy={:.2} (delta={label_keycap_dy:.2} > 1.5)",
        label_rect.center().y,
        keycap_text_rect.center().y
    );
    let box_dy = (label_rect.center().y - keycap_box.center().y).abs();
    assert!(
        box_dy <= 1.5,
        "{tag} [{label_text}]: label cy={:.2} vs keycap box cy={:.2} (delta={box_dy:.2} > 1.5)",
        label_rect.center().y,
        keycap_box.center().y
    );

    // `egui::Frame` only paints its background rect when the row intersects the scroll viewport.
    let row_visible = label_clip.intersects(label_rect) && label_clip.intersects(keycap_box);
    let zebra_dy = (idx_in_group % 2 == 1 && row_visible).then(|| {
        assert_keybind_zebra_bg(
            rendered.rects,
            label_rect,
            keycap_text_rect,
            keycap_box,
            label_text,
            tag,
        )
    });
    let reset_dy =
        (ui_state.prefs.keybinds.combo(action) != Some(action.default_combo())).then(|| {
            assert_keybind_reset_icon(rendered.paths, label_rect, keycap_box, label_text, tag)
        });

    (
        label_rect,
        keycap_box,
        label_keycap_dy.max(box_dy),
        zebra_dy,
        reset_dy,
    )
}

fn assert_keybind_tab_geometry(
    shapes: &[egui::epaint::ClippedShape],
    ui_state: &EditorUiState,
    tag: &str,
) -> KeybindGeometryMetrics {
    use crate::keybinds::{ShortcutAction, ShortcutGroup};

    let lang = ui_state.prefs.ui_lang;
    let texts = collect_rendered_texts(shapes);
    let rects = collect_filled_rects(shapes);
    let paths = collect_path_bounds(shapes);

    let cam_header_text = ShortcutGroup::Camera.label(lang);
    let cam_header = texts
        .iter()
        .find(|(t, _, _)| t == cam_header_text)
        .map(|(_, r, _)| *r);

    let mut header_to_first_row_gap = None;
    let mut camera_step_01 = 0.0f32;
    let mut camera_step_12 = 0.0f32;
    let mut max_label_keycap_dy = 0.0f32;
    let mut max_zebra_label_dy = 0.0f32;
    let mut max_reset_icon_dy = 0.0f32;
    let mut checked_rows = 0usize;
    let mut checked_zebra_actions = Vec::new();
    let mut checked_reset_icons = 0usize;

    let rendered = KeybindRenderShapes {
        texts: &texts,
        rects: &rects,
        paths: &paths,
    };
    for group in ShortcutGroup::ALL {
        let group_actions: Vec<ShortcutAction> = ShortcutAction::ALL
            .into_iter()
            .filter(|a| a.group() == group)
            .collect();
        let mut row_rects: Vec<(Rect, Rect)> = Vec::with_capacity(group_actions.len());
        for (idx, &action) in group_actions.iter().enumerate() {
            let (lbl_r, box_r, lk_dy, z_dy, rst_dy) =
                assert_keybind_row_geometry(action, idx, ui_state, &rendered, tag);
            checked_rows += 1;
            max_label_keycap_dy = max_label_keycap_dy.max(lk_dy);
            if let Some(dy) = z_dy {
                checked_zebra_actions.push(action);
                max_zebra_label_dy = max_zebra_label_dy.max(dy);
            }
            if let Some(dy) = rst_dy {
                checked_reset_icons += 1;
                max_reset_icon_dy = max_reset_icon_dy.max(dy);
            }
            row_rects.push((lbl_r, box_r));
        }

        if group == ShortcutGroup::Camera {
            if let Some(header_rect) = cam_header {
                let first_top = row_rects[0].0.top().min(row_rects[0].1.top());
                let gap = first_top - header_rect.bottom();
                assert!(
                    (0.0..24.0).contains(&gap),
                    "{tag}: camera header bottom={:.2} to first row top={:.2} gap={gap:.2} must be in [0, 24)",
                    header_rect.bottom(),
                    first_top
                );
                header_to_first_row_gap = Some(gap);
            }
            camera_step_01 = row_rects[1].0.center().y - row_rects[0].0.center().y;
            camera_step_12 = row_rects[2].0.center().y - row_rects[1].0.center().y;
            assert!(
                (camera_step_01 - camera_step_12).abs() <= 2.0,
                "{tag}: camera row steps must be uniform (step01={camera_step_01:.2}, step12={camera_step_12:.2})"
            );
        }

        let mut prev_single_step: Option<f32> = None;
        for pair in row_rects.windows(2) {
            let step = pair[1].0.center().y - pair[0].0.center().y;
            assert!(
                step > 18.0 && step <= 48.0,
                "{tag} ({group:?}): row center step={step:.2} must be in (18, 48]"
            );
            if (pair[0].0.height() - pair[1].0.height()).abs() <= 1.0 && pair[0].0.height() <= 24.0
            {
                if let Some(prev) = prev_single_step {
                    assert!(
                        (step - prev).abs() <= 2.0,
                        "{tag} ({group:?}): non-uniform row steps {prev:.2} vs {step:.2}"
                    );
                }
                prev_single_step = Some(step);
            } else {
                prev_single_step = None;
            }
        }
    }

    KeybindGeometryMetrics {
        header_to_first_row_gap,
        camera_step_01,
        camera_step_12,
        max_label_keycap_dy,
        max_zebra_label_dy,
        max_reset_icon_dy,
        checked_rows,
        checked_zebra_actions,
        checked_reset_icons,
    }
}

fn assert_interface_tab_client_copy(
    fonts: &egui::FontDefinitions,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) {
    let expected_copy = [
        (
            UiLanguage::Ko,
            "클라이언트 차이에 따라 누락된 가구 등은 플레이스홀더로 표시됩니다.",
        ),
        (
            UiLanguage::En,
            "Furnishings missing due to client differences are displayed as placeholders.",
        ),
        (
            UiLanguage::Ja,
            "クライアントの違いにより存在しない調度品などはプレースホルダーとして表示されます。",
        ),
    ];
    let modal_screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    for (lang, expected_notice) in expected_copy {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts.clone());
        let mut ui_state = EditorUiState::new();
        ui_state.prefs.ui_lang = lang;
        ui_state.modals.options_tab = OptionsTab::Interface;

        let shapes = render_options_modal_shapes(
            &ctx,
            &mut ui_state,
            modal_screen,
            Vec::new(),
            session,
            repo,
            atlas,
        );
        let texts = collect_rendered_texts(&shapes);
        assert!(
            texts
                .iter()
                .all(|(t, _, _)| !t.contains("7.x") && !t.contains("7.58")),
            "Interface tab ({lang:?}) must not render '7.x' or '7.58' version copy: {:?}",
            texts
                .iter()
                .filter(|(t, _, _)| t.contains("7.x") || t.contains("7.58"))
                .map(|(t, _, _)| t.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            texts.iter().any(|(t, _, _)| t == expected_notice),
            "Interface tab ({lang:?}) missing expected placeholder copy {expected_notice:?}"
        );
    }
}

struct KeybindLayoutCase {
    size: Vec2,
    font_px: f32,
    lang: UiLanguage,
    modified: bool,
}

fn assert_keybind_layout_scroll_case(
    case: &KeybindLayoutCase,
    expected_zebra_actions: &std::collections::BTreeSet<crate::keybinds::ShortcutAction>,
    fonts: &egui::FontDefinitions,
    session: &EditorSession,
    repo: &PresetRepository,
    atlas: &mut IconAtlasCache,
) {
    use std::collections::BTreeSet;

    use crate::keybinds::{KeyCombo, ShortcutAction};

    let screen = Rect::from_min_size(Pos2::ZERO, case.size);
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts.clone());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = case.lang;
    ui_state.set_font_size_px(case.font_px);
    ui_state.modals.options_tab = OptionsTab::CameraControls;
    if case.modified {
        ui_state.prefs.keybinds.bindings.insert(
            ShortcutAction::CameraForward,
            Some(KeyCombo::bare(b'I' as u16)),
        );
        ui_state.prefs.keybinds.bindings.insert(
            ShortcutAction::SavePresetAs,
            Some(KeyCombo::ctrl_shift(b'K' as u16)),
        );
    }

    let tag = format!(
        "keybind-layout {:.0}x{:.0}@{:.0}px {:?} modified={}",
        case.size.x, case.size.y, case.font_px, case.lang, case.modified
    );
    let scroll_hover = Pos2::new(screen.center().x + 80.0, screen.center().y);
    let mut verified_zebras = BTreeSet::new();
    let mut peak_lk_dy = 0.0f32;
    let mut peak_zebra_dy = 0.0f32;
    let mut peak_reset_dy = 0.0f32;
    let mut first_metrics = None;
    let mut measured_header_gap = None;

    for scroll_step in 0..12 {
        let events = if scroll_step == 0 {
            vec![egui::Event::PointerMoved(scroll_hover)]
        } else {
            vec![
                egui::Event::PointerMoved(scroll_hover),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -220.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let shapes =
            render_options_modal_shapes(&ctx, &mut ui_state, screen, events, session, repo, atlas);
        let metrics = assert_keybind_tab_geometry(&shapes, &ui_state, &tag);
        assert_eq!(metrics.checked_rows, ShortcutAction::ALL.len());
        if let Some(gap) = metrics.header_to_first_row_gap {
            assert!(gap < 24.0);
            measured_header_gap.get_or_insert(gap);
        }
        assert!((metrics.camera_step_01 - metrics.camera_step_12).abs() <= 2.0);
        assert!(metrics.max_label_keycap_dy <= 1.5);
        assert!(metrics.max_zebra_label_dy <= 2.0);
        assert!(metrics.max_reset_icon_dy <= 1.5);
        if case.modified {
            assert_eq!(metrics.checked_reset_icons, 2);
        }
        peak_lk_dy = peak_lk_dy.max(metrics.max_label_keycap_dy);
        peak_zebra_dy = peak_zebra_dy.max(metrics.max_zebra_label_dy);
        peak_reset_dy = peak_reset_dy.max(metrics.max_reset_icon_dy);
        verified_zebras.extend(metrics.checked_zebra_actions.iter().copied());
        if first_metrics.is_none() {
            first_metrics = Some(metrics);
        }
    }

    let header_gap = measured_header_gap
        .unwrap_or_else(|| panic!("{tag}: camera header never became visible while scrolling"));
    assert_eq!(
        &verified_zebras, expected_zebra_actions,
        "{tag}: every odd zebra row across all 5 groups must be scrolled into view and verified"
    );
    let first = first_metrics.expect("at least one scroll frame");
    println!(
        "[{tag}] header_gap={header_gap:.2}pt cam_steps=({:.2},{:.2})pt max_label_keycap_dy={peak_lk_dy:.2}pt max_zebra_dy={peak_zebra_dy:.2}pt max_reset_dy={peak_reset_dy:.2}pt zebras={}/{}",
        first.camera_step_01,
        first.camera_step_12,
        verified_zebras.len(),
        expected_zebra_actions.len()
    );
}

#[test]
fn quick_no_assets_options_modal_keybind_alignment_and_client_copy() {
    use std::collections::BTreeSet;

    use crate::keybinds::{ShortcutAction, ShortcutGroup};

    let (_tmp, repo, session) = setup_test_session("options_keybind_and_copy");
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    assert_interface_tab_client_copy(&fonts, &session, &repo, &mut atlas);

    let expected_zebra_actions: BTreeSet<ShortcutAction> = ShortcutGroup::ALL
        .into_iter()
        .flat_map(|g| {
            ShortcutAction::ALL
                .into_iter()
                .filter(move |a| a.group() == g)
                .enumerate()
                .filter_map(|(i, a)| (i % 2 == 1).then_some(a))
        })
        .collect();

    let cases = [
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: false,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(1280.0, 720.0),
            font_px: 14.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(680.0, 760.0),
            font_px: 14.0,
            lang: UiLanguage::En,
            modified: true,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 14.0,
            lang: UiLanguage::Ja,
            modified: false,
        },
        KeybindLayoutCase {
            size: Vec2::new(1920.0, 1080.0),
            font_px: 20.0,
            lang: UiLanguage::Ko,
            modified: true,
        },
    ];
    for case in &cases {
        assert_keybind_layout_scroll_case(
            case,
            &expected_zebra_actions,
            &fonts,
            &session,
            &repo,
            &mut atlas,
        );
    }
}

fn run_options_camera_frame(
    ctx: &egui::Context,
    ui_state: &mut EditorUiState,
    camera: &mut Camera,
    events: Vec<egui::Event>,
    frame_index: u64,
    session: &EditorSession,
    repo: &PresetRepository,
) -> Vec<egui::epaint::ClippedShape> {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let mut options = RenderOptions::default();
    let mut limit_inactive_fps = true;
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |egui_ctx| {
            let data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: &catalog_state,
                icon_atlas: &mut atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index,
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
            crate::ui::apply_editor_visuals(egui_ctx);
            apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
            let mut actions = UiActions::default();
            let mut opt_args = OptionsModalArgs {
                display: OptionsDisplayInfo {
                    width: 1280,
                    height: 720,
                    is_borderless: true,
                    effective_ppp: 1.0,
                },
                camera,
                options: &mut options,
                limit_inactive_fps: &mut limit_inactive_fps,
                limit_idle_fps: &mut limit_idle_fps,
                wheel_mode: &mut wheel_mode,
                locks: SyncUiLocks::default(),
                actions: &mut actions,
            };
            draw_options_modal(egui_ctx, ui_state, &data, &mut opt_args);
        },
    )
    .shapes
}

#[test]
fn quick_no_assets_camera_move_speed_slider_steps_logarithmically() {
    let (_tmp, repo, session) = setup_test_session("options_move_speed_slider");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.modals.options_modal_open = true;
    ui_state.modals.options_tab = OptionsTab::CameraControls;

    let mut camera = Camera {
        move_speed: 6.0,
        ..Camera::default()
    };
    let mut frame_index = 1u64;
    let mut step = |events: Vec<egui::Event>, cam: &mut Camera| {
        let idx = frame_index;
        frame_index += 1;
        run_options_camera_frame(&ctx, &mut ui_state, cam, events, idx, &session, &repo)
    };

    let _ = step(Vec::new(), &mut camera);
    let shapes = step(Vec::new(), &mut camera);
    let texts = collect_rendered_texts(&shapes);
    let label_rect = texts
        .iter()
        .find(|(t, _, _)| t == "Camera Move Speed")
        .expect("Camera Move Speed label visible")
        .1;
    let value_rect = texts
        .iter()
        .find(|(t, r, _)| t == "6.0" && (r.center().y - label_rect.center().y).abs() < 6.0)
        .expect("Camera Move Speed 6.0 readout visible")
        .1;

    let rail_rect = collect_filled_rects(&shapes)
        .into_iter()
        .filter(|(r, _)| {
            r.top() >= label_rect.bottom()
                && r.top() <= label_rect.bottom() + 40.0
                && r.left() >= label_rect.left() - 4.0
                && r.right() <= value_rect.right() + 4.0
                && r.width() >= (value_rect.right() - label_rect.left()) * 0.8
                && r.height() <= 16.0
        })
        .map(|(r, _)| r)
        .next()
        .expect("Camera Move Speed slider rail rect visible");

    let slider_y = rail_rect.center().y;
    let left_x = rail_rect.left() + 1.0;
    let right_x = rail_rect.right() - 1.0;
    let start_pos = Pos2::new(left_x, slider_y);
    let _ = step(vec![egui::Event::PointerMoved(start_pos)], &mut camera);
    let _ = step(
        vec![egui::Event::PointerButton {
            pos: start_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut camera,
    );
    assert_eq!(camera.move_speed, 1.0);

    let mut samples = Vec::new();
    let mut prev = camera.move_speed;
    const SAMPLES: usize = 80;
    for i in 1..=SAMPLES {
        let frac = i as f32 / SAMPLES as f32;
        let x = left_x + (right_x - left_x) * frac;
        let _ = step(
            vec![egui::Event::PointerMoved(Pos2::new(x, slider_y))],
            &mut camera,
        );
        let speed = camera.move_speed;
        assert!(
            (1.0..=40.0).contains(&speed),
            "move_speed out of 1..=40 at step {i}: {speed}"
        );
        assert!(
            ((speed * 10.0) - (speed * 10.0).round()).abs() < 1e-4,
            "move_speed must snap to 0.1 steps at step {i}, got {speed}"
        );
        assert!(
            speed >= prev - 1e-5,
            "move_speed must be non-decreasing during rightward drag: {prev} -> {speed}"
        );
        prev = speed;
        samples.push(speed);
    }
    let _ = step(
        vec![egui::Event::PointerButton {
            pos: Pos2::new(right_x, slider_y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut camera,
    );
    assert_eq!(camera.move_speed, 40.0);
    let mid_speed = samples[SAMPLES / 2 - 1];
    assert!(
        (4.0..=10.0).contains(&mid_speed),
        "logarithmic midpoint should sit near sqrt(40)~6.3, got {mid_speed}"
    );
    let low_count = samples.iter().filter(|&&s| s <= 3.0).count();
    assert!(
        low_count >= 15,
        "logarithmic scale should devote more precision to slow speeds, got only {low_count} samples <= 3.0"
    );
}

#[test]
fn quick_no_assets_options_sidebar_feedback_button_emits_open_feedback_page() {
    use crate::ui::editor::SettingsCmd;

    let (_tmp, repo, session) = setup_test_session("options_sidebar_feedback");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.modals.options_modal_open = true;

    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut camera = Camera::default();
    let mut options = RenderOptions::default();
    let mut limit_inactive_fps = true;
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::default();

    let mut step = |events: Vec<egui::Event>, frame_index: u64| {
        let mut actions = UiActions::default();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                let data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index,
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
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
                let mut opt_args = OptionsModalArgs {
                    display: OptionsDisplayInfo {
                        width: 1280,
                        height: 720,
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
                draw_options_modal(egui_ctx, &mut ui_state, &data, &mut opt_args);
            },
        );
        (out.shapes, actions.editor_commands)
    };

    let _ = step(Vec::new(), 1);
    let (shapes, _) = step(Vec::new(), 2);
    let texts = collect_rendered_texts(&shapes);
    let feedback_rect = texts
        .iter()
        .find(|(t, _, _)| t == "피드백 · 제보")
        .map(|(_, r, _)| *r)
        .expect("sidebar feedback label visible");
    let exit_rect = texts
        .iter()
        .find(|(t, _, _)| t == "앱 종료")
        .map(|(_, r, _)| *r)
        .expect("sidebar exit app label visible");
    assert!(
        feedback_rect.bottom() < exit_rect.top(),
        "feedback button should sit cleanly above Exit App: feedback={feedback_rect:?}, exit={exit_rect:?}"
    );

    let (_, cmds) = step(click_events_at(feedback_rect.center()), 3);
    assert!(
        cmds.contains(&EditorUiCommand::Settings(SettingsCmd::OpenFeedbackPage)),
        "clicking sidebar feedback button must emit SettingsCmd::OpenFeedbackPage: {cmds:?}"
    );
}

#[test]
fn options_interface_shows_missing_font_guide_and_actions_only_when_missing() {
    use crate::ui::UiFontStatus;
    use crate::ui::editor::SettingsCmd;
    use crate::ui::editor::options_modal::{
        OptionsDisplayInfo, OptionsModalArgs, draw_options_modal,
    };

    let (_tmp, repo, session) = setup_test_session("options_missing_font_guide");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.modals.options_modal_open = true;
    ui_state.modals.options_tab = OptionsTab::Interface;
    ui_state.infra.fonts_dir = Some(std::path::PathBuf::from(r"C:\TestFonts"));
    ui_state.infra.font_status = UiFontStatus {
        has_korean_system_font: false,
        has_japanese_system_font: false,
        custom_font_count: 0,
    };

    let mut options = RenderOptions::default();
    let mut camera = Camera::default();
    let mut limit_inactive_fps = true;
    let mut limit_idle_fps = true;
    let mut wheel_mode = WheelMode::FlySpeed;

    let mut step = |events: Vec<egui::Event>, idx: u64, state: &mut EditorUiState| {
        let mut actions = crate::ui::UiActions::default();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                let data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: idx,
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
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, state.prefs.font_size_px);
                let mut opt_args = OptionsModalArgs {
                    display: OptionsDisplayInfo {
                        width: 1440,
                        height: 900,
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
                draw_options_modal(egui_ctx, state, &data, &mut opt_args);
            },
        );
        (out.shapes, actions.editor_commands)
    };

    let _ = step(Vec::new(), 1, &mut ui_state);
    let (shapes, _) = step(Vec::new(), 2, &mut ui_state);
    let texts = collect_rendered_texts(&shapes);
    let open_lbl = UiLanguage::Ko.t("options.language.missing_font_open_folder");
    let download_lbl = UiLanguage::Ko.t("options.language.missing_font_download");
    let open_pos = texts
        .iter()
        .find(|(t, _, _)| t == open_lbl)
        .expect("Open Fonts Folder button visible when KO system font missing")
        .1
        .center();
    let download_pos = texts
        .iter()
        .find(|(t, _, _)| t == download_lbl)
        .expect("Download Noto Font button visible when KO system font missing")
        .1
        .center();

    let (_, cmds) = step(click_events_at(open_pos), 3, &mut ui_state);
    assert!(cmds.contains(&EditorUiCommand::Settings(SettingsCmd::OpenFontsFolder)));
    let (_, cmds) = step(click_events_at(download_pos), 4, &mut ui_state);
    assert!(cmds.contains(&EditorUiCommand::Settings(
        SettingsCmd::OpenFontDownloadPage(UiLanguage::Ko)
    )));

    ui_state.infra.font_status.has_korean_system_font = true;
    let _ = step(Vec::new(), 5, &mut ui_state);
    let (shapes, _) = step(Vec::new(), 6, &mut ui_state);
    let texts_present = collect_rendered_texts(&shapes);
    assert!(
        !texts_present.iter().any(|(t, _, _)| t == open_lbl),
        "font guide must hide once Korean font is available"
    );
}
