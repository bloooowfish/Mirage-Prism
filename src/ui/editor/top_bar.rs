use egui::{
    Color32, CornerRadius, PopupCloseBehavior, Pos2, RichText, Sense, Stroke, TextStyle, Vec2,
};

use crate::editor::transforms::{CoordSpace, SnapSettings};
use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction};
use crate::scene::ids::ZoneScope;
use crate::window::arbitration::EditTool;

use super::icons::{IconKind, dropdown_label_button, dropdown_title_button, icon_button};
use super::theme;
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_AMBER, GLASS_BORDER, GLASS_DANGER,
    GLASS_MUTED, GLASS_TEXT, LeftDrawerTab, PendingUnsavedAction, ShoppingListFormat,
    house_size_label,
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
        (clamped_w - 738.0).clamp(58.0, 118.0)
    } else {
        (clamped_w - 658.0).clamp(80.0, 166.0)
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
            draw_history_buttons(ui, effective_px, state, data, commands);
            draw_pill_divider(ui, effective_px);
            draw_tool_and_snap_controls(ui, state, data, commands);
        });
    });
}

pub(crate) fn top_left_pill_rect_id() -> egui::Id {
    egui::Id::new("mp_hud_top_left_pill_rect")
}

/// Gap between the top-left pill's outer edge and popups opened from it.
const PILL_POPUP_GAP: f32 = 4.0;

/// Returns a copy of `resp` whose bottom edge is moved down to the pill's outer edge (+gap), so
/// `popup_below_widget` opens the menu below the pill instead of overlapping its frame.
fn below_pill_anchor(ui: &egui::Ui, resp: &egui::Response) -> egui::Response {
    let mut anchor = resp.clone();
    if let Some(pill) = ui
        .ctx()
        .data(|d| d.get_temp::<egui::Rect>(top_left_pill_rect_id()))
        && pill.contains(resp.rect.center())
    {
        anchor.rect.max.y = anchor.rect.max.y.max(pill.bottom() + PILL_POPUP_GAP);
    }
    anchor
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
        &below_pill_anchor(ui, &resp),
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            draw_preset_menu_contents(ui, state, data, dirty, commands);
        },
    );

    if save_text_button(ui, lang.pick("저장", "Save", "保存"), dirty)
        .on_hover_text(if dirty {
            state.keybinds.hint_suffix(
                ShortcutAction::SavePreset,
                lang.pick(
                    "저장되지 않은 변경 사항 있음 · 저장",
                    "Unsaved changes · Save",
                    "未保存の変更あり · 保存",
                ),
            )
        } else {
            state.keybinds.hint_suffix(
                ShortcutAction::SavePreset,
                lang.pick(
                    "현재 프리셋 저장",
                    "Save current preset",
                    "現在のプリセットを保存",
                ),
            )
        })
        .clicked()
    {
        commands.push(EditorUiCommand::SavePreset);
    }
}

/// Borderless text button; unsaved state is a small amber dot before the label instead of an
/// amber outline.
fn save_text_button(ui: &mut egui::Ui, label: &str, dirty: bool) -> egui::Response {
    let font = TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT);
    let dot_d = 6.0;
    let dot_slot = if dirty { dot_d + 5.0 } else { 0.0 };
    let pad_x = 7.0;
    let h = (font.size + 8.0).round().max(22.0);
    let w = (pad_x * 2.0 + dot_slot + galley.size().x).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let painter = ui.painter();
    let bg = if resp.is_pointer_button_down_on() {
        theme::GLASS_FILL_PRESSED
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
    }
    if dirty {
        let c = Pos2::new(rect.left() + pad_x + dot_d * 0.5, rect.center().y);
        painter.circle_filled(c, dot_d * 0.5, GLASS_AMBER);
    }
    let fg = if resp.hovered() {
        Color32::WHITE
    } else {
        GLASS_TEXT
    };
    let pos = Pos2::new(
        rect.left() + pad_x + dot_slot,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, painter.layout_no_wrap(label.to_owned(), font, fg), fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresetMenuAction {
    New,
    Open,
    Save,
    SaveAs,
    Duplicate,
    ImportJson,
    ExportJson,
    ShoppingCsv,
    ShoppingMarkdown,
    Settings,
    Exit,
}

/// One row of the preset file menu: `(action, label, shortcut)`; `None` is a separator.
pub(crate) type PresetMenuEntry = Option<(PresetMenuAction, &'static str, String)>;

/// Menu rows with the shortcut split into its own right-aligned column so labels never wrap.
pub(crate) fn preset_menu_entries(
    lang: UiLanguage,
    keybinds: &KeyBindings,
) -> [PresetMenuEntry; 15] {
    use PresetMenuAction as A;
    [
        Some((
            A::New,
            lang.pick("새 프리셋...", "New Preset...", "新規プリセット..."),
            keybinds.label(ShortcutAction::NewPreset),
        )),
        Some((
            A::Open,
            lang.pick("프리셋 열기...", "Open Preset...", "プリセットを開く..."),
            keybinds.label(ShortcutAction::OpenPresets),
        )),
        None,
        Some((
            A::Save,
            lang.pick("저장", "Save", "保存"),
            keybinds.label(ShortcutAction::SavePreset),
        )),
        Some((
            A::SaveAs,
            lang.pick("다른 이름으로 저장...", "Save As...", "名前を付けて保存..."),
            keybinds.label(ShortcutAction::SavePresetAs),
        )),
        Some((
            A::Duplicate,
            lang.pick(
                "현재 프리셋 복제",
                "Duplicate Preset",
                "現在のプリセットを複製",
            ),
            String::new(),
        )),
        None,
        Some((
            A::ImportJson,
            lang.pick("JSON 가져오기...", "Import JSON...", "JSON インポート..."),
            String::new(),
        )),
        Some((
            A::ExportJson,
            lang.pick("JSON 내보내기...", "Export JSON...", "JSON エクスポート..."),
            String::new(),
        )),
        None,
        Some((
            A::ShoppingCsv,
            lang.pick(
                "쇼핑 리스트 (CSV)...",
                "Shopping List (CSV)...",
                "買物リスト (CSV)...",
            ),
            String::new(),
        )),
        Some((
            A::ShoppingMarkdown,
            lang.pick(
                "쇼핑 리스트 (Markdown)...",
                "Shopping List (Markdown)...",
                "買物リスト (Markdown)...",
            ),
            String::new(),
        )),
        None,
        Some((
            A::Settings,
            lang.pick("설정...", "Settings...", "設定..."),
            keybinds.label(ShortcutAction::OpenSettings),
        )),
        Some((A::Exit, lang.pick("종료", "Exit", "終了"), String::new())),
    ]
}

const MENU_PAD_X: f32 = 8.0;
const MENU_SHORTCUT_GAP: f32 = 20.0;

fn preset_menu_width(ui: &egui::Ui, entries: &[PresetMenuEntry]) -> f32 {
    let font = TextStyle::Body.resolve(ui.style());
    let measure = |s: &str| {
        if s.is_empty() {
            0.0
        } else {
            ui.painter()
                .layout_no_wrap(s.to_owned(), font.clone(), GLASS_TEXT)
                .size()
                .x
        }
    };
    let content = entries
        .iter()
        .flatten()
        .map(|(_, label, shortcut)| {
            let sc = measure(shortcut);
            measure(label)
                + if sc > 0.0 {
                    MENU_SHORTCUT_GAP + sc
                } else {
                    0.0
                }
        })
        .fold(0.0f32, f32::max);
    (content + MENU_PAD_X * 2.0).ceil().max(160.0)
}

/// Flat menu row: transparent until hovered, label left, muted shortcut right, no wrapping.
fn menu_item(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: &str,
    color: Color32,
    width: f32,
) -> egui::Response {
    let font = TextStyle::Body.resolve(ui.style());
    let label_g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), color);
    let h = (label_g.size().y + 7.0).round();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::CTRL),
            theme::GLASS_FILL_HOVER,
        );
    }
    let text_y = rect.center().y - label_g.size().y * 0.5;
    painter.galley(Pos2::new(rect.left() + MENU_PAD_X, text_y), label_g, color);
    if !shortcut.is_empty() {
        let sc_g = painter.layout_no_wrap(shortcut.to_owned(), font, GLASS_MUTED);
        let x = rect.right() - MENU_PAD_X - sc_g.size().x;
        painter.galley(Pos2::new(x, text_y), sc_g, GLASS_MUTED);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn menu_separator(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 7.0), Sense::hover());
    ui.painter().hline(
        (rect.left() + 4.0)..=(rect.right() - 4.0),
        rect.center().y.round() + 0.5,
        Stroke::new(1.0, GLASS_BORDER),
    );
}

fn draw_preset_menu_contents(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    dirty: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let entries = preset_menu_entries(state.ui_lang, &state.keybinds);
    let width = preset_menu_width(ui, &entries);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.set_width(width);
    let mut picked = None;
    for entry in &entries {
        match entry {
            None => menu_separator(ui, width),
            Some((action, label, shortcut)) => {
                let color = if *action == PresetMenuAction::Exit {
                    GLASS_DANGER
                } else {
                    GLASS_TEXT
                };
                if menu_item(ui, label, shortcut, color, width).clicked() {
                    picked = Some(*action);
                }
            }
        }
    }
    if let Some(action) = picked {
        ui.memory_mut(|m| m.close_popup());
        run_preset_menu_action(action, state, data, dirty, commands);
    }
}

fn run_preset_menu_action(
    action: PresetMenuAction,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    dirty: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    use PresetMenuAction as A;
    match action {
        A::New if dirty => state.prompt_unsaved(PendingUnsavedAction::NewPreset),
        A::New => {
            let shell = &data.session.document.shell;
            state.open_new_preset_modal(shell.size, shell.district);
        }
        A::Open => state.select_tab(LeftDrawerTab::Presets),
        A::Save => commands.push(EditorUiCommand::SavePreset),
        A::SaveAs => state.open_save_as_modal(&data.session.document.meta.name),
        A::Duplicate => commands.push(EditorUiCommand::DuplicatePreset(
            data.session.document.meta.id.clone(),
        )),
        A::ImportJson if dirty => state.prompt_unsaved(PendingUnsavedAction::ImportJson),
        A::ImportJson => commands.push(EditorUiCommand::ImportJsonFile),
        A::ExportJson => commands.push(EditorUiCommand::ExportJsonFile { preset_id: None }),
        A::ShoppingCsv => commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Csv,
        }),
        A::ShoppingMarkdown => commands.push(EditorUiCommand::ExportShoppingList {
            format: ShoppingListFormat::Markdown,
        }),
        A::Settings => state.options_modal_open = true,
        A::Exit => commands.push(EditorUiCommand::RequestExitApp),
    }
}

fn draw_history_buttons(
    ui: &mut egui::Ui,
    font_size_px: f32,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let kb = &state.keybinds;
    let hist = &data.session.history;
    let undo_prefix = lang.pick("실행 취소", "Undo", "元に戻す");
    let undo_empty = kb.hint_suffix(
        ShortcutAction::Undo,
        lang.pick(
            "실행 취소할 작업 없음",
            "Nothing to undo",
            "元に戻す操作なし",
        ),
    );
    let redo_prefix = lang.pick("다시 실행", "Redo", "やり直し");
    let redo_empty = kb.hint_suffix(
        ShortcutAction::Redo,
        lang.pick(
            "다시 실행할 작업 없음",
            "Nothing to redo",
            "やり直す操作なし",
        ),
    );
    let undo_tip = hist
        .undo_label()
        .map(|l| {
            let localized = crate::i18n::localize_history_label(lang, l);
            kb.hint_suffix(ShortcutAction::Undo, &format!("{undo_prefix}: {localized}"))
        })
        .unwrap_or(undo_empty);
    let redo_tip = hist
        .redo_label()
        .map(|l| {
            let localized = crate::i18n::localize_history_label(lang, l);
            kb.hint_suffix(ShortcutAction::Redo, &format!("{redo_prefix}: {localized}"))
        })
        .unwrap_or(redo_empty);
    let btn_h = (font_size_px + 6.0).round().clamp(22.0, 28.0);
    let btn_size = Vec2::new((btn_h + 2.0).clamp(24.0, 30.0), btn_h);

    let undo_resp = icon_button(
        ui,
        IconKind::Undo,
        btn_size,
        GLASS_TEXT,
        hist.can_undo(),
        &undo_tip,
    );
    if undo_resp.clicked() {
        commands.push(EditorUiCommand::Undo);
    }
    let redo_resp = icon_button(
        ui,
        IconKind::Redo,
        btn_size,
        GLASS_TEXT,
        hist.can_redo(),
        &redo_tip,
    );
    if redo_resp.clicked() {
        commands.push(EditorUiCommand::Redo);
    }

    let popup_id = ui.make_persistent_id("mp_history_popup");
    let has_history = hist.can_undo() || hist.can_redo();
    let hist_tip = lang.pick(
        "작업 기록 목록 (여러 단계 이동)",
        "Edit history list (jump multiple steps)",
        "編集履歴一覧（複数ステップ移動）",
    );
    let chevron_size = Vec2::new(16.0, btn_h);
    let chevron_resp = icon_button(
        ui,
        IconKind::ChevronDown,
        chevron_size,
        GLASS_MUTED,
        has_history,
        hist_tip,
    );
    if chevron_resp.clicked()
        || (has_history && (undo_resp.secondary_clicked() || redo_resp.secondary_clicked()))
    {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &below_pill_anchor(ui, &chevron_resp),
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| draw_history_popup(ui, lang, hist, commands),
    );
}

fn draw_history_popup(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    hist: &crate::editor::history::UndoHistory,
    commands: &mut Vec<EditorUiCommand>,
) {
    const MAX_HISTORY_POPUP_ITEMS: usize = 12;
    let redo_items = hist.redo_labels(MAX_HISTORY_POPUP_ITEMS);
    let undo_items = hist.undo_labels(MAX_HISTORY_POPUP_ITEMS);
    ui.set_min_width(180.0);

    if redo_items.is_empty() && undo_items.is_empty() {
        ui.label(
            RichText::new(lang.pick(
                "기록된 작업이 없습니다.",
                "No recorded edits.",
                "記録された操作はありません。",
            ))
            .small()
            .color(GLASS_MUTED),
        );
        return;
    }

    for (idx, raw) in redo_items.iter().enumerate().rev() {
        let steps = idx + 1;
        let localized = crate::i18n::localize_history_label(lang, raw);
        let text = match lang {
            UiLanguage::Ko => format!("↻ {localized} (+{steps})"),
            UiLanguage::En => format!("↻ {localized} (+{steps})"),
            UiLanguage::Ja => format!("↻ {localized} (+{steps})"),
        };
        if ui
            .selectable_label(false, RichText::new(text).color(GLASS_MUTED))
            .clicked()
        {
            commands.push(EditorUiCommand::RedoSteps(steps));
            ui.memory_mut(|m| m.close_popup());
        }
    }

    ui.separator();
    ui.label(
        RichText::new(lang.pick("● 현재 상태", "● Current state", "● 現在の状態"))
            .small()
            .strong()
            .color(GLASS_AMBER),
    );
    if !undo_items.is_empty() {
        ui.separator();
    }

    for (idx, raw) in undo_items.iter().enumerate() {
        let steps = idx + 1;
        let localized = crate::i18n::localize_history_label(lang, raw);
        let text = format!("↶ {localized} (-{steps})");
        if ui
            .selectable_label(idx == 0, RichText::new(text).color(GLASS_TEXT))
            .clicked()
        {
            commands.push(EditorUiCommand::UndoSteps(steps));
            ui.memory_mut(|m| m.close_popup());
        }
    }
}

fn draw_tool_and_snap_controls(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let kb = &state.keybinds;
    let gizmo_on = data.tool != EditTool::Select;
    let gizmo_label = match data.tool {
        EditTool::Rotate => lang.pick("회전 기즈모", "Rotate Gizmo", "回転ギズモ"),
        EditTool::Move | EditTool::Select => lang.pick("기즈모", "Gizmo", "ギズモ"),
    };
    let gizmo_tip = kb.hint_suffix(
        ShortcutAction::ToolToggleGizmo,
        lang.pick(
            "이동·회전 기즈모 표시/숨기기",
            "Toggle move/rotate gizmo",
            "移動・回転ギズモの表示切替",
        ),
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
        CoordSpace::World => lang.pick("월드 축", "World Axis", "ワールド軸"),
        CoordSpace::Local => lang.pick("가구 축", "Item Axis", "家具軸"),
    };
    if ui
        .selectable_label(data.coord_space == CoordSpace::Local, space_label)
        .on_hover_text(kb.hint_suffix(
            ShortcutAction::ToggleCoordSpace,
            lang.pick(
                "기즈모 이동 축 전환: 월드(방 기준) <-> 가구 기준",
                "Toggle gizmo move axes: World <-> Item",
                "ギズモ移動軸の切替: ワールド <-> 家具基準",
            ),
        ))
        .clicked()
    {
        let next = match data.coord_space {
            CoordSpace::World => CoordSpace::Local,
            CoordSpace::Local => CoordSpace::World,
        };
        commands.push(EditorUiCommand::SetCoordSpace(next));
    }

    draw_grid_snap_popover(ui, state, data.snap, data.show_snap_grid, commands);
    draw_angle_snap_popover(ui, state, data.snap, commands);
}

fn draw_grid_snap_popover(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    snap: SnapSettings,
    show_snap_grid: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let prefix = lang.pick("그리드", "Grid", "グリッド");
    let off = lang.pick("끔", "Off", "オフ");
    let label = match snap.grid_step {
        Some(step) => format!("{prefix} {step}"),
        None => format!("{prefix} {off}"),
    };
    let popup_id = ui.make_persistent_id("mp_grid_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.grid_step.is_some(),
        &label,
        &state.keybinds.hint_suffix(
            ShortcutAction::ToggleGridSnap,
            lang.pick(
                "이동 그리드 스냅 간격 설정",
                "Grid snap interval",
                "移動グリッドスナップ間隔",
            ),
        ),
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        &below_pill_anchor(ui, &resp),
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(148.0);
            if ui
                .selectable_label(
                    snap.grid_step.is_none(),
                    lang.pick("끔 (자유 이동)", "Off (Free move)", "オフ (自由移動)"),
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
                    lang.pick(
                        "스냅 그리드 표시",
                        "Show snap grid",
                        "スナップグリッドを表示",
                    ),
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
    state: &EditorUiState,
    snap: SnapSettings,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let prefix = lang.pick("각도", "Angle", "角度");
    let off = lang.pick("끔", "Off", "オフ");
    let label = match snap.angle_step_deg {
        Some(deg) => format!("{prefix} {deg}°"),
        None => format!("{prefix} {off}"),
    };
    let popup_id = ui.make_persistent_id("mp_angle_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.angle_step_deg.is_some(),
        &label,
        &state.keybinds.hint_suffix(
            ShortcutAction::ToggleAngleSnap,
            lang.pick(
                "회전 각도 스냅 설정",
                "Rotation angle snap",
                "回転角度スナップ",
            ),
        ),
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        &below_pill_anchor(ui, &resp),
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(120.0);
            if ui
                .selectable_label(
                    snap.angle_step_deg.is_none(),
                    lang.pick("끔 (자유 회전)", "Off (Free rotate)", "オフ (自由回転)"),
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
                .color(theme::GLASS_ACCENT_TEXT)
        } else {
            RichText::new(outdoor_lbl).small().color(GLASS_TEXT)
        };
        let outdoor_btn = egui::Button::new(outdoor_text)
            .fill(if exterior_active {
                theme::GLASS_ACCENT_TINT
            } else {
                theme::GLASS_FILL_SUBTLE
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(theme::radius::CTRL))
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
                .color(theme::GLASS_ACCENT_TEXT)
        } else {
            RichText::new(indoor_lbl).small().color(GLASS_TEXT)
        };
        let interior_btn = egui::Button::new(interior_text)
            .fill(if interior_active {
                theme::GLASS_ACCENT_TINT
            } else {
                theme::GLASS_FILL_SUBTLE
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(theme::radius::CTRL))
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
            "{size_name} 실내 배치 상한: {}개 (현재 {}개)\n시뮬레이터에서는 상한 초과 시에도 배치를 차단하지 않습니다.",
            status.limit, status.used
        ),
        (UiLanguage::Ko, ZoneScope::Exterior) => format!(
            "{size_name} 실외 배치 상한: {}개 (현재 {}개)\n시뮬레이터에서는 상한 초과 시에도 배치를 차단하지 않습니다.",
            status.limit, status.used
        ),
        (UiLanguage::En, ZoneScope::Interior) => format!(
            "{size_name} interior limit: {} (current {})\nPlacement is not blocked when over limit in simulator.",
            status.limit, status.used
        ),
        (UiLanguage::En, ZoneScope::Exterior) => format!(
            "{size_name} exterior limit: {} (current {})\nPlacement is not blocked when over limit in simulator.",
            status.limit, status.used
        ),
        (UiLanguage::Ja, ZoneScope::Interior) => format!(
            "{size_name} 室内設置上限: {}個 (現在 {}個)\nシミュレーターでは上限超過時も配置を制限しません。",
            status.limit, status.used
        ),
        (UiLanguage::Ja, ZoneScope::Exterior) => format!(
            "{size_name} 庭設置上限: {}個 (現在 {}個)\nシミュレーターでは上限超過時も配置を制限しません。",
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
