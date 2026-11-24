use egui::{CornerRadius, PopupCloseBehavior, RichText, Stroke, Vec2};

use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::scene::ids::ZoneScope;
use crate::window::arbitration::{EditTool, WorkspaceMode};

use super::icons::{
    IconKind, dropdown_label_button, dropdown_title_button, icon_button, icon_text_button,
    selectable_icon_button,
};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER,
    GLASS_DANGER, GLASS_MUTED, GLASS_SOFT_ORANGE, GLASS_TEXT, LeftDrawerTab, PendingUnsavedAction,
    ShoppingListFormat, draw_font_size_controls, draw_ui_scale_controls, house_size_label,
};

const GRID_STEPS: [f32; 5] = [0.05, 0.1, 0.25, 0.5, 1.0];
const ANGLE_STEPS: [f32; 4] = [5.0, 15.0, 45.0, 90.0];

pub fn draw_top_bar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        draw_preset_menu(ui, state, data, commands);
        ui.separator();
        draw_history_buttons(ui, state.font_size_px, data, commands);
        ui.separator();
        draw_tool_and_snap_controls(ui, data, commands);
        if let Some(ghost) = data.active_ghost {
            ui.separator();
            draw_ghost_status_badge(ui, ghost.catalog_id as u16, data, commands);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            draw_view_mode_button(ui, state.font_size_px, commands);
            draw_right_dock_toggle_button(ui, state);
            draw_options_button(ui, state);
            draw_display_settings_popover(ui, state, data, commands);
            draw_quick_env_popover(ui, data, commands);
            ui.separator();
            draw_slot_counter(ui, data);
            ui.separator();
            draw_zone_pill(ui, data, commands);
        });
    });
}

fn draw_preset_menu(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let dirty = data.session.is_dirty();
    let name = &data.session.document.meta.name;
    let title = if dirty {
        format!("{name} *")
    } else {
        name.clone()
    };
    let title_color = if dirty { GLASS_AMBER } else { GLASS_TEXT };
    let popup_id = ui.make_persistent_id("mp_preset_menu_popup");
    let resp = dropdown_title_button(ui, &title, title_color, "프리셋 파일 메뉴");
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            draw_preset_menu_contents(ui, state, data, dirty, commands);
        },
    );

    let save_btn = egui::Button::new(RichText::new("저장").color(if dirty {
        GLASS_AMBER
    } else {
        GLASS_MUTED
    }))
    .stroke(Stroke::new(
        1.0,
        if dirty { GLASS_AMBER } else { GLASS_BORDER },
    ))
    .corner_radius(CornerRadius::same(5));
    if ui
        .add(save_btn)
        .on_hover_text("현재 프리셋 저장 (Ctrl+S)")
        .clicked()
    {
        commands.push(EditorUiCommand::SavePreset);
    }
}

fn draw_preset_menu_contents(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    dirty: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.set_min_width(210.0);
    if ui.button("새 프리셋...  (Ctrl+N)").clicked() {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::NewPreset);
        } else {
            let shell = &data.session.document.shell;
            state.open_new_preset_modal(shell.size, shell.district);
        }
    }
    if ui.button("프리셋 열기...  (Ctrl+1)").clicked() {
        ui.memory_mut(|m| m.close_popup());
        state.select_tab(LeftDrawerTab::Presets);
    }
    ui.separator();
    if ui.button("저장  (Ctrl+S)").clicked() {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::SavePreset);
    }
    if ui.button("다른 이름으로 저장...  (Ctrl+Shift+S)").clicked() {
        ui.memory_mut(|m| m.close_popup());
        state.open_save_as_modal(&data.session.document.meta.name);
    }
    if ui.button("현재 프리셋 복제").clicked() {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::DuplicatePreset(
            data.session.document.meta.id.clone(),
        ));
    }
    ui.separator();
    if ui.button("world.db 불러오기...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::ImportWorldDb);
        } else {
            commands.push(EditorUiCommand::BrowseWorldDbFile);
        }
    }
    if ui.button("JSON 가져오기...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::ImportJson);
        } else {
            commands.push(EditorUiCommand::ImportJsonFile);
        }
    }
    if ui.button("JSON 내보내기...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportJsonFile { preset_id: None });
    }
    ui.separator();
    if ui.button("쇼핑 리스트 내보내기 (CSV)...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Csv,
        });
    }
    if ui.button("쇼핑 리스트 내보내기 (Markdown)...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Markdown,
        });
    }
    ui.separator();
    if ui.button("설정...").clicked() {
        ui.memory_mut(|m| m.close_popup());
        state.options_modal_open = true;
    }
    if ui
        .button(RichText::new("종료").color(GLASS_DANGER))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::RequestExitApp);
    }
}

fn draw_history_buttons(
    ui: &mut egui::Ui,
    font_size_px: f32,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let hist = &data.session.history;
    let undo_tip = hist
        .undo_label()
        .map(|l| format!("실행 취소: {l} (Ctrl+Z)"))
        .unwrap_or_else(|| "실행 취소할 작업 없음 (Ctrl+Z)".to_owned());
    let redo_tip = hist
        .redo_label()
        .map(|l| format!("다시 실행: {l} (Ctrl+Y)"))
        .unwrap_or_else(|| "다시 실행할 작업 없음 (Ctrl+Y)".to_owned());
    let btn_h = (font_size_px + 8.0).round().max(22.0);
    let btn_size = Vec2::new((btn_h + 4.0).max(26.0), btn_h);

    if icon_button(
        ui,
        IconKind::Undo,
        btn_size,
        GLASS_TEXT,
        hist.can_undo(),
        &undo_tip,
    )
    .clicked()
    {
        commands.push(EditorUiCommand::Undo);
    }
    if icon_button(
        ui,
        IconKind::Redo,
        btn_size,
        GLASS_TEXT,
        hist.can_redo(),
        &redo_tip,
    )
    .clicked()
    {
        commands.push(EditorUiCommand::Redo);
    }
}

fn draw_tool_and_snap_controls(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let tools = [
        (EditTool::Select, "1 선택", "선택 · 마키 (1)"),
        (EditTool::Move, "2 이동", "이동 기즈모 (2)"),
        (EditTool::Rotate, "3 회전", "회전 기즈모 (3)"),
    ];
    for (tool, label, tip) in tools {
        let active = data.tool == tool;
        if ui
            .selectable_label(active, label)
            .on_hover_text(tip)
            .clicked()
        {
            commands.push(EditorUiCommand::SetTool(tool));
        }
    }

    ui.separator();
    let space_label = match data.coord_space {
        CoordSpace::World => "World",
        CoordSpace::Local => "Local",
    };
    if ui
        .selectable_label(data.coord_space == CoordSpace::Local, space_label)
        .on_hover_text("좌표계 전환: World <-> Local (X)")
        .clicked()
    {
        let next = match data.coord_space {
            CoordSpace::World => CoordSpace::Local,
            CoordSpace::Local => CoordSpace::World,
        };
        commands.push(EditorUiCommand::SetCoordSpace(next));
    }

    draw_grid_snap_popover(ui, data.snap, data.show_snap_grid, commands);
    draw_angle_snap_popover(ui, data.snap, commands);

    let float_label = if data.snap.free_float {
        "자유부양"
    } else {
        "표면스냅"
    };
    if ui
        .selectable_label(data.snap.free_float, float_label)
        .on_hover_text("배치 방식 전환: 자유부양 <-> 표면스냅 (V)")
        .clicked()
    {
        let mut next = data.snap;
        next.free_float = !next.free_float;
        commands.push(EditorUiCommand::SetSnapSettings(next));
    }
}

fn draw_grid_snap_popover(
    ui: &mut egui::Ui,
    snap: SnapSettings,
    show_snap_grid: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let label = match snap.grid_step {
        Some(step) => format!("그리드 {step}"),
        None => "그리드 Off".to_owned(),
    };
    let popup_id = ui.make_persistent_id("mp_grid_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.grid_step.is_some(),
        &label,
        "이동 그리드 스냅 간격 설정 (G)",
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(148.0);
            if ui
                .selectable_label(snap.grid_step.is_none(), "Off (자유 이동)")
                .clicked()
            {
                commands.push(EditorUiCommand::SetSnapSettings(SnapSettings {
                    grid_step: None,
                    ..snap
                }));
                ui.memory_mut(|m| m.close_popup());
            }
            for step in GRID_STEPS {
                let selected = snap.grid_step.is_some_and(|s| (s - step).abs() < 1e-4);
                if ui.selectable_label(selected, format!("{step}")).clicked() {
                    commands.push(EditorUiCommand::SetSnapSettings(SnapSettings {
                        grid_step: Some(step),
                        ..snap
                    }));
                    ui.memory_mut(|m| m.close_popup());
                }
            }
            ui.separator();
            let mut show = show_snap_grid;
            if ui.checkbox(&mut show, "뷰포트 그리드 표시").changed() {
                commands.push(EditorUiCommand::SetShowSnapGrid(show));
            }
        },
    );
}

fn draw_angle_snap_popover(
    ui: &mut egui::Ui,
    snap: SnapSettings,
    commands: &mut Vec<EditorUiCommand>,
) {
    let label = match snap.angle_step_deg {
        Some(deg) => format!("각도 {deg}°"),
        None => "각도 Off".to_owned(),
    };
    let popup_id = ui.make_persistent_id("mp_angle_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.angle_step_deg.is_some(),
        &label,
        "회전 각도 스냅 설정 (Shift+G)",
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(120.0);
            if ui
                .selectable_label(snap.angle_step_deg.is_none(), "Off (자유 회전)")
                .clicked()
            {
                commands.push(EditorUiCommand::SetSnapSettings(SnapSettings {
                    angle_step_deg: None,
                    ..snap
                }));
                ui.memory_mut(|m| m.close_popup());
            }
            for deg in ANGLE_STEPS {
                let selected = snap.angle_step_deg.is_some_and(|d| (d - deg).abs() < 1e-3);
                if ui.selectable_label(selected, format!("{deg}°")).clicked() {
                    commands.push(EditorUiCommand::SetSnapSettings(SnapSettings {
                        angle_step_deg: Some(deg),
                        ..snap
                    }));
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        },
    );
}

fn draw_ghost_status_badge(
    ui: &mut egui::Ui,
    catalog_id: u16,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let name = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, catalog_id))
        .map(|e| e.name.as_str())
        .unwrap_or("가구");
    ui.colored_label(GLASS_ACCENT, format!("배치중: {name}"));
    if ui.small_button("Esc").clicked() {
        commands.push(EditorUiCommand::CancelPlacementGhost);
    }
}

fn draw_zone_pill(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    ui.add_enabled(false, egui::Button::new("실외 (준비 중)").small())
        .on_disabled_hover_text("실외 마당 편집은 추후 업데이트 예정입니다.");
    if ui
        .selectable_label(scope == ZoneScope::Interior, "실내")
        .on_hover_text("실내 편집 구역")
        .clicked()
        && scope != ZoneScope::Interior
    {
        commands.push(EditorUiCommand::SetActiveScope(ZoneScope::Interior));
    }
}

fn draw_slot_counter(ui: &mut egui::Ui, data: &EditorUiContext<'_>) {
    let scope = data.session.active_scope();
    let status = data.session.budget_status(scope);
    let color = if status.over_limit {
        GLASS_SOFT_ORANGE
    } else if status.near_limit {
        GLASS_AMBER
    } else {
        GLASS_TEXT
    };
    let text = format!("{} / {}", status.used, status.limit);
    let size_name = house_size_label(data.session.document.shell.size);
    let mut tip = format!(
        "FFXIV 7.58 {size_name} 실내 배치 상한: {}개 (현재 {}개)\n시뮬레이터에서는 상한 초과 시에도 배치를 차단하지 않습니다.",
        status.limit, status.used
    );
    if status.hidden_count > 0 {
        tip.push_str(&format!("\n숨김 처리된 가구: {}개", status.hidden_count));
    }
    ui.label(RichText::new(text).strong().color(color))
        .on_hover_text(tip);
}

fn draw_quick_env_popover(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let et_min = (data.options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
    let et_h = (et_min / 60) % 24;
    let et_m = et_min % 60;
    let ui_bright = 5u8.saturating_sub(data.options.light_level.min(5));
    let label = format!("{et_h:02}:{et_m:02} · L{ui_bright}");

    let popup_id = ui.make_persistent_id("mp_quick_env_popup");
    let resp = icon_text_button(
        ui,
        false,
        IconKind::Sun,
        &label,
        GLASS_AMBER,
        "빠른 조명 · 시간 · 날씨 · 헬퍼 설정",
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            draw_quick_env_contents(ui, data, commands);
        },
    );
}

fn draw_display_settings_popover(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let label = format!("Aa {:.0}", state.font_size_px);
    let popup_id = ui.make_persistent_id("mp_display_settings_popup");
    let resp = icon_text_button(
        ui,
        false,
        IconKind::FontSize,
        &label,
        GLASS_TEXT,
        "글꼴 크기 · UI 배율 설정",
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(240.0);
            ui.strong("화면 표시 설정");
            ui.separator();
            draw_font_size_controls(ui, state, data.repo.root(), true);
            ui.separator();
            draw_ui_scale_controls(ui, state, data.repo.root(), commands);
        },
    );
}

fn draw_quick_env_contents(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.set_min_width(248.0);
    ui.strong("빠른 환경 설정");
    ui.separator();

    ui.add_enabled_ui(!data.env_locks.light_level, |ui| {
        let mut bright = 5u8.saturating_sub(data.options.light_level.min(5)) as i32;
        if ui
            .add(egui::Slider::new(&mut bright, 0..=5).text("실내 밝기 (L0..L5)"))
            .changed()
        {
            let next_level = (5 - bright.clamp(0, 5)) as u8;
            commands.push(EditorUiCommand::SetLightLevel(next_level));
        }
    });

    ui.add_enabled_ui(!data.env_locks.eorzea_time, |ui| {
        let mut hour = data.options.eorzea_hour.rem_euclid(24.0);
        if ui
            .add(
                egui::Slider::new(&mut hour, 0.0..=24.0)
                    .step_by(0.25)
                    .text("에오르제아 시간"),
            )
            .changed()
        {
            commands.push(EditorUiCommand::SetEorzeaHour(hour));
        }
        ui.horizontal(|ui| {
            for (lbl, hr) in [
                ("07:00", 7.0),
                ("12:00", 12.0),
                ("17:30", 17.5),
                ("00:00", 0.0),
            ] {
                if ui.small_button(lbl).clicked() {
                    commands.push(EditorUiCommand::SetEorzeaHour(hr));
                }
            }
        });
    });

    let weather_cat = data.weather_catalog;
    if weather_cat.zone_weathers.len() > 1 {
        ui.add_enabled_ui(!data.env_locks.weather, |ui| {
            let mut wid = data.options.weather_id;
            let mut changed = false;
            egui::ComboBox::from_id_salt("mp_quick_weather")
                .selected_text(weather_cat.label(wid))
                .show_ui(ui, |ui| {
                    for w in &weather_cat.zone_weathers {
                        if ui
                            .selectable_value(&mut wid, w.id, weather_cat.label(w.id))
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            if changed {
                commands.push(EditorUiCommand::SetWeatherId(wid));
            }
        });
    } else {
        ui.label(
            RichText::new(format!(
                "날씨: {}",
                weather_cat.label(data.options.weather_id)
            ))
            .small()
            .color(GLASS_MUTED),
        );
    }

    ui.separator();
    let mut light_helpers = data.show_light_helpers;
    if ui.checkbox(&mut light_helpers, "광원 헬퍼 표시").changed() {
        commands.push(EditorUiCommand::SetShowLightHelpers(light_helpers));
    }
    let mut snap_grid = data.show_snap_grid;
    if ui.checkbox(&mut snap_grid, "스냅 그리드 표시").changed() {
        commands.push(EditorUiCommand::SetShowSnapGrid(snap_grid));
    }
}

fn draw_options_button(ui: &mut egui::Ui, state: &mut EditorUiState) {
    if icon_text_button(
        ui,
        state.options_modal_open,
        IconKind::Gear,
        "설정",
        if state.options_modal_open {
            GLASS_ACCENT
        } else {
            GLASS_TEXT
        },
        "화면 · 그래픽 · 인터페이스 · 카메라 설정",
    )
    .clicked()
    {
        state.options_modal_open = !state.options_modal_open;
    }
}

fn draw_right_dock_toggle_button(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let btn_h = (state.font_size_px + 8.0).round().max(22.0);
    let btn_size = Vec2::new((btn_h + 4.0).max(26.0), btn_h);
    let tooltip = if state.right_dock_open {
        "우측 패널 접기 (Ctrl+3)"
    } else {
        "우측 패널 펼치기 (Ctrl+3)"
    };
    if selectable_icon_button(
        ui,
        state.right_dock_open,
        IconKind::PanelRight,
        btn_size,
        GLASS_TEXT,
        tooltip,
    )
    .clicked()
    {
        state.right_dock_open = !state.right_dock_open;
    }
}

fn draw_view_mode_button(
    ui: &mut egui::Ui,
    font_size_px: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let btn_h = (font_size_px + 8.0).round().max(22.0);
    let btn_size = Vec2::new((btn_h + 4.0).max(26.0), btn_h);
    if icon_button(
        ui,
        IconKind::HudHide,
        btn_size,
        GLASS_TEXT,
        true,
        "HUD 숨기기 / 표시 (Tab · Esc로 복귀)",
    )
    .clicked()
    {
        commands.push(EditorUiCommand::SetWorkspaceMode(WorkspaceMode::View));
    }
}
