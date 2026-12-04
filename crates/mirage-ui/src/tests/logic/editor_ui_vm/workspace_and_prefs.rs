use super::*;

#[test]
fn drawer_switching_and_collapsing_invariants() {
    let mut state = EditorUiState::new();
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(!state.dock.bottom_dock_open);
    assert_eq!(state.dock.right_tab, RightDockTab::Scene);
    assert!(state.dock.right_dock_open);
    assert!(!state.dock.inspector_collapsed);

    // Toggling catalog from startup default opens catalog overlay without disturbing right HUD
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(state.dock.right_dock_open);

    // Clicking active bottom tab collapses overlay
    state.toggle_tab(LeftDrawerTab::Catalog);
    assert!(!state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(state.dock.right_dock_open);

    // Clicking another bottom tab re-opens overlay and switches tab
    state.toggle_tab(LeftDrawerTab::Presets);
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Presets);

    state.select_tab(LeftDrawerTab::Fixtures);
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Fixtures);

    // Focus catalog search always opens Bottom Overlay on Catalog and arms focus flag
    state.toggle_tab(LeftDrawerTab::Fixtures);
    assert!(!state.dock.bottom_dock_open);
    state.focus_catalog_search();
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(state.dock.focus_catalog_search);

    // Right dock routing via Outliner / RenderCam / DebugCompare
    state.toggle_tab(LeftDrawerTab::Outliner);
    assert!(!state.dock.right_dock_open);
    assert_eq!(state.dock.right_tab, RightDockTab::Scene);

    state.toggle_tab(LeftDrawerTab::RenderCam);
    assert!(state.dock.right_dock_open);
    assert_eq!(state.dock.right_tab, RightDockTab::Atmosphere);

    // DebugCompare falls back cleanly to Scene when no debug closure is provided
    state.select_tab(LeftDrawerTab::DebugCompare);
    assert_eq!(state.effective_right_tab(true), RightDockTab::DebugCompare);
    assert_eq!(state.effective_right_tab(false), RightDockTab::Scene);
}

#[test]
fn floating_rail_and_esc_overlay_dismissal_invariants() {
    let mut state = EditorUiState::new();
    assert!(!state.dock.bottom_dock_open);

    // Category launcher role toggle: open role -> switch role -> click active role closes overlay
    state.toggle_catalog_role(CatalogRole::Lighting);
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(!state.catalog.favorites_only);
    assert_eq!(state.catalog.role, Some(CatalogRole::Lighting));

    state.toggle_catalog_role(CatalogRole::SeatingBeds);
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.catalog.role, Some(CatalogRole::SeatingBeds));

    state.toggle_catalog_role(CatalogRole::SeatingBeds);
    assert!(!state.dock.bottom_dock_open);

    // Favorites rail button toggles Catalog filtered to Favorites
    state.toggle_catalog_favorites();
    assert!(state.dock.bottom_dock_open);
    assert_eq!(state.dock.bottom_tab, BottomDockTab::Catalog);
    assert!(state.catalog.favorites_only);
    assert_eq!(state.catalog.role, None);

    state.toggle_catalog_favorites();
    assert!(!state.dock.bottom_dock_open);

    // Esc floating overlay dismissal priority: bottom overlay first, then non-Scene right panel
    state.select_right_tab(RightDockTab::Atmosphere);
    state.select_bottom_tab(BottomDockTab::Catalog);
    assert!(state.dismiss_floating_overlay());
    assert!(!state.dock.bottom_dock_open);
    assert_eq!(state.dock.right_tab, RightDockTab::Atmosphere);

    assert!(state.dismiss_floating_overlay());
    assert_eq!(state.dock.right_tab, RightDockTab::Scene);
    assert!(state.dock.right_dock_open);

    assert!(!state.dismiss_floating_overlay());
}

#[test]
fn modal_lifecycle_and_dismiss_cascade() {
    let mut state = EditorUiState::new();
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

    state.modals.options_modal_open = true;
    state.prefs.ui_lang = UiLanguage::Ko;
    state.open_new_preset_modal(HouseSize::Medium, HousingDistrict::Mist);
    state.open_save_as_modal("My House");
    state.modals.quit_confirm_open = true;
    state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    assert!(state.has_open_modal());
    assert_eq!(state.modals.save_as_modal.name, "My House (사본)");

    state.prefs.ui_lang = UiLanguage::En;
    state.open_save_as_modal("My House");
    assert_eq!(state.modals.save_as_modal.name, "My House (Copy)");
    state.prefs.ui_lang = UiLanguage::Ja;
    state.open_save_as_modal("My House");
    assert_eq!(state.modals.save_as_modal.name, "My House (コピー)");

    state.open_new_preset_modal(HouseSize::FcRoom, HousingDistrict::Mist);
    assert_eq!(state.modals.new_preset_modal.size, HouseSize::Apartment);

    // Cascade order: unsaved -> quit_confirm -> save_as -> new_preset -> options
    assert!(state.dismiss_top_modal());
    assert!(state.modals.unsaved_prompt.is_none());
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.modals.quit_confirm_open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.modals.save_as_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.modals.new_preset_modal.open);
    assert!(state.has_open_modal());

    assert!(state.dismiss_top_modal());
    assert!(!state.modals.options_modal_open);
    assert!(!state.has_open_modal());
    assert!(!state.dismiss_top_modal());

    // Context menu dismissal clears both dye and catalog favorite menus
    state.modals.dye_fav_menu = Some(DyeFavMenuState {
        popup_salt: "s".to_owned(),
        stain_id: 5,
        pos: Pos2::ZERO,
    });
    state.modals.catalog_fav_menu = Some(CatalogFavMenuState {
        scope: ZoneScope::Interior,
        catalog_id: 10,
        pos: Pos2::ZERO,
    });
    assert!(state.dismiss_context_menus());
    assert!(state.modals.dye_fav_menu.is_none());
    assert!(state.modals.catalog_fav_menu.is_none());
    assert!(!state.dismiss_context_menus());
}

#[test]
fn floors_gating_and_dye_metadata_helpers() {
    assert_eq!(
        floors_for_size(HouseSize::Apartment),
        &[FixtureFloorTab::Ground]
    );
    assert_eq!(
        floors_for_size(HouseSize::FcRoom),
        &[FixtureFloorTab::Ground]
    );
    assert_eq!(
        floors_for_size(HouseSize::Small),
        &[FixtureFloorTab::Ground, FixtureFloorTab::Cellar]
    );
    assert_eq!(
        floors_for_size(HouseSize::Medium),
        &[
            FixtureFloorTab::Ground,
            FixtureFloorTab::Top,
            FixtureFloorTab::Cellar
        ]
    );
    assert_eq!(
        floors_for_size(HouseSize::Large),
        &[
            FixtureFloorTab::Ground,
            FixtureFloorTab::Top,
            FixtureFloorTab::Cellar
        ]
    );

    assert_eq!(shade_group_label(2), "백 · 회 · 흑");
    assert_eq!(shade_group_label(10), "특수 · 메탈릭");
    assert_eq!(stain_display_name(0, None), "염색 안 함");
    assert_eq!(stain_display_name(42, None), "염료 #42");
    assert_ne!(stain_color32(0, None), stain_color32(1, None));
}

#[test]
fn filter_state_and_command_invariants() {
    let mut state = EditorUiState::new();
    state.outliner.filter = OutlinerFilter::Locked;
    state.set_recovery_prompt(Some(RecoveryPromptState {
        preset_id: PresetId::new("test-house").expect("valid"),
        preset_name: "Test House".to_owned(),
        autosaved_at_unix: 1_700_000_000,
        object_count: 12,
    }));
    assert!(state.modals.recovery_prompt.is_some());

    state.presets.trash_needs_refresh = false;
    state.invalidate_trash_cache();
    assert!(state.presets.trash_needs_refresh);

    let cmd_a: EditorUiCommand = CatalogCmd::ArmPlacementGhost {
        scope: ZoneScope::Interior,
        catalog_id: 101,
        item_id: 5001,
    }
    .into();
    let cmd_b = cmd_a.clone();
    assert_eq!(cmd_a, cmd_b);
}

#[test]
fn headless_view_mode_is_zero_hud() {
    let (_tmp, repo, session) = setup_test_session("view");
    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();

    let mut view_rect = Rect::NOTHING;
    let mut view_cmds = Vec::new();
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
                mode: WorkspaceMode::View,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: true,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let out = draw_editor_workspace(ctx, &mut ui_state, &mut data, |_| {}, None);
            view_rect = out.viewport_rect;
            view_cmds = out.commands;
        },
    );
    assert_eq!(view_rect, screen);
    assert!(view_cmds.is_empty());
}

#[test]
fn headless_edit_mode_renders_all_tabs_and_inspector() {
    let (_tmp, repo, mut session) = setup_test_session("edit");
    let (id1, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            2,
            1002,
            Transform3D {
                pos: [1.5, 0.0, -2.0],
                rotation_rad: 0.5,
            },
            200,
        )
        .expect("spawn 2");

    let egui_ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.set_recovery_prompt(Some(RecoveryPromptState {
        preset_id: PresetDocument::default().meta.id,
        preset_name: "Recovered".to_owned(),
        autosaved_at_unix: 1_700_000_123,
        object_count: 2,
    }));

    let tabs = [
        LeftDrawerTab::Presets,
        LeftDrawerTab::Catalog,
        LeftDrawerTab::Outliner,
        LeftDrawerTab::Fixtures,
        LeftDrawerTab::RenderCam,
        LeftDrawerTab::DebugCompare,
    ];
    for (frame_idx, tab) in tabs.into_iter().enumerate() {
        ui_state.select_tab(tab);
        if frame_idx % 2 == 0 {
            session.select(&[id1], SelectionMode::Replace, true);
        } else {
            session.select(&[id1, id2], SelectionMode::Replace, true);
        }

        let mut edit_rect = Rect::NOTHING;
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
                    frame_index: frame_idx as u64 + 2,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings {
                        grid_step: Some(0.25),
                        angle_step_deg: Some(15.0),
                        free_float: false,
                    },
                    active_ghost: Some(GhostState {
                        yaw_rad: 0.0,
                        elev_y: 0.0,
                        surface_snap: true,
                    }),
                    show_light_helpers: true,
                    show_snap_grid: true,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.25,
                    status_toast: Some(crate::ui::editor::StatusToast {
                        message: "Saved · Warning",
                        is_warning: true,
                    }),
                    gizmo_overlay: None,
                };
                let dbg: Option<DebugTabDrawer<'_>> = if tab == LeftDrawerTab::DebugCompare {
                    Some(Box::new(|ui: &mut egui::Ui| {
                        ui.label("AB Panel");
                    }))
                } else {
                    None
                };
                let out = draw_editor_workspace(
                    ctx,
                    &mut ui_state,
                    &mut data,
                    |ui| {
                        ui.label("Render Tab");
                    },
                    dbg,
                );
                edit_rect = out.viewport_rect;
            },
        );

        assert_eq!(edit_rect, screen);
    }
    // Headless render without user click must NOT persist ui_settings.json
    assert!(!prefs_path(repo.root()).exists());
}

#[test]
fn font_size_clamping_and_dynamic_text_styles() {
    assert_eq!(clamp_font_size(5.0), MIN_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(14.0), 14.0);
    assert_eq!(clamp_font_size(42.0), MAX_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(f32::NAN), DEFAULT_FONT_SIZE_PX);
    assert_eq!(clamp_font_size(f32::INFINITY), DEFAULT_FONT_SIZE_PX);

    let mut state = EditorUiState::new();
    assert_eq!(state.prefs.font_size_px, DEFAULT_FONT_SIZE_PX);
    state.set_font_size_px(2.0);
    assert_eq!(state.prefs.font_size_px, MIN_FONT_SIZE_PX);
    state.set_font_size_px(99.0);
    assert_eq!(state.prefs.font_size_px, MAX_FONT_SIZE_PX);

    let ctx = egui::Context::default();
    let mut prev_bar_h = 0.0f32;
    for px in [11.0f32, 14.0, 16.0, 18.0, 20.0] {
        let mut style = egui::Style::default();
        apply_font_size_to_style(&mut style, px);
        assert_eq!(style.text_styles[&TextStyle::Body].size, px);
        assert_eq!(
            style.text_styles[&TextStyle::Body].family,
            FontFamily::Proportional
        );
        assert_eq!(style.text_styles[&TextStyle::Button].size, px);
        assert_eq!(
            style.text_styles[&TextStyle::Monospace].size,
            (px - 1.0).max(10.0)
        );
        assert_eq!(
            style.text_styles[&TextStyle::Monospace].family,
            FontFamily::Monospace
        );
        assert_eq!(
            style.text_styles[&TextStyle::Small].size,
            small_font_size(px)
        );
        assert_eq!(
            style.text_styles[&TextStyle::Heading].size,
            (px * 1.25).round()
        );

        apply_font_size_to_context(&ctx, px);
        assert_eq!(ctx.style().text_styles[&TextStyle::Body].size, px);

        let bar_h = top_bar_height(px);
        assert!(bar_h >= 36.0);
        assert!(bar_h >= prev_bar_h);
        prev_bar_h = bar_h;
    }

    let mut compact_style = egui::Style::default();
    apply_panel_compact_style(&mut compact_style, DEFAULT_FONT_SIZE_PX);
    assert!(compact_style.text_styles[&TextStyle::Small].size >= 11.0);
}

#[test]
fn ui_prefs_round_trip_and_corrupt_handling() {
    let tmp = TempRepoDir::new("ui_prefs");
    assert!(load_ui_prefs(&tmp.0).is_none());

    let prefs = UiPreferences {
        font_size_px: 17.0,
        ui_scale_override: Some(1.25),
        favorite_stains: vec![42, 7, 101],
        favorite_furniture: vec![1200, 42, 888],
    };
    save_ui_prefs(&tmp.0, &prefs);
    assert!(prefs_path(&tmp.0).exists());
    assert_eq!(load_ui_prefs(&tmp.0), Some(prefs));

    // Out-of-bounds values, zeros, duplicates, and >limit favorites are sanitized cleanly
    let mut noisy_favs = vec![0, 15, 3, 15, 0, 9];
    for id in 10..=100u8 {
        noisy_favs.push(id);
    }
    let mut noisy_furn = vec![0, 500, 12, 500, 0, 77];
    for id in 100..=500u16 {
        noisy_furn.push(id);
    }
    let extreme = UiPreferences {
        font_size_px: 99.0,
        ui_scale_override: Some(8.0),
        favorite_stains: noisy_favs,
        favorite_furniture: noisy_furn,
    };
    save_ui_prefs(&tmp.0, &extreme);
    let loaded = load_ui_prefs(&tmp.0).expect("load sanitized");
    assert_eq!(loaded.font_size_px, MAX_FONT_SIZE_PX);
    assert_eq!(loaded.ui_scale_override, Some(2.5));
    let below_min = UiPreferences {
        ui_scale_override: Some(0.5),
        ..Default::default()
    }
    .sanitized();
    assert_eq!(
        below_min.ui_scale_override,
        Some(mirage_housing::ui_prefs::MIN_UI_SCALE)
    );
    assert_eq!(loaded.favorite_stains.len(), MAX_FAVORITE_STAINS);
    assert_eq!(&loaded.favorite_stains[..4], &[15, 3, 9, 10]);
    assert!(!loaded.favorite_stains.contains(&0));
    assert_eq!(loaded.favorite_furniture.len(), MAX_FAVORITE_FURNITURE);
    assert_eq!(&loaded.favorite_furniture[..4], &[500, 12, 77, 100]);
    assert!(!loaded.favorite_furniture.contains(&0));

    // Legacy JSON without `favorite_stains` / `favorite_furniture` deserializes backwards-compatibly
    fs::write(
        prefs_path(&tmp.0),
        r#"{"font_size_px": 15.0, "ui_scale_override": 1.15}"#,
    )
    .expect("write legacy");
    assert_eq!(
        load_ui_prefs(&tmp.0),
        Some(UiPreferences {
            font_size_px: 15.0,
            ui_scale_override: Some(1.15),
            favorite_stains: Vec::new(),
            favorite_furniture: Vec::new(),
        })
    );

    // Toggling favorites updates in-memory state cleanly (deduped, zero ignored)
    let mut state = EditorUiState::new();
    state.set_font_size_px(16.0);
    state.prefs.ui_scale_override = Some(1.25);
    state.toggle_favorite_stain(0);
    assert!(state.prefs.favorite_stains.is_empty());
    state.toggle_favorite_stain(12);
    state.toggle_favorite_stain(5);
    state.toggle_favorite_furniture(ZoneScope::Interior, 0);
    assert!(state.prefs.favorite_furniture.entries.is_empty());
    state.toggle_favorite_furniture(ZoneScope::Interior, 420);
    state.toggle_favorite_furniture(ZoneScope::Interior, 88);
    assert_eq!(state.prefs.favorite_stains, vec![12, 5]);
    assert_eq!(
        state
            .prefs
            .favorite_furniture
            .entries
            .iter()
            .map(|k| k.catalog_id)
            .collect::<Vec<_>>(),
        vec![420, 88]
    );
    state.toggle_favorite_stain(12);
    state.toggle_favorite_furniture(ZoneScope::Interior, 420);
    assert_eq!(state.prefs.favorite_stains, vec![5]);
    assert_eq!(state.prefs.favorite_furniture.entries.len(), 1);
    assert_eq!(state.prefs.favorite_furniture.entries[0].catalog_id, 88);

    // Corrupt JSON is ignored silently
    fs::write(prefs_path(&tmp.0), "{not valid json").expect("write corrupt");
    assert!(load_ui_prefs(&tmp.0).is_none());
}

#[test]
fn ui_font_fallback_covers_japanese_korean_and_european_glyphs() {
    let defs = build_ui_font_definitions();
    let has_malgun = std::path::Path::new(r"C:\Windows\Fonts\malgun.ttf").exists();
    let has_yugothm = std::path::Path::new(r"C:\Windows\Fonts\YuGothM.ttc").exists();
    let has_jp_font = [
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).exists());
    let has_seguisym = std::path::Path::new(r"C:\Windows\Fonts\seguisym.ttf").exists();

    let mut expected_prefix: Vec<&str> = Vec::new();
    if has_malgun {
        expected_prefix.push("malgun");
    }
    if has_jp_font {
        expected_prefix.push("jp_ui");
        let idx = defs.font_data.get("jp_ui").expect("jp_ui font data").index;
        if has_yugothm {
            assert_eq!(idx, 1, "YuGothM should select Yu Gothic UI Regular face");
        }
    }
    if has_seguisym {
        expected_prefix.push("seguisym");
    }

    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = defs
            .families
            .get(&family)
            .unwrap_or_else(|| panic!("missing font family {family:?}"));
        let actual_prefix: Vec<&str> = list
            .iter()
            .take(expected_prefix.len())
            .map(String::as_str)
            .collect();
        assert_eq!(
            actual_prefix, expected_prefix,
            "unexpected priority order in {family:?}"
        );
    }

    if has_jp_font {
        let ja_defs = crate::ui::build_ui_font_definitions_for_lang(UiLanguage::Ja);
        let prop = ja_defs
            .families
            .get(&FontFamily::Proportional)
            .expect("proportional family for Ja");
        assert_eq!(prop.first().map(String::as_str), Some("jp_ui"));
    }

    let ctx = egui::Context::default();
    ctx.set_fonts(defs);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0));
    let samples = [
        "金屏風EX",
        "星芒祭のポスター2022",
        "星芒祭の卓上絵画2025",
        "守護天節のポスター2016",
        "インターフェース・独立検当強択戻",
        "한국어 맑은고딕",
        "äöüßÄÖÜ",
        "éèêàçœÉÀ",
    ];

    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui_ctx.fonts(|fonts| {
                for font_id in [FontId::proportional(14.0), FontId::monospace(13.0)] {
                    // Noncharacter U+FFFF always maps to epaint's replacement glyph ('◻').
                    let _ = fonts.glyph_width(&font_id, '\u{FFFF}');
                    let repl_uv = fonts.lock().fonts.font(&font_id).uv_rect('\u{FFFF}');
                    for sample in samples {
                        assert!(
                            fonts.has_glyphs(&font_id, sample),
                            "missing glyph in {sample:?} for {font_id:?}"
                        );
                        for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                            assert!(
                                fonts.has_glyph(&font_id, ch),
                                "missing glyph {ch:?} (U+{:04X}) in {sample:?} for {font_id:?}",
                                u32::from(ch)
                            );
                            let width = fonts.glyph_width(&font_id, ch);
                            assert!(
                                width > 0.0,
                                "zero glyph width for {ch:?} (U+{:04X}) in {font_id:?}",
                                u32::from(ch)
                            );
                            let uv = fonts.lock().fonts.font(&font_id).uv_rect(ch);
                            assert!(
                                !uv.is_nothing() && uv != repl_uv,
                                "replacement/empty UV rect for {ch:?} (U+{:04X}) in {font_id:?}",
                                u32::from(ch)
                            );
                        }
                    }
                }
            });
        },
    );
}

#[test]
fn default_ui_scale_is_auto_and_presets_updated() {
    assert_eq!(DEFAULT_UI_SCALE_OVERRIDE, None);
    assert_eq!(EditorUiState::new().prefs.ui_scale_override, None);
    assert_eq!(UiPreferences::default().ui_scale_override, None);
    assert_eq!(
        UI_SCALE_PRESETS,
        [
            (None, "자동"),
            (Some(1.0), "100%"),
            (Some(1.25), "125%"),
            (Some(1.5), "150%"),
            (Some(1.75), "175%"),
            (Some(2.0), "200%"),
        ]
    );

    let tmp = TempRepoDir::new("ui_scale_default");
    // Missing ui_scale_override field falls back to default None (Auto).
    fs::write(prefs_path(&tmp.0), r#"{"font_size_px": 14.0}"#).expect("write omitted scale");
    assert_eq!(
        load_ui_prefs(&tmp.0)
            .expect("load omitted")
            .ui_scale_override,
        None
    );
    // Explicit scale override is preserved.
    fs::write(
        prefs_path(&tmp.0),
        r#"{"font_size_px": 14.0, "ui_scale_override": 1.5}"#,
    )
    .expect("write explicit scale");
    assert_eq!(
        load_ui_prefs(&tmp.0)
            .expect("load explicit")
            .ui_scale_override,
        Some(1.5)
    );
}

#[test]
fn relative_age_text_buckets_seconds_into_readable_units() {
    use crate::editor::relative_age_text;
    let en = UiLanguage::En;
    assert_eq!(relative_age_text(en, 0), "just now");
    assert_eq!(relative_age_text(en, 59), "just now");
    assert_eq!(relative_age_text(en, 60), "1 min ago");
    assert_eq!(relative_age_text(en, 3_599), "59 min ago");
    assert_eq!(relative_age_text(en, 3_600), "1 h ago");
    assert_eq!(relative_age_text(en, 86_400 * 3 + 5), "3 d ago");
    assert_eq!(relative_age_text(UiLanguage::Ko, 120), "2분 전");
}

#[test]
fn recovery_discard_confirm_resets_when_prompt_changes() {
    let mut state = EditorUiState::new();
    let prompt = RecoveryPromptState {
        preset_id: PresetId::new("test-house").expect("valid"),
        preset_name: "Test House".to_owned(),
        autosaved_at_unix: 1_700_000_000,
        object_count: 3,
    };
    state.set_recovery_prompt(Some(prompt.clone()));
    state.modals.recovery_discard_confirm = true;
    state.set_recovery_prompt(Some(prompt));
    assert!(!state.modals.recovery_discard_confirm);
}

#[test]
fn save_as_dialog_focuses_name_and_confirms_with_enter() {
    let (_tmp, repo, session) = setup_test_session("save_as_enter");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.modals.save_as_modal.open = true;
    ui_state.modals.save_as_modal.name = "  Garden Cafe ".to_owned();

    let mut run_ui = |events: Vec<egui::Event>, ui_state: &mut EditorUiState| {
        let mut cmds = Vec::new();
        let _ = ctx.run(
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
                    frame_index: 1,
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
                crate::ui::editor::app_modals::draw_modals(egui_ctx, ui_state, &data, &mut cmds);
            },
        );
        (cmds, ctx.memory(|m| m.focused().is_some()))
    };

    // Frame 1 asks for focus; frame 2 shows the name field focused.
    let _ = run_ui(Vec::new(), &mut ui_state);
    let (cmds, focused) = run_ui(Vec::new(), &mut ui_state);
    assert!(cmds.is_empty());
    assert!(
        focused,
        "name field should own keyboard focus when the dialog opens"
    );

    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let (cmds, _) = run_ui(vec![enter], &mut ui_state);
    assert_eq!(
        cmds,
        vec![EditorUiCommand::from(PresetCmd::SavePresetAs {
            new_name: "Garden Cafe".to_owned(),
        })]
    );
    assert!(!ui_state.modals.save_as_modal.open);
}

#[test]
fn save_as_dialog_releases_focus_on_esc_and_refocuses_when_reopened() {
    let (_tmp, repo, session) = setup_test_session("save_as_esc_focus");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.open_save_as_modal("Garden Cafe");

    let mut run_ui = |events: Vec<egui::Event>, ui_state: &mut EditorUiState| {
        let mut cmds = Vec::new();
        let _ = ctx.run(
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
                    frame_index: 1,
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
                crate::ui::editor::app_modals::draw_modals(egui_ctx, ui_state, &data, &mut cmds);
            },
        );
        ctx.memory(|m| m.focused().is_some())
    };

    let _ = run_ui(Vec::new(), &mut ui_state);
    assert!(run_ui(Vec::new(), &mut ui_state));

    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = run_ui(vec![esc], &mut ui_state);
    assert!(
        !run_ui(Vec::new(), &mut ui_state),
        "Esc should blur the name field without autofocus grabbing it back"
    );

    assert!(ui_state.dismiss_top_modal());
    assert!(!ui_state.modals.save_as_modal.open);
    ui_state.open_save_as_modal("Garden Cafe");
    let _ = run_ui(Vec::new(), &mut ui_state);
    assert!(
        run_ui(Vec::new(), &mut ui_state),
        "reopening the dialog should focus the name field again"
    );
}

#[test]
fn coach_lines_follow_rebound_and_unbound_keys() {
    use crate::keybinds::{KeyBindings, KeyCombo, ShortcutAction};
    use crate::ui::editor::coach_card::{coach_lines, move_keys_label};

    let mut kb = KeyBindings::default();
    assert_eq!(move_keys_label(&kb), "W A S D");
    let lines = coach_lines(&kb, UiLanguage::En);
    assert!(lines[0].contains("W A S D"), "{}", lines[0]);
    assert!(lines[2].contains(&kb.label(ShortcutAction::ToggleCatalogDrawer)));

    kb.assign(ShortcutAction::CameraForward, KeyCombo::bare(b'I' as u16));
    kb.clear_action(ShortcutAction::ToggleCatalogDrawer);
    for action in [
        ShortcutAction::CameraLeft,
        ShortcutAction::CameraBackward,
        ShortcutAction::CameraRight,
    ] {
        kb.clear_action(action);
    }
    assert_eq!(move_keys_label(&kb), "I");
    let lines = coach_lines(&kb, UiLanguage::En);
    assert!(lines[0].contains('I'));
    assert_eq!(lines[2], UiLanguage::En.t("coach.catalog_no_key"));
    for line in &lines {
        assert!(!line.contains('{'), "unfilled placeholder in {line}");
    }
}

#[test]
fn coach_card_shows_until_got_it_and_then_asks_to_remember() {
    let (_tmp, repo, session) = setup_test_session("coach_card");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.prefs.show_controls_hint = true;
    let got_it = UiLanguage::En.t("coach.got_it");

    let mut frame = |events: Vec<egui::Event>, idx: u64, ui_state: &mut EditorUiState| {
        run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events,
                frame_index: idx,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            ui_state,
        )
    };
    let _ = frame(Vec::new(), 1, &mut ui_state);
    let (shapes, cmds) = frame(Vec::new(), 2, &mut ui_state);
    assert!(cmds.is_empty());
    let texts = collect_rendered_texts(&shapes);
    let (_, button_rect, _) = texts
        .iter()
        .find(|(t, _, _)| t == got_it)
        .expect("coach card should be visible");
    let target = button_rect.center();

    let (_, cmds) = frame(click_events_at(target), 3, &mut ui_state);
    assert_eq!(
        cmds,
        vec![EditorUiCommand::from(
            crate::ui::editor::SettingsCmd::DismissControlsHint
        )]
    );
    assert!(!ui_state.prefs.show_controls_hint);

    let (shapes, _) = frame(Vec::new(), 4, &mut ui_state);
    assert!(
        !collect_rendered_texts(&shapes)
            .iter()
            .any(|(t, _, _)| t == got_it),
        "coach card should be gone after Got it"
    );
}

#[test]
fn multi_inspector_distribute_label_does_not_clip_or_overlap_axis_buttons() {
    let (_tmp, repo, mut session) = setup_test_session("multi_distribute_label");
    let mut ids = Vec::new();
    for i in 0..3u64 {
        let (id, _) = session
            .spawn_object(
                10 + i as u16,
                1010 + i as u32,
                Transform3D {
                    pos: [i as f32, 0.0, 0.0],
                    rotation_rad: 0.0,
                },
                100 + i,
            )
            .expect("spawn");
        ids.push(id);
    }
    session.select(&ids, SelectionMode::Replace, true);

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    for lang in [UiLanguage::Ko, UiLanguage::Ja, UiLanguage::En] {
        for font_px in [14.0f32, 20.0] {
            let egui_ctx = egui::Context::default();
            egui_ctx.set_fonts(fonts.clone());
            let mut ui_state = EditorUiState::new();
            ui_state.prefs.ui_lang = lang;
            ui_state.set_font_size_px(font_px);

            let mut frame = |events: Vec<egui::Event>, idx: u64, ui_state: &mut EditorUiState| {
                run_workspace_test_frame(
                    &egui_ctx,
                    WorkspaceTestFrame {
                        screen,
                        events,
                        frame_index: idx,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        status_toast: None,
                        session: &session,
                        repo: &repo,
                        catalog_state: &catalog_state,
                    },
                    &mut atlas,
                    ui_state,
                )
            };

            let _ = frame(Vec::new(), 1, &mut ui_state);
            let (shapes, _) = frame(Vec::new(), 2, &mut ui_state);
            let texts = collect_rendered_texts(&shapes);
            let header = lang.t("inspector.align_distribute_mirror");
            let (_, header_rect, _) = texts
                .iter()
                .find(|(t, _, _)| t == header)
                .unwrap_or_else(|| panic!("missing header {header:?} for {lang:?}"));
            let click_pos = header_rect.center();

            let _ = frame(click_events_at(click_pos), 3, &mut ui_state);
            let (shapes, _) = frame(Vec::new(), 4, &mut ui_state);
            let tag = format!("multi_adm lang={lang:?} px={font_px:.0}");
            check_clipped_shapes_for_overflow(&shapes, screen, &tag);

            let texts = collect_rendered_texts(&shapes);
            let dist_lbl = lang.t("inspector.distribute_label");
            let (_, dist_rect, dist_clip) = texts
                .iter()
                .find(|(t, _, _)| t == dist_lbl)
                .unwrap_or_else(|| panic!("{tag}: missing distribute label {dist_lbl:?}"));
            assert!(
                dist_rect.right() <= dist_clip.right() + 0.5,
                "{tag}: distribute label clipped ({:.1} > {:.1})",
                dist_rect.right(),
                dist_clip.right()
            );
            let x_on_row = texts
                .iter()
                .filter(|(t, r, _)| {
                    t == "X"
                        && (r.center().y - dist_rect.center().y).abs() < 12.0
                        && r.left() > dist_rect.left()
                })
                .map(|(_, r, _)| *r)
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .unwrap_or_else(|| panic!("{tag}: missing X button on distribute row"));
            assert!(
                dist_rect.right() < x_on_row.left(),
                "{tag}: distribute label overlaps X button ({:.1} >= {:.1})",
                dist_rect.right(),
                x_on_row.left()
            );
        }
    }
}

#[test]
fn quit_confirm_modal_stays_compact_on_wide_viewport() {
    let (_tmp, repo, session) = setup_test_session("quit_modal_compact");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.modals.quit_confirm_open = true;

    let mut run_frame = || {
        ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |egui_ctx| {
                let mut cmds = Vec::new();
                let data = EditorUiContext {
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
                crate::ui::editor::app_modals::draw_modals(
                    egui_ctx,
                    &mut ui_state,
                    &data,
                    &mut cmds,
                );
            },
        )
    };
    let _ = run_frame();
    let out = run_frame();
    let texts = collect_rendered_texts(&out.shapes);
    let title = UiLanguage::Ko.t("presets.quit_modal_title");
    let confirm = UiLanguage::Ko.t("presets.quit_confirm");
    let (_, title_rect, _) = texts
        .iter()
        .find(|(t, _, _)| t == title)
        .expect("quit modal title");
    let (_, confirm_rect, _) = texts
        .iter()
        .find(|(t, _, _)| t == confirm)
        .expect("quit confirm button");
    let span = confirm_rect.right() - title_rect.left();
    assert!(
        span <= 340.0,
        "quit modal stretched too wide on 1600px viewport: {span:.1}px"
    );
}

#[test]
fn ghost_placement_temporarily_hides_and_restores_bottom_dock() {
    let mut state = EditorUiState::new();
    state.select_bottom_tab(BottomDockTab::Catalog);
    assert!(state.dock.bottom_dock_open);

    // Arming a ghost from an open bottom dock hides it and remembers to reopen it.
    state.hide_bottom_dock_for_ghost();
    assert!(!state.dock.bottom_dock_open);
    assert!(state.dock.restore_bottom_dock_after_ghost);

    // Completing or cancelling placement reopens it once.
    state.restore_bottom_dock_after_ghost();
    assert!(state.dock.bottom_dock_open);
    assert!(!state.dock.restore_bottom_dock_after_ghost);
    state.dock.bottom_dock_open = false;
    state.restore_bottom_dock_after_ghost();
    assert!(!state.dock.bottom_dock_open);

    // If the dock was closed before placement, restore leaves it closed.
    state.hide_bottom_dock_for_ghost();
    assert!(!state.dock.bottom_dock_open);
    state.restore_bottom_dock_after_ghost();
    assert!(!state.dock.bottom_dock_open);

    // Manually opening another bottom tab or clearing scene targets cancels pending restore.
    state.select_bottom_tab(BottomDockTab::Designs);
    state.hide_bottom_dock_for_ghost();
    assert!(state.dock.restore_bottom_dock_after_ghost);
    state.clear_scene_targets();
    assert!(!state.dock.restore_bottom_dock_after_ghost);
    state.restore_bottom_dock_after_ghost();
    assert!(!state.dock.bottom_dock_open);
}

#[test]
fn discover_fonts_reports_missing_cjk_status_and_accepts_custom_folder_fonts() {
    use crate::ui::discover_fonts_from_dirs;

    let tmp = TempRepoDir::new("font_discovery");
    let sys_dir = tmp.0.join("sys_fonts");
    let custom_dir = tmp.0.join("custom_fonts");
    std::fs::create_dir_all(&sys_dir).unwrap();
    std::fs::create_dir_all(&custom_dir).unwrap();

    let missing = discover_fonts_from_dirs(
        std::slice::from_ref(&sys_dir),
        std::slice::from_ref(&custom_dir),
    );
    let status_missing = missing.status();
    assert!(!status_missing.has_korean_system_font);
    assert!(!status_missing.has_japanese_system_font);
    assert_eq!(status_missing.custom_font_count, 0);
    assert!(status_missing.missing_for_language(UiLanguage::Ko));
    assert!(status_missing.missing_for_language(UiLanguage::Ja));
    assert!(!status_missing.missing_for_language(UiLanguage::En));

    // Any valid non-empty .ttf/.otf file in the user fonts/ folder satisfies fallback status.
    std::fs::write(custom_dir.join("NotoSansCJK.ttf"), b"fake-ttf-bytes").unwrap();
    let with_custom = discover_fonts_from_dirs(&[sys_dir], &[custom_dir]);
    let status_custom = with_custom.status();
    assert_eq!(status_custom.custom_font_count, 1);
    assert!(!status_custom.missing_for_language(UiLanguage::Ko));
    assert!(!status_custom.missing_for_language(UiLanguage::Ja));
}

#[test]
fn coach_card_allows_choosing_mouse_wheel_mode() {
    use crate::settings::WheelMode;

    let (_tmp, repo, session) = setup_test_session("coach_card_wheel");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;
    ui_state.prefs.show_controls_hint = true;
    ui_state.prefs.wheel_mode = WheelMode::FlySpeed;

    let dolly_lbl = UiLanguage::En.t("options.camera.wheel_dolly");
    let mut frame = |events: Vec<egui::Event>, idx: u64, ui_state: &mut EditorUiState| {
        run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events,
                frame_index: idx,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                status_toast: None,
                session: &session,
                repo: &repo,
                catalog_state: &catalog_state,
            },
            &mut atlas,
            ui_state,
        )
    };
    let _ = frame(Vec::new(), 1, &mut ui_state);
    let (shapes, _) = frame(Vec::new(), 2, &mut ui_state);
    let dolly_pos = collect_rendered_texts(&shapes)
        .iter()
        .find(|(t, _, _)| t == dolly_lbl)
        .expect("coach card wheel dolly choice visible")
        .1
        .center();

    use crate::ui::editor::SettingsCmd;

    let (_, cmds) = frame(click_events_at(dolly_pos), 3, &mut ui_state);
    assert_eq!(ui_state.prefs.wheel_mode, WheelMode::Dolly);
    assert!(ui_state.prefs.show_controls_hint);
    assert!(
        cmds.contains(&EditorUiCommand::Settings(SettingsCmd::SetWheelMode(
            WheelMode::Dolly,
        )))
    );
}
