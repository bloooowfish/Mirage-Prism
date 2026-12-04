use super::*;

#[test]
fn interactive_switch_toggle_uses_alt_state_and_one_slot_trigger() {
    use crate::catalog::types::{SgbSwitchSpec, SpecialBehavior, SwitchPolarity};
    use crate::ui::editor::inspector_panel::{
        binary_switch_button_state, next_binary_switch_state,
    };

    let off_to_on = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OffToOn,
    };
    assert_eq!(next_binary_switch_state(0, off_to_on), 2);
    assert_eq!(next_binary_switch_state(2, off_to_on), 0);
    assert_eq!(next_binary_switch_state(1, off_to_on), 2);
    assert_eq!(
        binary_switch_button_state(0, off_to_on, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(2, off_to_on, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    let on_to_off_holo = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OnToOff,
    };
    assert_eq!(
        binary_switch_button_state(0, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(1, on_to_off_holo, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    let on_to_off_lamp = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OnToOff,
    };
    assert_eq!(next_binary_switch_state(0, on_to_off_lamp), 1);
    assert_eq!(next_binary_switch_state(1, on_to_off_lamp), 0);
    assert_eq!(next_binary_switch_state(2, on_to_off_lamp), 1);
    assert_eq!(
        binary_switch_button_state(0, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );
    assert_eq!(
        binary_switch_button_state(1, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_off", false)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_lamp, SpecialBehavior::None),
        ("inspector.switch_state_on", true)
    );

    assert_eq!(
        binary_switch_button_state(0, on_to_off_holo, SpecialBehavior::Food),
        ("inspector.switch_state_default", false)
    );
    assert_eq!(
        binary_switch_button_state(2, on_to_off_holo, SpecialBehavior::Food),
        ("inspector.switch_state_empty", true)
    );

    let toggle = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::Toggle,
    };
    assert_eq!(
        binary_switch_button_state(0, toggle, SpecialBehavior::None),
        ("inspector.switch_state_default", false)
    );
    assert_eq!(
        binary_switch_button_state(2, toggle, SpecialBehavior::None),
        ("inspector.switch_state_alt", true)
    );

    let one_slot = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::OffToOn,
    };
    assert_eq!(next_binary_switch_state(0, one_slot), 1);
    assert_eq!(next_binary_switch_state(1, one_slot), 0);
    assert_eq!(next_binary_switch_state(2, one_slot), 1);

    let door_ctrl = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::ClosedToOpen,
    };
    assert_eq!(next_binary_switch_state(0, door_ctrl), 1);
    assert_eq!(next_binary_switch_state(1, door_ctrl), 0);
    assert_eq!(
        binary_switch_button_state(0, door_ctrl, SpecialBehavior::None),
        ("inspector.switch_state_closed", false)
    );
    assert_eq!(
        binary_switch_button_state(1, door_ctrl, SpecialBehavior::None),
        ("inspector.switch_state_open", true)
    );

    let door_tl = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [2, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::ClosedToOpen,
    };
    assert_eq!(next_binary_switch_state(0, door_tl), 2);
    assert_eq!(next_binary_switch_state(2, door_tl), 0);
    assert_eq!(
        binary_switch_button_state(0, door_tl, SpecialBehavior::None),
        ("inspector.switch_state_closed", false)
    );
    assert_eq!(
        binary_switch_button_state(2, door_tl, SpecialBehavior::None),
        ("inspector.switch_state_open", true)
    );
}

#[test]
fn group_action_buttons_and_viewport_drill_down_match_selection_states() {
    use crate::ui::editor::inspector_panel::{GroupActionButtons, group_action_buttons};
    use mirage_housing::editor::selection::{SelectionGroupSummary, SelectionState};

    let (_tmp, _repo, mut session) = setup_test_session("grp_ui");
    let mut ids = Vec::new();
    for i in 0..5u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                900 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .expect("spawn");
        ids.push(id);
    }
    let [a1, a2, b1, b2, free] = [ids[0], ids[1], ids[2], ids[3], ids[4]];
    session.select(&[a1, a2], SelectionMode::Replace, true);
    session.group_selected("A".into(), 10).unwrap();
    session.select(&[b1, b2], SelectionMode::Replace, true);
    session.group_selected("B".into(), 11).unwrap();

    let scope = session.active_scope();
    let btns = |doc: &mirage_housing::editor::document::PresetDocument, sel: &[ObjectId], multi| {
        let s = SelectionGroupSummary::from_selection(doc, scope, sel);
        group_action_buttons(&s, multi)
    };
    assert_eq!(
        btns(&session.document, &[free], false),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: None
        }
    );
    assert_eq!(
        btns(&session.document, &[b1, free], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2], true),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1], false),
        GroupActionButtons {
            group_tip_key: None,
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2, free], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, a2, b1, b2], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.ungroup_selection_tip"),
        }
    );
    assert_eq!(
        btns(&session.document, &[a1, b1], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.merge_group_selection_tip"),
            ungroup_tip_key: Some("inspector.detach_from_group_tip"),
        }
    );

    // Viewport selection never drills down (`drill_down = false` always expands full root group);
    // Outliner selection (`drill_down = true`) can still select an individual member.
    session.selection.clear();
    assert_eq!(
        SelectionState::expand_with_groups(&session.document, scope, &[a1], false),
        vec![a1, a2]
    );
    session.select(&[a1], SelectionMode::Replace, false);
    assert_eq!(session.selection.ordered_ids(), &[a1, a2]);
    session.select(&[a1], SelectionMode::Replace, true);
    assert_eq!(session.selection.ordered_ids(), &[a1]);
    assert_eq!(
        SelectionState::expand_with_groups(&session.document, scope, &[a2], false),
        vec![a2, a1]
    );

    // Ungrouped multi-select & orphan group_id fallback.
    let orphan_gid = GroupId::new(999).expect("non-zero");
    session.document.interior.furniture[4].group_id = Some(orphan_gid);
    let (free2, _) = session
        .spawn_object(6, 906, Transform3D::default(), 12)
        .unwrap();
    assert_eq!(
        btns(&session.document, &[free, free2], true),
        GroupActionButtons {
            group_tip_key: Some("inspector.group_selection_tip"),
            ungroup_tip_key: None,
        }
    );
}

fn run_single_inspector_pass(
    ctx: &egui::Context,
    session: &EditorSession,
    repo: &PresetRepository,
    catalog: Option<&HousingCatalog>,
    ui_state: &mut EditorUiState,
    auto_attach_wall_mounted: bool,
    events: Vec<egui::Event>,
) -> (Vec<EditorUiCommand>, Vec<(String, Rect, Rect)>) {
    let inner = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(260.0, 420.0));
    let catalog_state = CatalogLoadState::Idle;
    let mut atlas = IconAtlasCache::new();
    let mut cmds = Vec::new();
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 500.0))),
            events,
            ..Default::default()
        },
        |egui_ctx| {
            apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
            let mut data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog,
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
                auto_attach_wall_mounted,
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
                crate::ui::editor::apply_panel_compact_style(
                    child.style_mut(),
                    ui_state.prefs.font_size_px,
                );
                draw_inspector_panel(&mut child, ui_state, &mut data, &mut cmds);
            });
        },
    );
    (cmds, collect_rendered_texts(&out.shapes))
}

#[test]
fn inspector_collapse_button_toggles_body_without_hiding_outliner() {
    let (_tmp, repo, mut session) = setup_test_session("inspector_collapse");
    let (id, _) = session
        .spawn_object(10, 10_010, Transform3D::default(), 10)
        .unwrap();
    session.select(&[id], SelectionMode::Replace, true);

    let egui_ctx = egui::Context::default();
    egui_ctx.set_fonts(build_ui_font_definitions());
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);
    let mut atlas = IconAtlasCache::new();

    let open_hud = run_hud_with_debug_frames(
        &egui_ctx,
        screen,
        &mut ui_state,
        &session,
        &repo,
        &mut atlas,
    );
    let open_out = open_hud.outliner_card.expect("outliner visible");
    let open_insp = open_hud.inspector_card.expect("inspector visible");

    // Collapse button sits first in right_to_left Sides header (far right of header row).
    let catalog_state = CatalogLoadState::Idle;
    let click_hud = |pos: Pos2, ui_st: &mut EditorUiState, atl: &mut IconAtlasCache| {
        let _ = egui_ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events: vec![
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
                ..Default::default()
            },
            |ctx| {
                crate::ui::apply_editor_visuals(ctx);
                apply_font_size_to_context(ctx, ui_st.prefs.font_size_px);
                let mut data = EditorUiContext {
                    session: &session,
                    repo: &repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: None,
                    catalog_state: &catalog_state,
                    icon_atlas: atl,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index: 3,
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
                let _ = draw_floating_hud_measured(ctx, ui_st, &mut data, &mut cmds, |_| {}, None);
            },
        );
    };

    for dx in [18.0f32, 24.0, 14.0, 28.0] {
        if ui_state.dock.inspector_collapsed {
            break;
        }
        click_hud(
            Pos2::new(open_insp.right() - dx, open_insp.top() + 20.0),
            &mut ui_state,
            &mut atlas,
        );
    }
    assert!(ui_state.dock.inspector_collapsed && !ui_state.dock.inspector_pinned);

    let col_hud = run_hud_with_debug_frames(
        &egui_ctx,
        screen,
        &mut ui_state,
        &session,
        &repo,
        &mut atlas,
    );
    let col_out = col_hud.outliner_card.expect("outliner remains visible");
    let col_insp = col_hud
        .inspector_card
        .expect("collapsed inspector header visible");
    assert!((col_out.height() - open_out.height()).abs() < 0.5);
    assert!(col_insp.height() < open_insp.height() - 40.0);

    for dx in [18.0f32, 24.0, 14.0, 28.0] {
        if !ui_state.dock.inspector_collapsed {
            break;
        }
        click_hud(
            Pos2::new(col_insp.right() - dx, col_insp.top() + 20.0),
            &mut ui_state,
            &mut atlas,
        );
    }
    assert!(!ui_state.dock.inspector_collapsed);
}

#[test]
fn inspector_wall_snap_toggle_only_shown_for_wall_mounted_and_emits_global_command() {
    let mut wall_entry = mock_furniture_entry(51, "Flagstone Steps");
    wall_entry.item_id = 36_100;
    wall_entry.category = PlacementCategory::WallMounted;
    let mut floor_entry = mock_furniture_entry(52, "Blank Partition");
    floor_entry.item_id = 36_200;
    floor_entry.category = PlacementCategory::Floor;
    let catalog =
        HousingCatalog::from_furniture_and_pile_limits(vec![wall_entry, floor_entry], vec![]);

    let (_tmp, repo, mut session) = setup_test_session("inspector_wall_snap");
    let (wall_id, _) = session
        .spawn_object(51, 36_100, Transform3D::default(), 1)
        .unwrap();
    let (floor_id, _) = session
        .spawn_object(52, 36_200, Transform3D::default(), 2)
        .unwrap();

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);

    // Select wall-mounted item and click top-right wall-snap toggle while currently ON.
    session.select(&[wall_id], SelectionMode::Replace, true);
    let _ = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );

    let mut emitted_off = false;
    'scan_wall: for y in (42..80).step_by(4) {
        for x in (225..265).step_by(4) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                true,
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
            if cmds.iter().any(|c| {
                matches!(
                    c,
                    EditorUiCommand::Workspace(WorkspaceCmd::SetAutoAttachWallMounted(false))
                )
            }) {
                emitted_off = true;
                break 'scan_wall;
            }
        }
    }
    assert!(
        emitted_off,
        "clicking wall-snap button should emit SetAutoAttachWallMounted(false)"
    );

    // Clicking again while OFF must re-enable it.
    let mut emitted_on = false;
    for y in (42..80).step_by(4) {
        for x in (225..265).step_by(4) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                false,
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
            if cmds.iter().any(|c| {
                matches!(
                    c,
                    EditorUiCommand::Workspace(WorkspaceCmd::SetAutoAttachWallMounted(true))
                )
            }) {
                emitted_on = true;
            }
        }
    }
    assert!(
        emitted_on,
        "clicking wall-snap button while OFF should emit SetAutoAttachWallMounted(true)"
    );

    // For a Floor item, scanning that top-right corner must never emit SetAutoAttachWallMounted.
    session.select(&[floor_id], SelectionMode::Replace, true);
    for y in (42..80).step_by(6) {
        for x in (225..265).step_by(6) {
            let pos = Pos2::new(x as f32, y as f32);
            let (cmds, _) = run_single_inspector_pass(
                &ctx,
                &session,
                &repo,
                Some(&catalog),
                &mut ui_state,
                true,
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
            assert!(
                !cmds.iter().any(|c| matches!(
                    c,
                    EditorUiCommand::Workspace(WorkspaceCmd::SetAutoAttachWallMounted(_))
                )),
                "floor item must not render wall-snap quick toggle"
            );
        }
    }
}

#[test]
fn inspector_header_displays_unique_item_id_and_official_korean_categories() {
    let mut e_wall = mock_furniture_entry(10, "Flagstone Steps");
    e_wall.item_id = 38_123;
    e_wall.category = PlacementCategory::WallMounted;

    let mut e_floor = mock_furniture_entry(11, "Blank Partition");
    e_floor.item_id = 10_011;
    e_floor.category = PlacementCategory::Floor;

    let mut e_tabletop = mock_furniture_entry(12, "Chronometer");
    e_tabletop.item_id = 28_456;
    e_tabletop.category = PlacementCategory::Tabletop;

    let mut e_rug = mock_furniture_entry(13, "Hope Rug");
    e_rug.item_id = 28_789;
    e_rug.category = PlacementCategory::Rug;

    let mut e_yard = mock_furniture_entry(14, "Stone Lantern");
    e_yard.domain = ZoneScope::Exterior;
    e_yard.item_id = 29_001;
    e_yard.category = PlacementCategory::OutdoorFurnishing;

    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![e_wall, e_floor, e_tabletop, e_rug, e_yard],
        vec![],
    );

    let (_tmp, repo, mut session) = setup_test_session("inspector_item_id");
    let (id_wall, _) = session
        .spawn_object(10, 38_123, Transform3D::default(), 1)
        .unwrap();
    // Spawn with item_id == 0 to verify fallback to catalog entry.item_id.
    let (id_floor, _) = session
        .spawn_object(11, 0, Transform3D::default(), 2)
        .unwrap();
    let (id_tabletop, _) = session
        .spawn_object(12, 28_456, Transform3D::default(), 3)
        .unwrap();
    let (id_rug, _) = session
        .spawn_object(13, 28_789, Transform3D::default(), 4)
        .unwrap();
    let _ = session.switch_active_scope(ZoneScope::Exterior);
    let (id_yard, _) = session
        .spawn_object(14, 29_001, Transform3D::default(), 5)
        .unwrap();

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;
    ui_state.set_font_size_px(14.0);

    let _ = session.switch_active_scope(ZoneScope::Interior);
    for (id, expected) in [
        (id_wall, "#38123 · 가구(벽걸이)"),
        (id_floor, "#10011 · 가구"),
        (id_tabletop, "#28456 · 가구(탁상)"),
        (id_rug, "#28789 · 가구(깔개)"),
    ] {
        session.select(&[id], SelectionMode::Replace, true);
        let (_, texts) = run_single_inspector_pass(
            &ctx,
            &session,
            &repo,
            Some(&catalog),
            &mut ui_state,
            true,
            Vec::new(),
        );
        assert!(
            texts.iter().any(|(t, _, _)| t == expected),
            "expected caption `{expected}`, got {:?}",
            texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
        );
    }

    let _ = session.switch_active_scope(ZoneScope::Exterior);
    session.select(&[id_yard], SelectionMode::Replace, true);
    let (_, texts) = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );
    assert!(
        texts.iter().any(|(t, _, _)| t == "#29001 · 조경물"),
        "expected outdoor caption `#29001 · 조경물`, got {:?}",
        texts.iter().map(|(t, _, _)| t.as_str()).collect::<Vec<_>>()
    );
}

#[test]
fn single_selection_omits_save_design_button_while_multi_selection_keeps_it() {
    let (_tmp, repo, mut session) = setup_test_session("save_design_vis");
    let (id1, _) = session
        .spawn_object(1, 10_001, Transform3D::default(), 0)
        .unwrap();
    let (id2, _) = session
        .spawn_object(2, 10_002, Transform3D::default(), 0)
        .unwrap();

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    session.select(&[id1], SelectionMode::Replace, true);
    let (_, single_texts) =
        run_single_inspector_pass(&ctx, &session, &repo, None, &mut ui_state, true, Vec::new());
    assert!(
        !single_texts.iter().any(|(t, _, _)| t == "디자인 저장"),
        "single-selection inspector must omit Save Design button"
    );
    assert!(
        single_texts.iter().any(|(t, _, _)| t == "위치 · 회전"),
        "single-selection inspector must keep transform section"
    );

    session.select(&[id1, id2], SelectionMode::Replace, true);
    let (_, multi_texts) =
        run_single_inspector_pass(&ctx, &session, &repo, None, &mut ui_state, true, Vec::new());
    assert!(
        multi_texts.iter().any(|(t, _, _)| t == "디자인 저장"),
        "multi-selection inspector must keep Save Design button"
    );
}

#[test]
fn multi_inspector_delete_excludes_locked_and_absolute_mode_shows_mixed_or_sets_axis() {
    use crate::ui::editor::{MultiTransformMode, TransformCmd};

    let (_tmp, repo, mut session) = setup_test_session("multi_abs_delete");
    let (id1, _) = session
        .spawn_object(
            1,
            10_001,
            Transform3D {
                pos: [1.0, 0.25, 0.0],
                rotation_rad: 0.0,
            },
            0,
        )
        .unwrap();
    let (id2, _) = session
        .spawn_object(
            2,
            10_002,
            Transform3D {
                pos: [1.0, 1.5, 0.0],
                rotation_rad: 0.0,
            },
            1,
        )
        .unwrap();
    let (id3, _) = session
        .spawn_object(
            3,
            10_003,
            Transform3D {
                pos: [2.0, 2.0, 0.0],
                rotation_rad: 0.0,
            },
            2,
        )
        .unwrap();
    session.document.interior.furniture[2].locked = true;
    session.select(&[id1, id2, id3], SelectionMode::Replace, true);

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    let (_, rel_texts) =
        run_single_inspector_pass(&ctx, &session, &repo, None, &mut ui_state, true, Vec::new());
    // 3 selected with 1 locked -> trash count badge shows 2 (not 3).
    assert!(
        rel_texts.iter().any(|(t, _, _)| t == "2") && !rel_texts.iter().any(|(t, _, _)| t == "3"),
        "multi-inspector delete badge must show unlocked count (2): {:?}",
        rel_texts
            .iter()
            .map(|(t, _, _)| t.as_str())
            .collect::<Vec<_>>()
    );

    let abs_btn_pos = rel_texts
        .iter()
        .find(|(t, _, _)| t == "절대값")
        .map(|(_, r, _)| r.center())
        .expect("Absolute mode toggle rendered");
    let click_at = |p: Pos2| {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let _ = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        None,
        &mut ui_state,
        true,
        click_at(abs_btn_pos),
    );
    assert_eq!(
        ui_state.inspector.multi_transform_mode,
        MultiTransformMode::Absolute
    );

    let (_, abs_texts) =
        run_single_inspector_pass(&ctx, &session, &repo, None, &mut ui_state, true, Vec::new());
    assert!(
        abs_texts.iter().any(|(t, _, _)| t == "혼합"),
        "differing Y axes in Absolute mode must display Mixed"
    );
    // X is shared across unlocked id1 & id2 (1.000), while locked id3 (2.0) is excluded.
    assert!(
        abs_texts.iter().any(|(t, _, _)| t == "1.000"),
        "shared X among unlocked items should display 1.000: {:?}",
        abs_texts
            .iter()
            .map(|(t, _, _)| t.as_str())
            .collect::<Vec<_>>()
    );

    // Clicking Mixed cell and entering 1.0 emits SetSelectedAxis { axis: Axis::Y, value: 1.0 }.
    let mixed_rect = abs_texts
        .iter()
        .find(|(t, _, _)| t == "혼합")
        .map(|(_, r, _)| *r)
        .expect("Mixed Y cell rendered");
    let _ = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        None,
        &mut ui_state,
        true,
        click_at(mixed_rect.center()),
    );
    let (edit_cmds, _) = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        None,
        &mut ui_state,
        true,
        vec![
            egui::Event::Text("1.0".to_owned()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(
        edit_cmds.iter().any(|c| matches!(
            c,
            EditorUiCommand::Transform(TransformCmd::SetSelectedAxis {
                axis: mirage_housing::editor::transforms::Axis::Y,
                value,
            }) if (*value - 1.0).abs() < 1e-4
        )),
        "entering 1.0 in Absolute Y cell must emit SetSelectedAxis: {edit_cmds:?}"
    );
}

#[test]
fn multi_inspector_batch_dye_ignores_undyeable_in_shared_stain_and_shows_notes() {
    let mut dyeable_entry = mock_furniture_entry(1, "Dyeable Chair");
    dyeable_entry.dye_count = 1;
    let mut fixed_a = mock_furniture_entry(2, "Fixed Statue A");
    fixed_a.dye_count = 0;
    let mut fixed_b = mock_furniture_entry(3, "Fixed Statue B");
    fixed_b.dye_count = 0;

    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![dyeable_entry, fixed_a, fixed_b],
        vec![],
    );
    catalog.add_test_stain(StainEntry {
        id: 17,
        shade: 1,
        sub_order: 1,
        item_id: 5740,
        srgb: [40, 40, 45],
        linear_rgb: [0.02, 0.02, 0.025],
        is_metallic: false,
        is_housing_applicable: true,
        name: "Coal Black".to_owned(),
        alias_name: "Soot Black".to_owned(),
        name_folded: fold_text("Coal Black"),
        alias_folded: fold_text("Soot Black"),
        chosung: String::new(),
    });

    let (_tmp, repo, mut session) = setup_test_session("multi_batch_dye_undyeable");
    let (id_dye, _) = session
        .spawn_object(1, 101, Transform3D::default(), 10)
        .unwrap();
    let (id_fix_a, _) = session
        .spawn_object(2, 102, Transform3D::default(), 11)
        .unwrap();
    let (id_fix_b, _) = session
        .spawn_object(3, 103, Transform3D::default(), 12)
        .unwrap();
    session.document.interior.furniture[0].stain = 17;

    let ctx = egui::Context::default();
    ctx.set_fonts(build_ui_font_definitions());
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = UiLanguage::Ko;

    // Case 1: Mixed dyeable (stain=17) + non-dyeable (stain=0) -> shows Soot Black (not Mixed) + partial note.
    session.select(&[id_dye, id_fix_a], SelectionMode::Replace, true);
    let _ = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );
    let (_, mixed_texts) = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );
    assert!(
        mixed_texts.iter().any(|(t, _, _)| t == "Coal Black"),
        "shared stain must ignore non-dyeable items: {mixed_texts:?}"
    );
    assert!(
        !mixed_texts.iter().any(|(t, _, _)| t == "혼합"),
        "non-dyeable item with stain=0 must not turn dye trigger into Mixed"
    );
    let expected_partial = UiLanguage::Ko.tf(
        "inspector.batch_dye_partial_note",
        &[("dyeable", "1"), ("skipped", "1")],
    );
    assert!(
        mixed_texts.iter().any(|(t, _, _)| t == &expected_partial),
        "missing partial batch dye note `{expected_partial}` in {mixed_texts:?}"
    );

    // Case 2: Only non-dyeable items selected -> displays unsupported message instead of picker.
    session.select(&[id_fix_a, id_fix_b], SelectionMode::Replace, true);
    let (_, fixed_texts) = run_single_inspector_pass(
        &ctx,
        &session,
        &repo,
        Some(&catalog),
        &mut ui_state,
        true,
        Vec::new(),
    );
    let expected_none = UiLanguage::Ko.t("inspector.batch_dye_none_supported");
    assert!(
        fixed_texts.iter().any(|(t, _, _)| t == expected_none),
        "expected unsupported message `{expected_none}`, got {fixed_texts:?}"
    );
}
