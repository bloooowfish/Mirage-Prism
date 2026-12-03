use crate::i18n::UiLanguage;
use crate::renderer::dynamic_scene::marquee_gpu::marquee_pixel_bounds;
use crate::settings::compute_effective_ppp;
use crate::window::layout::{ScreenRect, fit_centered_aspect_rect, fit_windowed_client_rect};

#[test]
fn centered_aspect_fit_handles_sub_monitor_resolutions_and_offsets() {
    let fhd = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    assert_eq!(fit_centered_aspect_rect(fhd, 16.0 / 9.0), fhd);

    let ultrawide_on_fhd = fit_centered_aspect_rect(fhd, 3440.0 / 1440.0);
    assert_eq!(ultrawide_on_fhd.width(), 1920);
    assert_eq!(ultrawide_on_fhd.height(), 804);
    assert_eq!(ultrawide_on_fhd.top, 138);
    assert_eq!(ultrawide_on_fhd.bottom, 942);

    let wuxga = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1200,
    };
    let sixteen_nine_on_16_10 = fit_centered_aspect_rect(wuxga, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_16_10.width(), 1920);
    assert_eq!(sixteen_nine_on_16_10.height(), 1080);
    assert_eq!(sixteen_nine_on_16_10.top, 60);
    assert_eq!(sixteen_nine_on_16_10.bottom, 1140);

    let portrait = ScreenRect {
        left: 0,
        top: 0,
        right: 1080,
        bottom: 1920,
    };
    let sixteen_nine_on_portrait = fit_centered_aspect_rect(portrait, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_portrait.width(), 1080);
    assert_eq!(sixteen_nine_on_portrait.height(), 608);
    assert_eq!(sixteen_nine_on_portrait.top, 656);
    assert_eq!(sixteen_nine_on_portrait.bottom, 1264);

    let ultrawide = ScreenRect {
        left: 0,
        top: 0,
        right: 3440,
        bottom: 1440,
    };
    let sixteen_nine_on_uw = fit_centered_aspect_rect(ultrawide, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_uw.width(), 2560);
    assert_eq!(sixteen_nine_on_uw.height(), 1440);
    assert_eq!(sixteen_nine_on_uw.left, 440);
    assert_eq!(sixteen_nine_on_uw.right, 3000);

    let left_sub = ScreenRect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let uw_on_left_sub = fit_centered_aspect_rect(left_sub, 3440.0 / 1440.0);
    assert_eq!(uw_on_left_sub.left, -1920);
    assert_eq!(uw_on_left_sub.right, 0);
    assert_eq!(uw_on_left_sub.top, 138);
    assert_eq!(uw_on_left_sub.bottom, 942);

    let narrow_on_left_sub = fit_centered_aspect_rect(left_sub, 16.0 / 10.0);
    assert_eq!(narrow_on_left_sub.width(), 1728);
    assert_eq!(narrow_on_left_sub.height(), 1080);
    assert_eq!(narrow_on_left_sub.left, -1824);
    assert_eq!(narrow_on_left_sub.right, -96);
}

#[test]
fn windowed_client_aspect_fit_accounts_for_chrome_and_stays_within_work_area() {
    let work_area = ScreenRect {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1032,
    };
    let frame_w = 16;
    let frame_h = 39;

    for target_aspect in [16.0 / 9.0, 3440.0 / 1440.0, 16.0 / 10.0, 0.75] {
        let outer = fit_windowed_client_rect(work_area, frame_w, frame_h, target_aspect);
        assert!(outer.left >= work_area.left);
        assert!(outer.top >= work_area.top);
        assert!(outer.right <= work_area.right);
        assert!(outer.bottom <= work_area.bottom);

        let client_w = outer.width() - frame_w;
        let client_h = outer.height() - frame_h;
        assert!(client_w >= 64 && client_h >= 64);
        let actual_aspect = client_w as f32 / client_h as f32;
        assert!(
            (actual_aspect - target_aspect).abs() < 0.01,
            "aspect mismatch for {target_aspect}: got {actual_aspect} ({client_w}x{client_h})"
        );
    }

    let fallback = fit_windowed_client_rect(work_area, frame_w, frame_h, f32::NAN);
    let client_w = (fallback.width() - frame_w) as f32;
    let client_h = (fallback.height() - frame_h) as f32;
    assert!(((client_w / client_h) - (16.0 / 9.0)).abs() < 0.01);
}

#[test]
fn compute_effective_ppp_resolution_aware_auto_and_override() {
    let cases = [
        (1280, 720, 1.0, None, 1.0),
        (1920, 1080, 1.0, None, 1.0),
        (1920, 1200, 1.0, None, 1.166_667),
        (2560, 1600, 1.0, None, 1.611_111),
        (2560, 1440, 1.0, None, 1.5),
        (2560, 1440, 1.25, None, 1.5),
        (2560, 1440, 1.5, None, 1.5),
        (2560, 1440, 1.75, None, 1.75),
        (3440, 1440, 1.0, None, 1.5),
        (3840, 2160, 1.0, None, 2.0),
        (3840, 2160, 1.5, None, 2.0),
        (1080, 1920, 1.0, None, 1.0),
        (2560, 1440, 1.5, Some(1.25), 1.25),
        (2560, 1440, 1.0, Some(0.25), 0.75),
        (2560, 1440, 1.0, Some(4.0), 2.5),
        (2560, 1440, f32::NAN, None, 1.5),
        (2560, 1440, 1.0, Some(f32::NAN), 1.5),
    ];
    for (w, h, os_dpi, override_scale, expected) in cases {
        let got = compute_effective_ppp(w, h, os_dpi, override_scale);
        assert!(
            (got - expected).abs() < 1e-4,
            "compute_effective_ppp({w}, {h}, {os_dpi}, {override_scale:?}) = {got}, expected {expected}"
        );
    }
}

#[test]
fn segmented_control_fits_ko_en_ja_text_without_vertical_clipping() {
    use crate::ui::editor::{apply_font_size_to_context, theme};

    for font_px in [14.0_f32, 18.0] {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::ui::build_ui_font_definitions_for_lang(
            UiLanguage::Ko,
        ));
        apply_font_size_to_context(&ctx, font_px);
        let mut allocated = egui::Vec2::ZERO;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = 18.0;
                let mut current = UiLanguage::Ko;
                let items = [
                    (UiLanguage::Ko, UiLanguage::Ko.display_label(), ""),
                    (UiLanguage::En, UiLanguage::En.display_label(), ""),
                    (UiLanguage::Ja, UiLanguage::Ja.display_label(), ""),
                ];
                let before = ui.cursor().top();
                theme::segmented(ui, &mut current, &items);
                allocated.y = ui.cursor().top() - before;
            });
        });
        assert!(
            allocated.y >= font_px + 8.0,
            "segmented control height {:.1} too short for {font_px}px text",
            allocated.y
        );
    }
}

#[test]
fn shell_or_fixture_click_opens_fixtures_tab_without_hijacking_deselect() {
    use glam::Vec3;

    use crate::housing_scene::ids::{
        ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, SceneOwner,
    };
    use crate::window::{apply_shell_click_to_ui_state, classify_shell_click_hit};

    let bounds = (Vec3::new(-15.0, -2.0, -15.0), Vec3::new(15.0, 12.0, 15.0));

    // Interior: Shell and Fixture hits classify positively.
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::ZERO,
            crate::housing_scene::ids::ZoneScope::Interior,
            ExteriorSurroundings::FlatStudio,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Fixture(FixtureSlot::TopWalls),
            Vec3::new(0.0, 5.0, 0.0),
            crate::housing_scene::ids::ZoneScope::Interior,
            ExteriorSurroundings::FlatStudio,
            bounds,
        ),
        Some(SceneOwner::Fixture(FixtureSlot::TopWalls))
    );

    // Exterior Ward: Fixture hits classify positively, in-bounds plot Shell does, distant terrain Shell does not.
    let ward = ExteriorSurroundings::Ward {
        district: crate::housing_scene::ids::HousingDistrict::LavenderBeds,
        plot_number: 3,
    };
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Fixture(FixtureSlot::Exterior(ExteriorFixtureKind::Roof)),
            Vec3::new(120.0, 30.0, 120.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        Some(SceneOwner::Fixture(FixtureSlot::Exterior(
            ExteriorFixtureKind::Roof
        )))
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(5.0, 0.0, 5.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(80.0, 2.0, -40.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ward,
            bounds,
        ),
        None
    );

    // MeadowStudio: in-bounds plot Shell opens Fixtures, distant tree/hills Shell does not.
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(5.0, 0.0, 5.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ExteriorSurroundings::MeadowStudio,
            bounds,
        ),
        Some(SceneOwner::Shell)
    );
    assert_eq!(
        classify_shell_click_hit(
            SceneOwner::Shell,
            Vec3::new(90.0, 8.0, -70.0),
            crate::housing_scene::ids::ZoneScope::Exterior,
            ExteriorSurroundings::MeadowStudio,
            bounds,
        ),
        None
    );

    // Empty selection + TopWalls click opens Fixtures drawer on Top floor tab.
    let mut ui_state = crate::ui::editor::EditorUiState::new();
    ui_state.dock.bottom_dock_open = false;
    ui_state.dock.bottom_tab = crate::ui::editor::BottomDockTab::Catalog;
    assert!(apply_shell_click_to_ui_state(
        &mut ui_state,
        crate::housing_scene::ids::ZoneScope::Interior,
        crate::housing_scene::ids::HouseSize::Large,
        false,
        Some(SceneOwner::Fixture(FixtureSlot::TopWalls)),
    ));
    assert!(ui_state.dock.bottom_dock_open);
    assert_eq!(
        ui_state.dock.bottom_tab,
        crate::ui::editor::BottomDockTab::Fixtures
    );
    assert_eq!(
        ui_state.fixtures.floor_tab,
        crate::ui::editor::FixtureFloorTab::Top
    );

    // Non-empty previous selection (deselecting furniture) does NOT hijack bottom dock.
    let mut ui_deselect = crate::ui::editor::EditorUiState::new();
    ui_deselect.dock.bottom_dock_open = false;
    ui_deselect.dock.bottom_tab = crate::ui::editor::BottomDockTab::Catalog;
    assert!(!apply_shell_click_to_ui_state(
        &mut ui_deselect,
        crate::housing_scene::ids::ZoneScope::Interior,
        crate::housing_scene::ids::HouseSize::Large,
        true,
        Some(SceneOwner::Shell),
    ));
    assert!(!ui_deselect.dock.bottom_dock_open);
    assert_eq!(
        ui_deselect.dock.bottom_tab,
        crate::ui::editor::BottomDockTab::Catalog
    );

    // Clicking empty sky (None) does NOT open Fixtures drawer.
    assert!(!apply_shell_click_to_ui_state(
        &mut ui_deselect,
        crate::housing_scene::ids::ZoneScope::Exterior,
        crate::housing_scene::ids::HouseSize::Large,
        false,
        None,
    ));
    assert!(!ui_deselect.dock.bottom_dock_open);
}

#[test]
fn has_viewport_highlight_error_excludes_slot_limit_only() {
    use crate::editor::validation::{
        ObjectValidation, SpecialCapKind, ValidationIssueKind, ValidationSeverity,
    };
    use crate::window::has_viewport_highlight_error;

    let mut slot_only = ObjectValidation::default();
    slot_only.push(
        ValidationSeverity::Error,
        ValidationIssueKind::TotalSlotLimitExceeded {
            used: 205,
            limit: 200,
        },
    );
    assert_eq!(slot_only.worst, ValidationSeverity::Error);
    assert!(!has_viewport_highlight_error(&slot_only));

    let mut special_cap = ObjectValidation::default();
    special_cap.push(
        ValidationSeverity::Error,
        ValidationIssueKind::SpecialCategoryCapExceeded {
            kind: SpecialCapKind::Aquarium,
            used: 11,
            limit: 10,
        },
    );
    assert!(has_viewport_highlight_error(&special_cap));

    let mut mixed = slot_only.clone();
    mixed.push(
        ValidationSeverity::Error,
        ValidationIssueKind::SpecialCategoryCapExceeded {
            kind: SpecialCapKind::Aquarium,
            used: 11,
            limit: 10,
        },
    );
    assert!(has_viewport_highlight_error(&mixed));
}

// Retained in root crate because `marquee_pixel_bounds` lives in `ffxiv-renderer`.
#[test]
fn marquee_pixel_bounds_handles_scale_clamp_and_edge_drags() {
    let full = [320u32, 180];
    assert_eq!(
        marquee_pixel_bounds([1200.0, 600.0], [200.0, 100.0], [1280.0, 720.0], full),
        Some([50, 25, 300, 150])
    );
    assert_eq!(
        marquee_pixel_bounds([160.0, 90.0], [160.0, 90.0], [320.0, 180.0], full),
        Some([160, 90, 161, 91])
    );
    assert_eq!(
        marquee_pixel_bounds([320.0, 180.0], [320.0, 180.0], [320.0, 180.0], full),
        Some([319, 179, 320, 180])
    );
    assert_eq!(
        marquee_pixel_bounds([-20.0, 10.0], [-1.0, 50.0], [320.0, 180.0], full),
        None
    );
}
