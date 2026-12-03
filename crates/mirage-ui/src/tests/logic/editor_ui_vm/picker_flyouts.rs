use super::*;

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

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut harness = HudCatalogHarness::new(&repo, &catalog);

    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    let insp = f0.rects.inspector_card.expect("inspector visible");
    let trigger_pos = f0
        .texts
        .iter()
        .find(|(t, r, _)| t == "비어 있음" && insp.contains(r.center()))
        .map(|(_, r, _)| r.center())
        .expect("partition wallpaper dropdown");

    let _ = harness.step(&session, &mut ui_state, click_events_at(trigger_pos));
    let f2 = harness.step(&session, &mut ui_state, Vec::new());
    let item_rect = f2
        .texts
        .iter()
        .find(|(t, r, _)| t == "Riviera Interior Wall" && r.right() <= insp.left() + 2.0)
        .map(|(_, r, _)| *r)
        .expect("partition wallpaper option rendered in left flyout");

    let f3 = harness.step(&session, &mut ui_state, click_events_at(item_rect.center()));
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
    let f4 = harness.step(&session, &mut ui_state, Vec::new());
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

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.bottom_dock_open = true;
    ui_state.dock.bottom_tab = BottomDockTab::Fixtures;
    let mut harness = HudCatalogHarness::new(&repo, &catalog);

    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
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

    let _ = harness.step(&session, &mut ui_state, click_events_at(wall_btn_pos));
    let f2 = harness.step(&session, &mut ui_state, Vec::new());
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

    let f3 = harness.step(
        &session,
        &mut ui_state,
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
    let f4 = harness.step(&session, &mut ui_state, Vec::new());
    assert!(
        f4.texts
            .iter()
            .any(|(t, r, _)| t == "Storm Interior Wall" && r.left() >= overlay.right() - 2.0),
        "interior wall flyout should stay open beside panel on pick for live comparison"
    );
}

#[test]
fn bottom_overlay_flyout_ignores_stale_closed_right_panel_and_inspector() {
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

    let (_tmp, repo, mut session) = setup_test_session("stale_hud_rects");
    session.document.shell.active_scope = ZoneScope::Interior;

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    let mut harness = HudCatalogHarness::new(&repo, &catalog);
    harness.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));

    // Step 1: open Atmosphere (`mp_hud_right_panel`) so egui::Memory caches its full-height rect.
    ui_state.dock.right_dock_open = true;
    ui_state.dock.right_tab = RightDockTab::Atmosphere;
    for _ in 0..2 {
        let r = harness.step(&session, &mut ui_state, Vec::new());
        assert!(r.rects.right_panel.is_some());
    }

    // Step 2: return to Scene + pin Inspector so `mp_hud_inspector_card` is cached in Memory.
    ui_state.dock.right_tab = RightDockTab::Scene;
    ui_state.dock.inspector_pinned = true;
    for _ in 0..2 {
        let r = harness.step(&session, &mut ui_state, Vec::new());
        assert!(r.rects.inspector_card.is_some());
    }

    // Step 3: unpin Inspector & close right dock, then open Fixtures -> Interior Wall flyout.
    ui_state.dock.inspector_pinned = false;
    ui_state.dock.right_dock_open = false;
    ui_state.dock.bottom_dock_open = true;
    ui_state.dock.bottom_tab = BottomDockTab::Fixtures;
    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    assert!(
        f0.rects.right_panel.is_none() && f0.rects.inspector_card.is_none(),
        "right panels must be closed before testing stale-memory immunity"
    );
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

    let _ = harness.step(&session, &mut ui_state, click_events_at(wall_btn_pos));
    let f2 = harness.step(&session, &mut ui_state, Vec::new());
    let wall_opt_rect = f2
        .texts
        .iter()
        .find(|(t, _, _)| t == "Storm Interior Wall")
        .map(|(_, r, _)| *r)
        .expect("Storm Interior Wall option");
    assert!(
        wall_opt_rect.left() >= overlay.right() - 2.0,
        "stale closed right panels must not push flyout above bottom overlay: opt={wall_opt_rect:?}, overlay={overlay:?}"
    );
}

#[test]
fn bottom_overlay_above_fallback_avoids_overlapping_outliner() {
    use mirage_housing::editor::document::ExteriorSection;

    let catalog = mock_united_catalog();
    let (_tmp, repo, mut session) = setup_test_session("above_fallback_outliner");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Exterior;
    let ext_fix = catalog.default_exterior_for(HousingDistrict::LavenderBeds, HouseSize::Large);
    session.document.exterior = Some(ExteriorSection {
        fixtures: ext_fix,
        ..ExteriorSection::default()
    });

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.right_dock_open = true;
    ui_state.dock.right_tab = RightDockTab::Scene;
    ui_state.dock.inspector_pinned = true;
    ui_state.dock.bottom_dock_open = true;
    ui_state.dock.bottom_tab = BottomDockTab::Fixtures;

    let mut harness = HudCatalogHarness::new(&repo, &catalog);
    harness.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));

    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    let overlay = f0.rects.bottom_overlay.expect("fixtures overlay visible");
    let outliner = f0.rects.outliner_card.expect("outliner visible");
    let _inspector = f0.rects.inspector_card.expect("inspector visible");

    // Pick the rightmost inline dye swatch inside the bottom overlay (where un-clamped `x`
    // would extend horizontally over `outliner` when forced into the above-panel fallback).
    let door_btn = f0
        .texts
        .iter()
        .find(|(t, r, _)| t.contains("라벤더 기본 출입문") && overlay.contains(r.center()))
        .map(|(_, r, _)| *r)
        .expect("exterior door dropdown in right column");
    let swatch_rect = collect_row_square_rects(&f0.shapes, door_btn.center().y, 14.0, 28.0)
        .into_iter()
        .filter(|r| overlay.contains(r.center()) && r.left() >= door_btn.right())
        .max_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("rightmost inline dye swatch in exterior overlay");

    let _ = harness.step(
        &session,
        &mut ui_state,
        click_events_at(swatch_rect.center()),
    );
    let f2 = harness.step(&session, &mut ui_state, Vec::new());

    let search_rect = f2
        .texts
        .iter()
        .find(|(t, _, _)| t == "염료 검색")
        .map(|(_, r, _)| *r)
        .expect("dye flyout search box");
    assert!(
        search_rect.bottom() <= overlay.top() + 2.0,
        "constrained right side should fall back above bottom overlay: search={search_rect:?}, overlay={overlay:?}"
    );
    assert!(
        search_rect.right() <= outliner.left() - 2.0,
        "above-panel fallback must not overlap outliner card: search={search_rect:?}, outliner={outliner:?}"
    );
}

#[test]
fn fixture_dye_flyout_opens_beside_bottom_overlay_with_header_and_stays_open_on_pick() {
    use mirage_housing::editor::document::ExteriorSection;

    let catalog = mock_united_catalog();
    let (_tmp, repo, mut session) = setup_test_session("fixture_dye_beside");
    session.document.shell.size = HouseSize::Large;
    session.document.shell.district = HousingDistrict::LavenderBeds;
    session.document.shell.active_scope = ZoneScope::Exterior;
    let ext_fix = catalog.default_exterior_for(HousingDistrict::LavenderBeds, HouseSize::Large);
    session.document.exterior = Some(ExteriorSection {
        fixtures: ext_fix,
        ..ExteriorSection::default()
    });

    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.dock.bottom_dock_open = true;
    ui_state.dock.bottom_tab = BottomDockTab::Fixtures;

    let mut harness = HudCatalogHarness::new(&repo, &catalog);
    for _ in 0..2 {
        let _ = harness.step(&session, &mut ui_state, Vec::new());
    }
    let f0 = harness.step(&session, &mut ui_state, Vec::new());
    let overlay = f0.rects.bottom_overlay.expect("fixtures overlay visible");
    let roof_btn = f0
        .texts
        .iter()
        .find(|(t, r, _)| t.contains("라벤더 기본 지붕") && overlay.contains(r.center()))
        .map(|(_, r, _)| *r)
        .expect("exterior roof dropdown");
    let roof_swatch = collect_row_square_rects(&f0.shapes, roof_btn.center().y, 14.0, 28.0)
        .into_iter()
        .filter(|r| overlay.contains(r.center()) && r.left() >= roof_btn.right())
        .min_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("roof inline dye swatch");

    let _ = harness.step(
        &session,
        &mut ui_state,
        click_events_at(roof_swatch.center()),
    );
    let f2 = harness.step(&session, &mut ui_state, Vec::new());
    let search_rect = f2
        .texts
        .iter()
        .find(|(t, _, _)| t == "염료 검색")
        .map(|(_, r, _)| *r)
        .expect("dye flyout search box");
    let header_rect = f2
        .texts
        .iter()
        .find(|(t, r, _)| t == "염색" && r.left() >= overlay.right() - 2.0)
        .map(|(_, r, _)| *r)
        .expect("fixture dye flyout header beside panel");
    assert!(
        search_rect.left() >= overlay.right() - 2.0 && header_rect.top() < search_rect.top(),
        "fixture dye flyout should open beside bottom overlay with title header: header={header_rect:?}, search={search_rect:?}, overlay={overlay:?}"
    );

    let swatch_pos = collect_swatch_centers(&f2.shapes)
        .into_iter()
        .find(|p| p.x >= overlay.right())
        .expect("Pure White swatch inside right-side dye flyout");
    let f3 = harness.step(&session, &mut ui_state, click_events_at(swatch_pos));
    assert!(
        f3.cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::Appearance(AppearanceCmd::SetExteriorFixtures { fixtures })
                if fixtures.roof_stain == 1
        )),
        "picking roof dye swatch must emit SetExteriorFixtures(roof_stain = 1): {:?}",
        f3.cmds
    );
    let f4 = harness.step(&session, &mut ui_state, Vec::new());
    assert!(
        f4.texts
            .iter()
            .any(|(t, r, _)| t == "염료 검색" && r.left() >= overlay.right() - 2.0),
        "fixture dye flyout must stay open beside panel after picking a swatch"
    );
}
