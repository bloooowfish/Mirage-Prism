use super::*;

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
            events: right_click_events_at(trigger_center),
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
                .any(|(t, _, _)| t == "염색 안 함" || t == "No Color")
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
        popup_texts.iter().any(|(t, _, _)| t == "염색 안 함")
            && !popup_texts
                .iter()
                .any(|(t, _, _)| t.contains("염색 안 함 (0)")),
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

    // Interior Window/Door rows also use inline square dye swatches (single row, no "염색 안 함" row).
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
            .any(|(t, _, _)| t == "염색 안 함" || t == "No Color")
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
    let (_, int_clear_cmds) = harness_int.run(
        &session,
        right_click_events_at(win_swatch_rect.center()),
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
        "염색 안 함"
    );
    assert_eq!(
        stain_display_name_for(UiLanguage::En, 0, Some(&catalog)),
        "No Color"
    );
    assert_eq!(
        stain_display_name_for(UiLanguage::Ja, 0, Some(&catalog)),
        "染色なし"
    );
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

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut harness = HudCatalogHarness::new(&repo, &catalog);

    let _ = harness.step(&session, &mut ui_state, Vec::new());
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    let insp_rect = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "염색 안 함" && insp_rect.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("inspector dye trigger");

    let _ = harness.step(&session, &mut ui_state, click_events_at(trigger_pos));
    let f2 = harness.step(&session, &mut ui_state, Vec::new());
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
        !f2.texts
            .iter()
            .any(|(t, _, _)| t.contains("염색 안 함 (0)")),
        "reset button should not show (0)"
    );

    let swatch_pos = collect_swatch_centers(&f2.shapes)
        .into_iter()
        .find(|p| p.x < insp_rect.left())
        .expect("stain swatch in left flyout");
    let f3 = harness.step(&session, &mut ui_state, click_events_at(swatch_pos));
    assert_eq!(
        f3.cmds,
        vec![EditorUiCommand::Appearance(AppearanceCmd::DyeSelected {
            stain: 1
        })]
    );
    let f4 = harness.step(&session, &mut ui_state, Vec::new());
    assert!(
        f4.texts.iter().any(|(t, _, _)| t == "염료 검색"),
        "inspector dye flyout must stay open after picking a swatch for comparison"
    );

    let esc_events = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let _ = harness.step(&session, &mut ui_state, esc_events);
    let f6 = harness.step(&session, &mut ui_state, Vec::new());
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

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut harness = HudCatalogHarness::new(&repo, &catalog);

    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    let insp_rect = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "염색 안 함" && insp_rect.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("inspector dye trigger");

    let _ = harness.step(&session, &mut ui_state, click_events_at(trigger_pos));
    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let final_step = harness.step(&session, &mut ui_state, Vec::new());

    let flyout_shapes = collect_flyout_bar_and_swatches(&final_step.shapes, insp_rect.left());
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

#[test]
fn batch_dye_trigger_clears_on_right_click_and_reports_shared_stain() {
    use crate::ui::editor::dye_picker::{draw_batch_stain_swatch_popover, shared_stain};

    assert_eq!(shared_stain([]), None);
    assert_eq!(shared_stain([17, 17, 17]), Some(Some(17)));
    assert_eq!(shared_stain([17, 3]), Some(None));

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut ui_state = EditorUiState::new();
    let dye_env = DyePickerEnv { catalog: None };
    let mut trigger_center = Pos2::new(60.0, 20.0);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let before = ui.cursor().min;
                let _ = draw_batch_stain_swatch_popover(
                    ui,
                    "test_batch_dye",
                    Some(17),
                    &mut ui_state,
                    &dye_env,
                );
                trigger_center = Pos2::new(before.x + 30.0, before.y + 12.0);
            });
        },
    );

    // Right-click on the batch trigger (both shared stain and Mixed) clears to "No Dye" (0).
    for shared in [Some(17), None] {
        let mut picked = None;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: right_click_events_at(trigger_center),
                ..Default::default()
            },
            |egui_ctx| {
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    picked = draw_batch_stain_swatch_popover(
                        ui,
                        "test_batch_dye",
                        shared,
                        &mut ui_state,
                        &dye_env,
                    );
                });
            },
        );
        assert_eq!(
            picked,
            Some(0),
            "right-click with shared={shared:?} must clear to 0"
        );
    }
}

#[test]
fn batch_dye_trigger_tooltip_shows_right_click_clear_and_mixed_label() {
    use crate::ui::editor::dye_picker::{draw_batch_stain_swatch_popover, stain_trigger_tooltip};

    let lang = UiLanguage::En;
    let single_tip = stain_trigger_tooltip(lang, Some(17), "Soot Black", true);
    let clear_zero_tip = stain_trigger_tooltip(lang, Some(0), "No Color", true);
    let mixed_tip = stain_trigger_tooltip(lang, None, lang.t("inspector.batch_dye_mixed"), true);
    assert!(single_tip.contains(lang.t("dye.trigger_hint_clear")));
    assert!(clear_zero_tip.contains(lang.t("dye.trigger_hint_pick")));
    assert!(mixed_tip.contains(lang.t("inspector.batch_dye_mixed")));
    assert!(mixed_tip.contains(lang.t("dye.trigger_hint_clear")));

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = lang;
    let dye_env = DyePickerEnv { catalog: None };
    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let _ = draw_batch_stain_swatch_popover(
                    ui,
                    "test_batch_mixed",
                    None,
                    &mut ui_state,
                    &dye_env,
                );
            });
        },
    );
    let texts = collect_rendered_texts(&out.shapes);
    assert!(
        texts.iter().any(|(t, _, _)| t == "Mixed"),
        "expected Mixed label on trigger button, got {texts:?}"
    );
    assert!(
        !texts.iter().any(|(t, _, _)| t == lang.t("dye.no_dye")),
        "mixed trigger must not display No Dye"
    );
}
