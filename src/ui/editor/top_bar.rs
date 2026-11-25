use egui::{CornerRadius, PopupCloseBehavior, RichText, Stroke, Vec2};

use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::i18n::UiLanguage;
use crate::scene::ids::ZoneScope;
use crate::window::arbitration::EditTool;

use super::icons::{IconKind, dropdown_label_button, dropdown_title_button, icon_button};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER,
    GLASS_BTN_BG, GLASS_BTN_STROKE, GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT,
    LeftDrawerTab, PendingUnsavedAction, ShoppingListFormat, house_size_label, rgba_glass,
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
    let compact = (state.font_size_px >= 16.0 && clamped_w < 1120.0) || clamped_w < 900.0;
    let effective_px = if compact {
        state.font_size_px.min(14.5)
    } else {
        state.font_size_px
    };
    let title_max_w = if compact {
        (clamped_w - 720.0).clamp(64.0, 124.0)
    } else {
        (clamped_w - 640.0).clamp(88.0, 172.0)
    };
    let lang = state.ui_lang;

    ui.scope(|ui| {
        if compact {
            super::apply_font_size_to_style(ui.style_mut(), effective_px);
            ui.spacing_mut().button_padding = Vec2::new(4.0, 2.0);
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = if compact { 3.0 } else { 5.0 };
            draw_preset_menu(ui, state, data, title_max_w, commands);
            draw_pill_divider(ui, effective_px);
            draw_history_buttons(ui, effective_px, lang, data, commands);
            draw_pill_divider(ui, effective_px);
            draw_tool_and_snap_controls(ui, lang, data, commands);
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
    let lang = state.ui_lang;
    let dirty = data.session.is_dirty();
    let name = &data.session.document.meta.name;
    let title = if dirty {
        format!("{name} *")
    } else {
        name.clone()
    };
    let title_color = if dirty { GLASS_AMBER } else { GLASS_TEXT };
    let popup_id = ui.make_persistent_id("mp_preset_menu_popup");
    let resp = dropdown_title_button(
        ui,
        &title,
        title_color,
        title_max_w,
        lang.pick("프리셋 파일 메뉴", "Preset file menu", "プリセットメニュー"),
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
            draw_preset_menu_contents(ui, state, data, dirty, commands);
        },
    );

    let save_btn = egui::Button::new(
        RichText::new(lang.pick("저장", "Save", "保存")).color(if dirty {
            GLASS_AMBER
        } else {
            GLASS_TEXT
        }),
    )
    .fill(GLASS_BTN_BG)
    .stroke(Stroke::new(
        1.0,
        if dirty { GLASS_AMBER } else { GLASS_BTN_STROKE },
    ))
    .corner_radius(CornerRadius::same(5));
    if ui
        .add(save_btn)
        .on_hover_text(lang.pick(
            "현재 프리셋 저장 (Ctrl+S)",
            "Save current preset (Ctrl+S)",
            "現在のプリセットを保存 (Ctrl+S)",
        ))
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
    let lang = state.ui_lang;
    ui.set_min_width(210.0);
    if ui
        .button(lang.pick(
            "새 프리셋...  (Ctrl+N)",
            "New Preset...  (Ctrl+N)",
            "新規プリセット...  (Ctrl+N)",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::NewPreset);
        } else {
            let shell = &data.session.document.shell;
            state.open_new_preset_modal(shell.size, shell.district);
        }
    }
    if ui
        .button(lang.pick(
            "프리셋 열기...  (Ctrl+1)",
            "Open Preset...  (Ctrl+1)",
            "プリセットを開く...  (Ctrl+1)",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        state.select_tab(LeftDrawerTab::Presets);
    }
    ui.separator();
    if ui
        .button(lang.pick("저장  (Ctrl+S)", "Save  (Ctrl+S)", "保存  (Ctrl+S)"))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::SavePreset);
    }
    if ui
        .button(lang.pick(
            "다른 이름으로 저장...  (Ctrl+Shift+S)",
            "Save As...  (Ctrl+Shift+S)",
            "名前を付けて保存...  (Ctrl+Shift+S)",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        state.open_save_as_modal(&data.session.document.meta.name);
    }
    if ui
        .button(lang.pick(
            "현재 프리셋 복제",
            "Duplicate Preset",
            "現在のプリセットを複製",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::DuplicatePreset(
            data.session.document.meta.id.clone(),
        ));
    }
    ui.separator();
    if ui
        .button(lang.pick(
            "world.db 불러오기...",
            "Import from world.db...",
            "world.db から読込...",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::ImportWorldDb);
        } else {
            commands.push(EditorUiCommand::BrowseWorldDbFile);
        }
    }
    if ui
        .button(lang.pick("JSON 가져오기...", "Import JSON...", "JSON インポート..."))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        if dirty {
            state.prompt_unsaved(PendingUnsavedAction::ImportJson);
        } else {
            commands.push(EditorUiCommand::ImportJsonFile);
        }
    }
    if ui
        .button(lang.pick("JSON 내보내기...", "Export JSON...", "JSON エクスポート..."))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportJsonFile { preset_id: None });
    }
    ui.separator();
    if ui
        .button(lang.pick(
            "쇼핑 리스트 내보내기 (CSV)...",
            "Export Shopping List (CSV)...",
            "買物リスト出力 (CSV)...",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Csv,
        });
    }
    if ui
        .button(lang.pick(
            "쇼핑 리스트 내보내기 (Markdown)...",
            "Export Shopping List (Markdown)...",
            "買物リスト出力 (Markdown)...",
        ))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Markdown,
        });
    }
    ui.separator();
    if ui
        .button(lang.pick("설정...", "Settings...", "設定..."))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        state.options_modal_open = true;
    }
    if ui
        .button(RichText::new(lang.pick("종료", "Exit", "終了")).color(GLASS_DANGER))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        commands.push(EditorUiCommand::RequestExitApp);
    }
}

fn draw_history_buttons(
    ui: &mut egui::Ui,
    font_size_px: f32,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let hist = &data.session.history;
    let undo_prefix = lang.pick("실행 취소", "Undo", "元に戻す");
    let undo_empty = lang.pick(
        "실행 취소할 작업 없음 (Ctrl+Z)",
        "Nothing to undo (Ctrl+Z)",
        "元に戻す操作なし (Ctrl+Z)",
    );
    let redo_prefix = lang.pick("다시 실행", "Redo", "やり直し");
    let redo_empty = lang.pick(
        "다시 실행할 작업 없음 (Ctrl+Y)",
        "Nothing to redo (Ctrl+Y)",
        "やり直す操作なし (Ctrl+Y)",
    );
    let undo_tip = hist
        .undo_label()
        .map(|l| format!("{undo_prefix}: {l} (Ctrl+Z)"))
        .unwrap_or_else(|| undo_empty.to_owned());
    let redo_tip = hist
        .redo_label()
        .map(|l| format!("{redo_prefix}: {l} (Ctrl+Y)"))
        .unwrap_or_else(|| redo_empty.to_owned());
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
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let gizmo_on = data.tool != EditTool::Select;
    let gizmo_label = lang.pick("기즈모", "Gizmo", "ギズモ");
    let gizmo_tip = lang.pick(
        "통합 이동·회전 기즈모 표시/숨기기 (1)",
        "Toggle unified move/rotate gizmo (1)",
        "統合移動・回転ギズモの表示切替 (1)",
    );
    if ui
        .selectable_label(gizmo_on, gizmo_label)
        .on_hover_text(gizmo_tip)
        .clicked()
    {
        let next = if gizmo_on {
            EditTool::Select
        } else {
            EditTool::Move
        };
        commands.push(EditorUiCommand::SetTool(next));
    }

    draw_pill_divider(ui, ui.text_style_height(&egui::TextStyle::Body));
    let space_label = match data.coord_space {
        CoordSpace::World => "World",
        CoordSpace::Local => "Local",
    };
    if ui
        .selectable_label(data.coord_space == CoordSpace::Local, space_label)
        .on_hover_text(lang.pick(
            "좌표계 전환: World <-> Local (X)",
            "Toggle coordinate space: World <-> Local (X)",
            "座標系切替: World <-> Local (X)",
        ))
        .clicked()
    {
        let next = match data.coord_space {
            CoordSpace::World => CoordSpace::Local,
            CoordSpace::Local => CoordSpace::World,
        };
        commands.push(EditorUiCommand::SetCoordSpace(next));
    }

    draw_grid_snap_popover(ui, lang, data.snap, data.show_snap_grid, commands);
    draw_angle_snap_popover(ui, lang, data.snap, commands);
}

fn draw_grid_snap_popover(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    snap: SnapSettings,
    show_snap_grid: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let prefix = lang.pick("그리드", "Grid", "グリッド");
    let label = match snap.grid_step {
        Some(step) => format!("{prefix} {step}"),
        None => format!("{prefix} Off"),
    };
    let popup_id = ui.make_persistent_id("mp_grid_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.grid_step.is_some(),
        &label,
        lang.pick(
            "이동 그리드 스냅 간격 설정 (G)",
            "Grid snap interval (G)",
            "移動グリッドスナップ間隔 (G)",
        ),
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
                .selectable_label(
                    snap.grid_step.is_none(),
                    lang.pick("Off (자유 이동)", "Off (Free move)", "Off (自由移動)"),
                )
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
            if ui
                .checkbox(
                    &mut show,
                    lang.pick("뷰포트 그리드 표시", "Show viewport grid", "グリッド表示"),
                )
                .changed()
            {
                commands.push(EditorUiCommand::SetShowSnapGrid(show));
            }
        },
    );
}

fn draw_angle_snap_popover(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    snap: SnapSettings,
    commands: &mut Vec<EditorUiCommand>,
) {
    let prefix = lang.pick("각도", "Angle", "角度");
    let label = match snap.angle_step_deg {
        Some(deg) => format!("{prefix} {deg}°"),
        None => format!("{prefix} Off"),
    };
    let popup_id = ui.make_persistent_id("mp_angle_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.angle_step_deg.is_some(),
        &label,
        lang.pick(
            "회전 각도 스냅 설정 (Shift+G)",
            "Rotation angle snap (Shift+G)",
            "回転角度スナップ (Shift+G)",
        ),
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
                .selectable_label(
                    snap.angle_step_deg.is_none(),
                    lang.pick("Off (자유 회전)", "Off (Free rotate)", "Off (自由回転)"),
                )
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
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let single_room = data.session.document.shell.size.is_single_room();
    let interior_active = scope == ZoneScope::Interior;
    let exterior_active = scope == ZoneScope::Exterior;
    let outdoor_lbl = lang.pick("실외", "Outdoor", "庭");
    let indoor_lbl = lang.pick("실내", "Indoor", "室内");
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(7.0, 2.0);
        ui.spacing_mut().item_spacing.x = 4.0;

        // Right-to-left parent layout places `[Outdoor]` flush-right and `[Indoor]` to its left.
        let outdoor_text = if single_room {
            RichText::new(outdoor_lbl).small().color(GLASS_MUTED)
        } else if exterior_active {
            RichText::new(outdoor_lbl)
                .small()
                .strong()
                .color(GLASS_ACCENT)
        } else {
            RichText::new(outdoor_lbl).small().color(GLASS_TEXT)
        };
        let outdoor_btn = egui::Button::new(outdoor_text)
            .fill(if exterior_active {
                GLASS_CARD_SELECTED
            } else {
                rgba_glass(28, 34, 48, 150)
            })
            .stroke(Stroke::new(
                1.0,
                if exterior_active {
                    GLASS_ACCENT
                } else if single_room {
                    rgba_glass(255, 255, 255, 34)
                } else {
                    GLASS_BORDER
                },
            ))
            .corner_radius(CornerRadius::same(4))
            .small();
        let outdoor_tip = if single_room {
            lang.pick(
                "아파트 / 부대 개인실에는 실외 마당이 없습니다.",
                "Apartments and FC rooms do not have an outdoor yard.",
                "アパルトメント・個室には庭がありません。",
            )
        } else {
            lang.pick(
                "실외 마당 편집 구역",
                "Outdoor yard editing zone",
                "庭編集エリア",
            )
        };
        if ui
            .add_enabled(!single_room, outdoor_btn)
            .on_disabled_hover_text(outdoor_tip)
            .on_hover_text(outdoor_tip)
            .clicked()
            && !exterior_active
        {
            commands.push(EditorUiCommand::SetActiveScope(ZoneScope::Exterior));
        }

        let interior_text = if interior_active {
            RichText::new(indoor_lbl)
                .small()
                .strong()
                .color(GLASS_ACCENT)
        } else {
            RichText::new(indoor_lbl).small().color(GLASS_TEXT)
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
            .on_hover_text(lang.pick("실내 편집 구역", "Interior editing zone", "室内編集エリア"))
            .clicked()
            && !interior_active
        {
            commands.push(EditorUiCommand::SetActiveScope(ZoneScope::Interior));
        }
    });
}

pub(crate) fn draw_slot_counter(ui: &mut egui::Ui, lang: UiLanguage, data: &EditorUiContext<'_>) {
    let scope = data.session.active_scope();
    let status = data.session.budget_status(scope);
    let color = if status.over_limit {
        GLASS_DANGER
    } else if status.near_limit {
        GLASS_AMBER
    } else {
        GLASS_TEXT
    };
    let text = format!("{} / {}", status.used, status.limit);
    let size_name = house_size_label(lang, data.session.document.shell.size);
    let mut tip = match (lang, scope) {
        (UiLanguage::Ko, ZoneScope::Interior) => format!(
            "FFXIV 7.58 {size_name} 실내 배치 상한: {}개 (현재 {}개)\n시뮬레이터에서는 상한 초과 시에도 배치를 차단하지 않습니다.",
            status.limit, status.used
        ),
        (UiLanguage::Ko, ZoneScope::Exterior) => format!(
            "FFXIV 7.58 {size_name} 실외 배치 상한: {}개 (현재 {}개)\n시뮬레이터에서는 상한 초과 시에도 배치를 차단하지 않습니다.",
            status.limit, status.used
        ),
        (UiLanguage::En, ZoneScope::Interior) => format!(
            "FFXIV 7.58 {size_name} interior limit: {} (current {})\nPlacement is not blocked when over limit in simulator.",
            status.limit, status.used
        ),
        (UiLanguage::En, ZoneScope::Exterior) => format!(
            "FFXIV 7.58 {size_name} exterior limit: {} (current {})\nPlacement is not blocked when over limit in simulator.",
            status.limit, status.used
        ),
        (UiLanguage::Ja, ZoneScope::Interior) => format!(
            "FFXIV 7.58 {size_name} 室内設置上限: {}個 (現在 {}個)\nシミュレーターでは上限超過時も配置を制限しません。",
            status.limit, status.used
        ),
        (UiLanguage::Ja, ZoneScope::Exterior) => format!(
            "FFXIV 7.58 {size_name} 庭設置上限: {}個 (現在 {}個)\nシミュレーターでは上限超過時も配置を制限しません。",
            status.limit, status.used
        ),
    };
    if status.over_limit {
        let over = status.used.saturating_sub(status.limit);
        let warn_line = match lang {
            UiLanguage::Ko => format!(
                "\n경고: 배치 상한을 {over}개 초과했습니다! 인게임 적용 전 상한 이내로 줄여야 합니다."
            ),
            UiLanguage::En => format!(
                "\nWarning: Over placement limit by {over} item(s). Reduce within limit before applying in-game."
            ),
            UiLanguage::Ja => format!(
                "\n警告: 設置上限を{over}個超過しています。ゲーム内適用前に上限以内へ減らす必要があります。"
            ),
        };
        tip.push_str(&warn_line);
    }
    if status.hidden_count > 0 {
        let hidden_line = match lang {
            UiLanguage::Ko => format!("\n숨김 처리된 가구: {}개", status.hidden_count),
            UiLanguage::En => format!("\nHidden items: {}", status.hidden_count),
            UiLanguage::Ja => format!("\n非表示の家具: {}個", status.hidden_count),
        };
        tip.push_str(&hidden_line);
    }
    ui.label(RichText::new(text).small().strong().color(color))
        .on_hover_text(tip);
}
