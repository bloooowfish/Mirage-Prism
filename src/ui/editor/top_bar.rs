use egui::{CornerRadius, PopupCloseBehavior, RichText, Stroke, Vec2};

use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::scene::ids::ZoneScope;
use crate::window::arbitration::EditTool;

use super::icons::{IconKind, dropdown_label_button, dropdown_title_button, icon_button};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER,
    GLASS_BTN_BG, GLASS_BTN_STROKE, GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_MUTED,
    GLASS_SOFT_ORANGE, GLASS_TEXT, LeftDrawerTab, PendingUnsavedAction, ShoppingListFormat,
    house_size_label, rgba_glass,
};

const GRID_STEPS: [f32; 5] = [0.05, 0.1, 0.25, 0.5, 1.0];
const ANGLE_STEPS: [f32; 4] = [5.0, 15.0, 45.0, 90.0];

pub fn draw_floating_top_left_bar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    max_width: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let clamped_w = max_width.max(320.0);
    ui.set_max_width(clamped_w);
    let compact = state.font_size_px >= 17.0 && clamped_w < 1080.0;
    let effective_px = if compact {
        state.font_size_px.min(16.0)
    } else {
        state.font_size_px
    };
    let title_max_w = if compact {
        (clamped_w - 720.0).clamp(64.0, 124.0)
    } else {
        (clamped_w - 620.0).clamp(96.0, 172.0)
    };

    ui.scope(|ui| {
        if compact {
            super::apply_font_size_to_style(ui.style_mut(), effective_px);
            ui.spacing_mut().button_padding = Vec2::new(4.0, 2.0);
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = if compact { 3.0 } else { 5.0 };
            draw_preset_menu(ui, state, data, title_max_w, commands);
            draw_pill_divider(ui, effective_px);
            draw_history_buttons(ui, effective_px, data, commands);
            draw_pill_divider(ui, effective_px);
            draw_tool_and_snap_controls(ui, data, commands);
        });
    });
}

fn draw_pill_divider(ui: &mut egui::Ui, font_size_px: f32) {
    let h = (font_size_px + 2.0).clamp(14.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(5.0, h), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::Pos2::new(rect.center().x, rect.top() + 2.0),
            egui::Pos2::new(rect.center().x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );
}

fn draw_preset_menu(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    title_max_w: f32,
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
    let resp = dropdown_title_button(ui, &title, title_color, title_max_w, "프리셋 파일 메뉴");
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
        GLASS_TEXT
    }))
    .fill(GLASS_BTN_BG)
    .stroke(Stroke::new(
        1.0,
        if dirty { GLASS_AMBER } else { GLASS_BTN_STROKE },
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
    let btn_h = (font_size_px + 6.0).round().clamp(22.0, 28.0);
    let btn_size = Vec2::new((btn_h + 2.0).clamp(24.0, 30.0), btn_h);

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

    draw_pill_divider(ui, ui.text_style_height(&egui::TextStyle::Body));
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

pub(crate) fn draw_zone_pill(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let interior_active = scope == ZoneScope::Interior;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(7.0, 2.0);
        ui.spacing_mut().item_spacing.x = 4.0;

        // Right-to-left parent layout places `[실외]` flush-right and `[실내]` immediately to its left.
        let outdoor_btn = egui::Button::new(RichText::new("실외").small().color(GLASS_MUTED))
            .fill(rgba_glass(28, 34, 48, 150))
            .stroke(Stroke::new(1.0, rgba_glass(255, 255, 255, 34)))
            .corner_radius(CornerRadius::same(4))
            .small()
            .sense(egui::Sense::hover());
        ui.add(outdoor_btn)
            .on_hover_text("실외 마당 편집은 추후 업데이트 예정입니다.");

        let interior_text = if interior_active {
            RichText::new("실내").small().strong().color(GLASS_ACCENT)
        } else {
            RichText::new("실내").small().color(GLASS_TEXT)
        };
        let interior_btn = egui::Button::new(interior_text)
            .fill(if interior_active {
                GLASS_CARD_SELECTED
            } else {
                rgba_glass(28, 34, 48, 150)
            })
            .stroke(Stroke::new(
                1.0,
                if interior_active {
                    GLASS_ACCENT
                } else {
                    GLASS_BORDER
                },
            ))
            .corner_radius(CornerRadius::same(4))
            .small();
        if ui
            .add(interior_btn)
            .on_hover_text("실내 편집 구역")
            .clicked()
            && !interior_active
        {
            commands.push(EditorUiCommand::SetActiveScope(ZoneScope::Interior));
        }
    });
}

pub(crate) fn draw_slot_counter(ui: &mut egui::Ui, data: &EditorUiContext<'_>) {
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
    ui.label(RichText::new(text).small().strong().color(color))
        .on_hover_text(tip);
}
