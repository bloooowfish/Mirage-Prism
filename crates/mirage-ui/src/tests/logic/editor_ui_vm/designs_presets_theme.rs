use super::*;

#[test]
fn all_vector_icons_paint_cleanly() {
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(256.0, 256.0));
    let all_icons = [
        IconKind::Undo,
        IconKind::Redo,
        IconKind::ChevronUp,
        IconKind::ChevronDown,
        IconKind::ChevronLeft,
        IconKind::ChevronRight,
        IconKind::Close,
        IconKind::Eye,
        IconKind::EyeOff,
        IconKind::Lock,
        IconKind::Unlock,
        IconKind::Pin,
        IconKind::PinActive,
        IconKind::Sun,
        IconKind::Ungroup,
        IconKind::Check,
        IconKind::NoDye,
        IconKind::HudHide,
        IconKind::Star,
        IconKind::StarOutline,
        IconKind::Gear,
        IconKind::Search,
        IconKind::Outliner,
        IconKind::Fixtures,
        IconKind::Presets,
        IconKind::Designs,
        IconKind::WallSnap,
        IconKind::RoleStructure,
        IconKind::RoleWindowsDrapes,
        IconKind::RoleLighting,
        IconKind::RoleSeatingBeds,
        IconKind::RoleTablesStorage,
        IconKind::RoleNatureGreenery,
        IconKind::RoleWallFabric,
        IconKind::RoleFoodProps,
        IconKind::RoleFunctionalNpc,
        IconKind::RoleYardStructure,
        IconKind::RoleYardWaterStone,
        IconKind::RoleYardDecor,
        IconKind::RoleYardUtility,
        IconKind::Trash,
        IconKind::Focus,
        IconKind::Duplicate,
        IconKind::DropToFloor,
        IconKind::RotateLeft,
        IconKind::RotateRight,
        IconKind::MoreHoriz,
        IconKind::Sort,
        IconKind::Export,
        IconKind::Import,
        IconKind::Reset,
        IconKind::Palette,
        IconKind::Sparkle,
        IconKind::Info,
        IconKind::Group,
        IconKind::Warning,
    ];
    for role in CatalogRole::ALL {
        assert!(all_icons.contains(&role_icon_kind(role)));
    }
    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::new(8.0, 8.0), Vec2::splat(16.0));
                for kind in all_icons {
                    paint_icon(ui.painter(), rect, kind, Color32::WHITE);
                }
            });
        },
    );
    assert!(!out.shapes.is_empty());
}

pub(in crate::tests::logic) fn sample_design_summaries() -> Vec<DesignSummary> {
    vec![
        DesignSummary {
            id: PresetId::new("cozy-loft").expect("valid"),
            name: "Cozy Loft Fireplace".to_owned(),
            scope: ZoneScope::Interior,
            item_count: 6,
            preview_catalog_ids: vec![10, 20, 30, 40],
            updated_at_unix: 1_700_000_010,
        },
        DesignSummary {
            id: PresetId::new("tea-table").expect("valid"),
            name: "다실 테이블 세트".to_owned(),
            scope: ZoneScope::Interior,
            item_count: 3,
            preview_catalog_ids: vec![10, 20],
            updated_at_unix: 1_700_000_005,
        },
    ]
}

#[test]
fn designs_drawer_crud_ui_zero_clip() {
    let (_tmp, repo, mut session) = setup_test_session("designs_crud_ui");
    let (id1, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 100)
        .expect("spawn 1");
    let (id2, _) = session
        .spawn_object(
            20,
            1020,
            Transform3D {
                pos: [1.0, 0.0, 0.5],
                rotation_rad: 0.0,
            },
            101,
        )
        .expect("spawn 2");
    session.select(&[id1, id2], SelectionMode::Replace, true);

    let sample_designs = sample_design_summaries();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();

    let mut prompt_state = EditorUiState::new();
    prompt_state.open_save_design_prompt();
    assert!(prompt_state.dock.bottom_dock_open);
    assert_eq!(prompt_state.dock.bottom_tab, BottomDockTab::Designs);
    assert!(prompt_state.designs.focus_new_name);

    for lang in UiLanguage::ALL {
        for font_px in [14.0f32, 20.0] {
            let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 340.0));
            for populated in [false, true] {
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts.clone());
                let mut ui_state = EditorUiState::new();
                ui_state.prefs.ui_lang = lang;
                ui_state.set_font_size_px(font_px);
                if populated {
                    ui_state.designs.rename_id = Some(sample_designs[0].id.clone());
                    ui_state.designs.rename_buffer = sample_designs[0].name.clone();
                    ui_state.designs.confirm_delete_id = Some(sample_designs[1].id.clone());
                }
                let designs_slice: &[DesignSummary] = if populated { &sample_designs } else { &[] };
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(container),
                        ..Default::default()
                    },
                    |egui_ctx| {
                        crate::ui::apply_editor_visuals(egui_ctx);
                        apply_font_size_to_context(egui_ctx, font_px);
                        let mut data = EditorUiContext {
                            session: &session,
                            repo: &repo,
                            designs: designs_slice,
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
                        let mut cmds = Vec::new();
                        egui::CentralPanel::default().show(egui_ctx, |ui| {
                            draw_designs_drawer(ui, &mut ui_state, &mut data, &mut cmds);
                        });
                    },
                );
                let tag = format!("designs pop={populated} px={font_px:.0} lang={lang:?}");
                check_clipped_shapes_for_overflow(&out.shapes, container, &tag);
            }
        }
    }
}

#[test]
fn designs_drawer_import_button_emits_command_even_without_selection() {
    use crate::ui::editor::designs_drawer::draw_designs_drawer;

    let (_tmp, repo, mut session) = setup_test_session("designs_import_btn");
    session.selection.clear();
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let fonts = build_ui_font_definitions();
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts);
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);
    let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 260.0));

    let run_once = |ui_st: &mut EditorUiState,
                    atl: &mut IconAtlasCache,
                    events: Vec<egui::Event>|
     -> Vec<EditorUiCommand> {
        let mut cmds = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(container),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, 14.0);
                let mut data = EditorUiContext {
                    session: &session,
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
                    draw_designs_drawer(ui, ui_st, &mut data, &mut cmds);
                });
            },
        );
        cmds
    };

    let _ = run_once(&mut ui_state, &mut atlas, Vec::new());
    let y = 18.0;
    let mut emitted = false;
    let mut x = 220.0;
    while x < 700.0 {
        let pos = Pos2::new(x, y);
        let cmds = run_once(
            &mut ui_state,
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
        if cmds.contains(&EditorUiCommand::Design(DesignCmd::ImportCustomDesigns)) {
            emitted = true;
            break;
        }
        x += 12.0;
    }
    assert!(emitted, "expected ImportCustomDesigns click emission");
}

#[test]
fn theme_tokens_and_sizing_contract() {
    use crate::ui::editor::theme::{self, Thumb};

    for (actual, expected) in [
        (theme::sp::XS, 2.0),
        (theme::sp::S, 4.0),
        (theme::sp::M, 6.0),
        (theme::sp::L, 8.0),
        (theme::sp::XL, 12.0),
    ] {
        assert_eq!(actual, expected);
    }
    assert_eq!(
        (
            theme::radius::CTRL,
            theme::radius::CARD,
            theme::radius::SHELL
        ),
        (3, 4, 6)
    );

    for (color, expected_alpha) in [
        (theme::GLASS_HUD_BG, 224),
        (theme::GLASS_OVERLAY_BG, 236),
        (theme::GLASS_SECTION_BG, 10),
        (theme::GLASS_INPUT_BG, 225),
        (theme::GLASS_INPUT_HOVER_BG, 240),
        (theme::GLASS_INPUT_STROKE, 96),
        (theme::GLASS_BORDER, 56),
        (theme::GLASS_HAIRLINE, 20),
        (theme::GLASS_ROW_HOVER, 14),
        (theme::GLASS_DANGER_BG, 228),
        (theme::GLASS_FILL_SUBTLE, 13),
        (theme::GLASS_FILL_HOVER, 26),
        (theme::GLASS_FILL_PRESSED, 36),
        (theme::GLASS_ACCENT_TINT, 46),
        (theme::GLASS_ACCENT_TINT_HOVER, 64),
        (theme::GLASS_DANGER_TINT, 30),
        (theme::GLASS_DANGER_TINT_HOVER, 52),
        (theme::GLASS_DANGER_TINT_PRESSED, 70),
    ] {
        assert_eq!(color.a(), expected_alpha);
    }
    assert_eq!(theme::GLASS_PANEL_BG, theme::GLASS_HUD_BG);
    assert_eq!(
        theme::hud_bg_with_opacity(crate::settings::DEFAULT_PANEL_OPACITY),
        theme::GLASS_HUD_BG
    );

    assert_ne!(theme::GLASS_TEXT, theme::GLASS_TEXT_DIM);
    assert_ne!(theme::GLASS_TEXT_DIM, theme::GLASS_MUTED);
    assert_ne!(theme::GLASS_MUTED, theme::GLASS_DISABLED);
    assert_eq!(theme::GLASS_WARN_TEXT, Color32::from_rgb(240, 150, 110));
    assert_eq!(theme::GLASS_DANGER_TEXT, Color32::from_rgb(255, 198, 198));
    assert_eq!(
        (theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z),
        (
            Color32::from_rgb(240, 108, 108),
            Color32::from_rgb(108, 216, 138),
            Color32::from_rgb(104, 176, 248),
        )
    );

    assert_eq!(
        (
            theme::thumb(Thumb::Row),
            theme::thumb(Thumb::Card),
            theme::thumb(Thumb::Tile),
        ),
        (16.0, 24.0, 44.0)
    );
}

#[test]
fn theme_frames_and_control_height_contract() {
    use crate::ui::editor::theme;

    let shell = theme::shell_frame();
    assert_eq!(shell.fill, theme::GLASS_HUD_BG);
    assert_eq!(
        shell.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let overlay = theme::overlay_frame();
    assert_eq!(overlay.fill, theme::GLASS_OVERLAY_BG);
    assert_eq!(
        overlay.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let section = theme::section_frame();
    assert_eq!(section.fill, theme::GLASS_SECTION_BG);
    assert_eq!(section.stroke, egui::Stroke::NONE);
    assert_eq!(
        section.corner_radius,
        egui::CornerRadius::same(theme::radius::CARD)
    );

    let selected = theme::selected_section_frame();
    assert_eq!(selected.fill, theme::GLASS_ACCENT_TINT);
    assert_eq!(selected.stroke, egui::Stroke::NONE);

    let banner = theme::banner_frame(theme::GLASS_AMBER);
    assert_eq!(banner.fill, theme::GLASS_BAR_BG);
    assert_eq!(banner.stroke.color, theme::GLASS_AMBER);

    let modal = theme::modal_frame();
    assert_eq!(
        modal.corner_radius,
        egui::CornerRadius::same(theme::radius::SHELL)
    );

    let ctx = egui::Context::default();
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
            ..Default::default()
        },
        |egui_ctx| {
            egui::CentralPanel::default().show(egui_ctx, |ui| {
                apply_panel_compact_style(ui.style_mut(), DEFAULT_FONT_SIZE_PX);
                let ch = theme::control_h(ui);
                assert!((18.0..=24.0).contains(&ch));
                assert_eq!(theme::row_h(ui), (ch + 2.0).round());
                assert_eq!(theme::icon_btn_side(ui), ch);
            });
        },
    );
}

#[test]
fn theme_shared_widgets_render_and_interact_cleanly() {
    use crate::ui::editor::theme::{self, ButtonTone};

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 420.0));
    let mut seg_val = 0u8;
    let run_pass = |seg_val: &mut u8, events: Vec<egui::Event>| {
        let mut changed = false;
        let mut seg_target = Pos2::ZERO;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    apply_panel_compact_style(ui.style_mut(), DEFAULT_FONT_SIZE_PX);
                    theme::shell_frame().show(ui, |ui| {
                        let seg_resp = ui.scope(|ui| {
                            theme::segmented(
                                ui,
                                seg_val,
                                &[
                                    (0u8, "Alpha", "First"),
                                    (1u8, "Beta", "Second"),
                                    (2u8, "Gamma", "Third"),
                                ],
                            )
                        });
                        changed = seg_resp.inner;
                        seg_target = seg_resp.response.rect.center();

                        theme::section_header(ui, Some(IconKind::Info), "Theme Section", |ui| {
                            let _ = theme::icon_btn(
                                ui,
                                IconKind::Trash,
                                ButtonTone::Danger,
                                true,
                                "Delete",
                            );
                        });
                        theme::hairline(ui);
                        theme::section_frame().show(ui, |ui| {
                            let b1 =
                                theme::toned_button(ui, "Primary", ButtonTone::Primary, true, true);
                            let b2 = theme::toned_button(
                                ui,
                                "Secondary",
                                ButtonTone::Secondary,
                                false,
                                true,
                            );
                            let b3 =
                                theme::toned_button(ui, "Ghost", ButtonTone::Ghost, false, true);
                            let b4 =
                                theme::toned_button(ui, "Danger", ButtonTone::Danger, false, false);
                            theme::paint_left_accent_bar(
                                ui.painter(),
                                b1.rect,
                                theme::GLASS_ACCENT,
                            );
                            assert!(theme::hover_row_visible(ui, b2.rect, true));
                            assert!(!theme::hover_row_visible(ui, b3.rect, false));
                            assert!(b1.sense.senses_click());
                            assert!(!b4.sense.senses_click());
                        });

                        let _ = theme::swatch_chip(
                            ui,
                            Color32::from_rgb(180, 90, 60),
                            false,
                            true,
                            18.0,
                        );
                        let _ = theme::swatch_chip(ui, Color32::TRANSPARENT, true, false, 18.0);

                        theme::labeled_row(ui, "Offset", 60.0, |ui, width| {
                            theme::apply_recessed_input_visuals(ui);
                            assert_eq!(ui.visuals().widgets.hovered.expansion, 0.0);
                            assert_eq!(ui.visuals().widgets.active.expansion, 0.0);
                            assert_eq!(
                                ui.visuals().widgets.hovered.bg_stroke.color,
                                theme::GLASS_BTN_STROKE
                            );
                            assert_eq!(
                                ui.visuals().widgets.active.bg_stroke.color,
                                theme::GLASS_ACCENT
                            );
                            let mut text = String::from("0.25");
                            ui.add(egui::TextEdit::singleline(&mut text).desired_width(width));
                        });

                        assert!(!theme::empty_state(
                            ui,
                            IconKind::Search,
                            "Nothing here",
                            Some("Clear")
                        ));
                    });
                });
            },
        );
        (out, changed, seg_target)
    };

    let (_, changed_init, seg_target) = run_pass(&mut seg_val, Vec::new());
    assert!(!changed_init);

    // Click second segment ("Beta")
    let (out, changed, _) = run_pass(
        &mut seg_val,
        vec![
            egui::Event::PointerMoved(seg_target),
            egui::Event::PointerButton {
                pos: seg_target,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: seg_target,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(changed);
    assert_eq!(seg_val, 1);
    assert!(!out.shapes.is_empty());
}

#[test]
fn preset_menu_keeps_shortcuts_out_of_labels() {
    use crate::keybinds::{KeyBindings, KeyCombo, ShortcutAction};
    use crate::ui::editor::top_bar::{
        PresetMenuAction, PresetMenuRow, preset_menu_rows, shopping_menu_entries,
    };
    let defaults = KeyBindings::default();
    for lang in [UiLanguage::Ko, UiLanguage::En, UiLanguage::Ja] {
        let rows = preset_menu_rows(lang, &defaults);
        assert_eq!(rows.len(), 13);
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, PresetMenuRow::Separator))
                .count(),
            3
        );
        for row in &rows {
            if let PresetMenuRow::Action {
                action,
                label,
                shortcut,
            } = row
            {
                assert!(
                    !label.contains("Ctrl"),
                    "{lang:?}: shortcut leaked into label {label:?}"
                );
                assert!(
                    !label.to_ascii_lowercase().contains("world.db"),
                    "{lang:?}: unexpected world.db menu option {label:?}"
                );
                assert!(shortcut.is_empty() || shortcut.starts_with("Ctrl+"));
                if *action == PresetMenuAction::Open {
                    assert_eq!(shortcut, "Ctrl+O");
                }
                if *action == PresetMenuAction::Settings {
                    assert_eq!(shortcut, "Ctrl+,");
                }
            }
        }
        let sub = shopping_menu_entries(lang);
        assert_eq!(sub.len(), 3);
        assert_eq!(sub[0].0, PresetMenuAction::ShoppingTeamcraft);
        assert_eq!(sub[1].0, PresetMenuAction::ShoppingHtml);
        assert_eq!(sub[2].0, PresetMenuAction::ShoppingText);
    }
    let mut custom = defaults;
    custom.assign(ShortcutAction::OpenSettings, KeyCombo::ctrl(b'P' as u16));
    let rows = preset_menu_rows(UiLanguage::En, &custom);
    let settings_shortcut = rows.iter().find_map(|row| match row {
        PresetMenuRow::Action {
            action: PresetMenuAction::Settings,
            shortcut,
            ..
        } => Some(shortcut.as_str()),
        _ => None,
    });
    assert_eq!(settings_shortcut, Some("Ctrl+P"));
}

#[test]
fn preset_menu_shopping_submenu_expands_and_emits_export_command() {
    use crate::ui::editor::{PresetCmd, ShoppingListFormat};

    let (_tmp, repo, session) = setup_test_session("preset_menu_shopping_sub");
    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::En;

    let mut frame = |events: Vec<egui::Event>, idx: u64| {
        run_workspace_test_frame(
            &ctx,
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
            &mut ui_state,
        )
    };

    let _ = frame(Vec::new(), 1);
    let (shapes, _) = frame(Vec::new(), 2);
    let preset_name = session.document.meta.name.clone();
    let title_pos = collect_rendered_texts(&shapes)
        .iter()
        .find(|(t, _, _)| t == &preset_name)
        .expect("preset title button visible")
        .1
        .center();
    let _ = frame(click_events_at(title_pos), 3);
    let (shapes, _) = frame(Vec::new(), 4);
    let shopping_lbl = UiLanguage::En.t("topbar.menu.shopping_list");
    let teamcraft_lbl = UiLanguage::En.t("topbar.menu.shopping_teamcraft");
    let texts = collect_rendered_texts(&shapes);
    assert!(
        !texts.iter().any(|(t, _, _)| t == teamcraft_lbl),
        "shopping submenu should start collapsed"
    );
    let submenu_pos = texts
        .iter()
        .find(|(t, _, _)| t == shopping_lbl)
        .expect("Shopping List submenu row visible")
        .1
        .center();

    let (_, cmds) = frame(click_events_at(submenu_pos), 5);
    assert!(cmds.is_empty());
    let (shapes, _) = frame(Vec::new(), 6);
    let teamcraft_pos = collect_rendered_texts(&shapes)
        .iter()
        .find(|(t, _, _)| t == teamcraft_lbl)
        .expect("Teamcraft item visible after expanding submenu")
        .1
        .center();

    let (_, cmds) = frame(click_events_at(teamcraft_pos), 7);
    assert!(
        cmds.contains(&EditorUiCommand::Preset(PresetCmd::ExportShoppingList {
            format: ShoppingListFormat::Teamcraft,
        }))
    );
}

#[test]
fn presets_drawer_import_button_emits_json_import_directly() {
    use crate::ui::editor::presets_drawer::draw_presets_drawer;
    let (_tmp, repo, session) = setup_test_session("presets-import");
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(crate::ui::build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(360.0, 640.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let mut frame_texts = Vec::new();
    let mut import_pos = None;
    let out1 = egui_ctx.run(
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
                show_snap_grid: true,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            let mut commands = Vec::new();
            egui::CentralPanel::default().show(ctx, |ui| {
                draw_presets_drawer(ui, &mut ui_state, &data, &mut commands);
            });
            let _ = &mut data;
        },
    );
    for clipped in &out1.shapes {
        if let egui::Shape::Text(text) = &clipped.shape {
            let s = text.galley.text();
            if s == "가져오기" {
                import_pos = Some(text.visual_bounding_rect().center());
            }
            frame_texts.push(s.to_owned());
        }
    }
    assert!(
        !frame_texts.iter().any(|t| t.contains("world.db")),
        "unexpected world.db text in presets drawer: {frame_texts:?}"
    );
    let click_pos = import_pos.expect("import button text rendered");
    let mut commands = Vec::new();
    let click_events = |pressed| {
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for pressed in [true, false] {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: click_events(pressed),
                ..Default::default()
            },
            |ctx| {
                let data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: &mut atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 2,
                    mode: WorkspaceMode::Edit,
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
                egui::CentralPanel::default().show(ctx, |ui| {
                    draw_presets_drawer(ui, &mut ui_state, &data, &mut commands);
                });
            },
        );
    }
    assert_eq!(
        commands,
        vec![EditorUiCommand::Preset(PresetCmd::ImportJsonFile)]
    );
}

#[test]
fn quick_no_assets_left_rail_presets_button_and_card_double_click_open() {
    use crate::ui::editor::presets_drawer::draw_presets_drawer;
    let (_tmp, mut repo, session) = setup_test_session("presets-rail-dbl");
    let second = repo
        .create_blank(
            "Second Preset".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            1_700_000_005,
        )
        .unwrap();
    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(crate::ui::build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let (_, hud) = run_dock_layout_measured(
        &egui_ctx,
        screen,
        &mut ui_state,
        &session,
        &repo,
        &mut atlas,
        1,
    );
    let rail = hud.category_rail.expect("category rail");
    let rail_presets_pos = Pos2::new(rail.center().x, rail.top() + 109.0);
    for (idx, pressed) in [true, false].into_iter().enumerate() {
        let _ = run_workspace_test_frame(
            &egui_ctx,
            WorkspaceTestFrame {
                screen,
                events: vec![
                    egui::Event::PointerMoved(rail_presets_pos),
                    egui::Event::PointerButton {
                        pos: rail_presets_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                frame_index: 2 + idx as u64,
                mode: WorkspaceMode::Edit,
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
    assert!(ui_state.dock.bottom_dock_open);
    assert_eq!(ui_state.dock.bottom_tab, BottomDockTab::Presets);

    let drawer_screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 520.0));
    let mut meta_pos = None;
    let mut run_drawer =
        |time: f64, events: Vec<egui::Event>, commands: &mut Vec<EditorUiCommand>| {
            egui_ctx.run(
                RawInput {
                    screen_rect: Some(drawer_screen),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    let data = EditorUiContext {
                        session: &session,
                        repo: &repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: None,
                        catalog_state: &catalog_state,
                        icon_atlas: &mut atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: 5,
                        mode: WorkspaceMode::Edit,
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
                    egui::CentralPanel::default().show(ctx, |ui| {
                        draw_presets_drawer(ui, &mut ui_state, &data, commands);
                    });
                },
            )
        };

    let mut init_cmds = Vec::new();
    let out = run_drawer(1.0, Vec::new(), &mut init_cmds);
    let mut card_top_y = None;
    for clipped in &out.shapes {
        if let egui::Shape::Text(text) = &clipped.shape {
            let s = text.galley.text();
            if s.contains("Second Preset") {
                card_top_y = Some(text.visual_bounding_rect().bottom());
            } else if s.contains("안갯빛 마을")
                && let Some(top_y) = card_top_y
                && text.visual_bounding_rect().top() >= top_y
            {
                meta_pos = Some(text.visual_bounding_rect().center());
                break;
            }
        }
    }
    let hit_pos = meta_pos.expect("second preset card meta line rendered");
    let click_at = |pressed: bool| {
        vec![
            egui::Event::PointerMoved(hit_pos),
            egui::Event::PointerButton {
                pos: hit_pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };

    // Single click on card body must NOT open preset.
    let mut single_cmds = Vec::new();
    run_drawer(1.10, click_at(true), &mut single_cmds);
    run_drawer(1.11, click_at(false), &mut single_cmds);
    assert!(
        single_cmds.is_empty(),
        "single click must not open: {single_cmds:?}"
    );

    // Second click within double-click window opens preset even from meta line area.
    let mut dbl_cmds = Vec::new();
    run_drawer(1.20, click_at(true), &mut dbl_cmds);
    run_drawer(1.21, click_at(false), &mut dbl_cmds);
    assert_eq!(
        dbl_cmds,
        vec![EditorUiCommand::Preset(PresetCmd::OpenPreset(
            second.meta.id
        ))]
    );
}

#[test]
fn muted_text_and_input_stroke_keep_accessible_contrast_at_min_opacity() {
    use crate::ui::editor::theme::{
        GLASS_INPUT_BG, GLASS_INPUT_STROKE, GLASS_MUTED, hud_bg_with_opacity,
    };

    fn composite_over(fg: egui::Color32, bg: [f32; 3]) -> [f32; 3] {
        let a = f32::from(fg.a()) / 255.0;
        let unpremul = |c: u8| {
            if fg.a() == 0 {
                0.0
            } else {
                (f32::from(c) / 255.0) / a
            }
        };
        let fg_rgb = [unpremul(fg.r()), unpremul(fg.g()), unpremul(fg.b())];
        [
            fg_rgb[0] * a + bg[0] * (1.0 - a),
            fg_rgb[1] * a + bg[1] * (1.0 - a),
            fg_rgb[2] * a + bg[2] * (1.0 - a),
        ]
    }
    fn rel_lum(rgb: [f32; 3]) -> f32 {
        let ch = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
    }
    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (la, lb) = (rel_lum(a), rel_lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    let min_panel_over_white = composite_over(hud_bg_with_opacity(0.65), [1.0, 1.0, 1.0]);
    let muted_over_min = composite_over(GLASS_MUTED, min_panel_over_white);
    let muted_ratio = contrast(muted_over_min, min_panel_over_white);
    assert!(
        muted_ratio >= 3.0,
        "GLASS_MUTED contrast on 65% panel over white too low: {muted_ratio:.2}:1"
    );

    let input_bg_dark = composite_over(GLASS_INPUT_BG, [0.0, 0.0, 0.0]);
    let stroke_over_input = composite_over(GLASS_INPUT_STROKE, input_bg_dark);
    let stroke_ratio = contrast(stroke_over_input, input_bg_dark);
    assert!(
        stroke_ratio >= 3.0,
        "GLASS_INPUT_STROKE contrast over GLASS_INPUT_BG too low: {stroke_ratio:.2}:1"
    );
}
