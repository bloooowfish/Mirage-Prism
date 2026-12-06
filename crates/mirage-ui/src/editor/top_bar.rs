use egui::{
    Color32, CornerRadius, PopupCloseBehavior, Pos2, RichText, Sense, Stroke, TextStyle, Vec2,
};

use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction};
use mirage_housing::editor::modes::EditTool;
use mirage_housing::editor::transforms::{CoordSpace, SnapSettings};

use super::icons::IconKind;
use super::theme::{
    self, attach_tip_lazy, dropdown_label_button, dropdown_title_button, icon_button,
};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_AMBER, GLASS_BORDER, GLASS_DANGER,
    GLASS_MUTED, GLASS_TEXT, LeftDrawerTab, PendingUnsavedAction, PresetCmd, SettingsCmd,
    ShoppingListFormat, WorkspaceCmd, house_size_label,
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
    let compact = (state.prefs.font_size_px >= 16.0 && clamped_w < 1120.0) || clamped_w < 900.0;
    let effective_px = if compact {
        state.prefs.font_size_px.min(14.5)
    } else {
        state.prefs.font_size_px
    };
    let title_max_w = if compact {
        (clamped_w - 738.0).clamp(58.0, 118.0)
    } else {
        (clamped_w - 658.0).clamp(80.0, 260.0)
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
    let lang = state.prefs.ui_lang;
    let dirty = data.session.is_dirty();
    let name = &data.session.document.meta.name;
    let popup_id = ui.make_persistent_id("mp_preset_menu_popup");
    let shopping_open_id = egui::Id::new("mp_preset_menu_shopping_open");
    let resp = dropdown_title_button(
        ui,
        name,
        GLASS_TEXT,
        title_max_w,
        lang.t("topbar.preset_menu_tip"),
    );
    if resp.clicked() {
        ui.memory_mut(|m| {
            let was_open = m.is_popup_open(popup_id);
            m.toggle_popup(popup_id);
            if !was_open {
                m.data.insert_temp(shopping_open_id, false);
            }
        });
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

    let autosave_failing = state.infra.autosave_failing;
    let mut save_tip = state.prefs.keybinds.hint_suffix(
        ShortcutAction::SavePreset,
        lang.t(if dirty {
            "topbar.save_dirty_tip"
        } else {
            "topbar.save_clean_tip"
        }),
    );
    if autosave_failing {
        save_tip.push('\n');
        save_tip.push_str(lang.t("topbar.save_autosave_failing_tip"));
    }
    if save_text_button(ui, lang.t("topbar.save"), dirty, autosave_failing)
        .on_hover_text(save_tip)
        .clicked()
    {
        commands.push(PresetCmd::SavePreset.into());
    }
}

/// Borderless text button; unsaved state is a small amber dot before the label instead of an
/// amber outline. The dot turns red while background autosave is failing.
fn save_text_button(
    ui: &mut egui::Ui,
    label: &str,
    dirty: bool,
    autosave_failing: bool,
) -> egui::Response {
    let show_dot = dirty || autosave_failing;
    let dot_color = if autosave_failing {
        theme::GLASS_DANGER
    } else {
        GLASS_AMBER
    };
    let font = TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT);
    let dot_d = 6.0;
    let dot_slot = if show_dot { dot_d + 5.0 } else { 0.0 };
    let pad_x = 7.0;
    let h = (font.size + 8.0).round().max(22.0);
    let w = (pad_x * 2.0 + dot_slot + galley.size().x).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let painter = ui.painter();
    let bg = if resp.is_pointer_button_down_on() {
        theme::GLASS_FILL_PRESSED
    } else if dirty && resp.hovered() {
        GLASS_AMBER.gamma_multiply(0.24)
    } else if dirty {
        GLASS_AMBER.gamma_multiply(0.14)
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
    }
    if show_dot {
        let c = Pos2::new(rect.left() + pad_x + dot_d * 0.5, rect.center().y);
        painter.circle_filled(c, dot_d * 0.5, dot_color);
    }
    let fg = if resp.hovered() {
        Color32::WHITE
    } else if dirty {
        GLASS_TEXT
    } else {
        GLASS_MUTED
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
    ShoppingTeamcraft,
    ShoppingHtml,
    ShoppingText,
    Settings,
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PresetMenuRow {
    Separator,
    Action {
        action: PresetMenuAction,
        label: &'static str,
        shortcut: String,
    },
    ShoppingSubmenu(&'static str),
}

pub(crate) fn shopping_menu_entries(lang: UiLanguage) -> [(PresetMenuAction, &'static str); 3] {
    use PresetMenuAction as A;
    [
        (
            A::ShoppingTeamcraft,
            lang.t("topbar.menu.shopping_teamcraft"),
        ),
        (A::ShoppingHtml, lang.t("topbar.menu.shopping_html")),
        (A::ShoppingText, lang.t("topbar.menu.shopping_text")),
    ]
}

/// Top-level file menu rows; shopping exports live behind an expandable submenu row.
pub(crate) fn preset_menu_rows(lang: UiLanguage, keybinds: &KeyBindings) -> [PresetMenuRow; 13] {
    use PresetMenuAction as A;
    let act = |action, key, sc: ShortcutAction| PresetMenuRow::Action {
        action,
        label: lang.t(key),
        shortcut: keybinds.label(sc),
    };
    let act_plain = |action, key| PresetMenuRow::Action {
        action,
        label: lang.t(key),
        shortcut: String::new(),
    };
    [
        act(A::New, "topbar.menu.new_preset", ShortcutAction::NewPreset),
        act(
            A::Open,
            "topbar.menu.open_preset",
            ShortcutAction::OpenPresets,
        ),
        PresetMenuRow::Separator,
        act(A::Save, "topbar.save", ShortcutAction::SavePreset),
        act(
            A::SaveAs,
            "topbar.menu.save_as",
            ShortcutAction::SavePresetAs,
        ),
        act_plain(A::Duplicate, "topbar.menu.duplicate_preset"),
        PresetMenuRow::Separator,
        act_plain(A::ImportJson, "topbar.menu.import_json"),
        act_plain(A::ExportJson, "topbar.menu.export_json"),
        PresetMenuRow::ShoppingSubmenu(lang.t("topbar.menu.shopping_list")),
        PresetMenuRow::Separator,
        act(
            A::Settings,
            "topbar.menu.settings",
            ShortcutAction::OpenSettings,
        ),
        act_plain(A::Exit, "topbar.menu.exit"),
    ]
}

const MENU_PAD_X: f32 = 8.0;
const MENU_SHORTCUT_GAP: f32 = 20.0;
const SHOPPING_INDENT: f32 = 14.0;

fn preset_menu_width(
    ui: &egui::Ui,
    rows: &[PresetMenuRow],
    shopping: &[(PresetMenuAction, &'static str); 3],
) -> f32 {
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
    let top_max = rows
        .iter()
        .map(|row| match row {
            PresetMenuRow::Separator => 0.0,
            PresetMenuRow::Action {
                label, shortcut, ..
            } => {
                let sc = measure(shortcut);
                measure(label)
                    + if sc > 0.0 {
                        MENU_SHORTCUT_GAP + sc
                    } else {
                        0.0
                    }
            }
            PresetMenuRow::ShoppingSubmenu(label) => measure(label) + MENU_SHORTCUT_GAP + 10.0,
        })
        .fold(0.0f32, f32::max);
    let sub_max = shopping
        .iter()
        .map(|(_, label)| SHOPPING_INDENT + measure(label))
        .fold(0.0f32, f32::max);
    (top_max.max(sub_max) + MENU_PAD_X * 2.0).ceil().max(160.0)
}

/// Flat menu row: transparent until hovered, label left, trailing muted text right, no wrapping.
fn menu_item(
    ui: &mut egui::Ui,
    label: &str,
    trailing: &str,
    color: Color32,
    width: f32,
    indent: f32,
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
    painter.galley(
        Pos2::new(rect.left() + MENU_PAD_X + indent, text_y),
        label_g,
        color,
    );
    if !trailing.is_empty() {
        let sc_g = painter.layout_no_wrap(trailing.to_owned(), font, GLASS_MUTED);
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
    let lang = state.prefs.ui_lang;
    let rows = preset_menu_rows(lang, &state.prefs.keybinds);
    let shopping = shopping_menu_entries(lang);
    let width = preset_menu_width(ui, &rows, &shopping);
    let shopping_open_id = egui::Id::new("mp_preset_menu_shopping_open");
    let mut shopping_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(shopping_open_id))
        .unwrap_or(false);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.set_width(width);
    let mut picked = None;
    for row in &rows {
        match row {
            PresetMenuRow::Separator => menu_separator(ui, width),
            PresetMenuRow::Action {
                action,
                label,
                shortcut,
            } => {
                let color = if *action == PresetMenuAction::Exit {
                    GLASS_DANGER
                } else {
                    GLASS_TEXT
                };
                if menu_item(ui, label, shortcut, color, width, 0.0).clicked() {
                    picked = Some(*action);
                }
            }
            PresetMenuRow::ShoppingSubmenu(label) => {
                let arrow = if shopping_open { "▾" } else { "▸" };
                if menu_item(ui, label, arrow, GLASS_TEXT, width, 0.0).clicked() {
                    shopping_open = !shopping_open;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(shopping_open_id, shopping_open));
                }
                if shopping_open {
                    for (action, sub_label) in &shopping {
                        if menu_item(
                            ui,
                            sub_label,
                            "",
                            theme::GLASS_TEXT_DIM,
                            width,
                            SHOPPING_INDENT,
                        )
                        .clicked()
                        {
                            picked = Some(*action);
                        }
                    }
                }
            }
        }
    }
    if let Some(action) = picked {
        ui.memory_mut(|m| {
            m.data.insert_temp(shopping_open_id, false);
            m.close_popup();
        });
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
        A::Save => commands.push(PresetCmd::SavePreset.into()),
        A::SaveAs => state.open_save_as_modal(&data.session.document.meta.name),
        A::Duplicate => {
            commands.push(PresetCmd::DuplicatePreset(data.session.document.meta.id.clone()).into())
        }
        A::ImportJson if dirty => state.prompt_unsaved(PendingUnsavedAction::ImportJson),
        A::ImportJson => commands.push(PresetCmd::ImportJsonFile.into()),
        A::ExportJson => commands.push(PresetCmd::ExportJsonFile { preset_id: None }.into()),
        A::ShoppingTeamcraft => commands.push(
            PresetCmd::ExportShoppingList {
                format: ShoppingListFormat::Teamcraft,
            }
            .into(),
        ),
        A::ShoppingHtml => commands.push(
            PresetCmd::ExportShoppingList {
                format: ShoppingListFormat::HtmlChecklist,
            }
            .into(),
        ),
        A::ShoppingText => commands.push(
            PresetCmd::ExportShoppingList {
                format: ShoppingListFormat::TextChecklist,
            }
            .into(),
        ),
        A::Settings => state.modals.options_modal_open = true,
        A::Exit => commands.push(SettingsCmd::RequestExitApp.into()),
    }
}

fn draw_history_buttons(
    ui: &mut egui::Ui,
    font_size_px: f32,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let kb = &state.prefs.keybinds;
    let hist = &data.session.history;
    // Tooltips are only built while hovered.
    let undo_tip = || {
        hist.undo_label().map_or_else(
            || kb.hint_suffix(ShortcutAction::Undo, lang.t("topbar.history.undo_empty")),
            |l| {
                let localized = crate::i18n::localize_history_label(lang, l);
                let prefix = lang.t("topbar.history.undo");
                kb.hint_suffix(ShortcutAction::Undo, &format!("{prefix}: {localized}"))
            },
        )
    };
    let redo_tip = || {
        hist.redo_label().map_or_else(
            || kb.hint_suffix(ShortcutAction::Redo, lang.t("topbar.history.redo_empty")),
            |l| {
                let localized = crate::i18n::localize_history_label(lang, l);
                let prefix = lang.t("topbar.history.redo");
                kb.hint_suffix(ShortcutAction::Redo, &format!("{prefix}: {localized}"))
            },
        )
    };
    let btn_h = (font_size_px + 6.0).round().clamp(22.0, 28.0);
    let btn_size = Vec2::new((btn_h + 2.0).clamp(24.0, 30.0), btn_h);

    let undo_resp = attach_tip_lazy(
        icon_button(
            ui,
            IconKind::Undo,
            btn_size,
            GLASS_TEXT,
            hist.can_undo(),
            "",
        ),
        hist.can_undo(),
        undo_tip,
    );
    if undo_resp.clicked() {
        commands.push(WorkspaceCmd::Undo.into());
    }
    let redo_resp = attach_tip_lazy(
        icon_button(
            ui,
            IconKind::Redo,
            btn_size,
            GLASS_TEXT,
            hist.can_redo(),
            "",
        ),
        hist.can_redo(),
        redo_tip,
    );
    if redo_resp.clicked() {
        commands.push(WorkspaceCmd::Redo.into());
    }

    let popup_id = ui.make_persistent_id("mp_history_popup");
    let has_history = hist.can_undo() || hist.can_redo();
    let hist_tip = lang.t("topbar.history.list_tip");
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
    hist: &mirage_housing::editor::history::UndoHistory,
    commands: &mut Vec<EditorUiCommand>,
) {
    const MAX_HISTORY_POPUP_ITEMS: usize = 12;
    let redo_items = hist.redo_labels(MAX_HISTORY_POPUP_ITEMS);
    let undo_items = hist.undo_labels(MAX_HISTORY_POPUP_ITEMS);
    ui.set_min_width(180.0);

    if redo_items.is_empty() && undo_items.is_empty() {
        ui.label(
            RichText::new(lang.t("topbar.history.no_edits"))
                .small()
                .color(GLASS_MUTED),
        );
        return;
    }

    for (idx, raw) in redo_items.iter().enumerate().rev() {
        let steps = idx + 1;
        let localized = crate::i18n::localize_history_label(lang, raw);
        let text = format!("↻ {localized} (+{steps})");
        if ui
            .selectable_label(false, RichText::new(text).color(GLASS_MUTED))
            .clicked()
        {
            commands.push(WorkspaceCmd::RedoSteps(steps).into());
            ui.memory_mut(|m| m.close_popup());
        }
    }

    ui.separator();
    ui.label(
        RichText::new(lang.t("topbar.history.current_state"))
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
            commands.push(WorkspaceCmd::UndoSteps(steps).into());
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
    let lang = state.prefs.ui_lang;
    let kb = &state.prefs.keybinds;
    let gizmo_on = data.tool != EditTool::Select;
    let gizmo_label = match data.tool {
        EditTool::Rotate => lang.t("topbar.tool.rotate_gizmo"),
        EditTool::Move | EditTool::Select => lang.t("topbar.tool.gizmo"),
    };
    let gizmo_tip = kb.hint_suffix(
        ShortcutAction::ToolToggleGizmo,
        lang.t("topbar.tool.gizmo_tip"),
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
        commands.push(WorkspaceCmd::SetTool(next).into());
    }

    draw_pill_divider(ui, ui.text_style_height(&egui::TextStyle::Body));
    let space_label = match data.coord_space {
        CoordSpace::World => lang.t("topbar.coord.world"),
        CoordSpace::Local => lang.t("topbar.coord.local"),
    };
    if ui
        .selectable_label(data.coord_space == CoordSpace::Local, space_label)
        .on_hover_text(kb.hint_suffix(
            ShortcutAction::ToggleCoordSpace,
            lang.t("topbar.coord.toggle_tip"),
        ))
        .clicked()
    {
        let next = match data.coord_space {
            CoordSpace::World => CoordSpace::Local,
            CoordSpace::Local => CoordSpace::World,
        };
        commands.push(WorkspaceCmd::SetCoordSpace(next).into());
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
    let lang = state.prefs.ui_lang;
    let prefix = lang.t("topbar.snap.grid");
    let off = lang.t("topbar.snap.off");
    let label = match snap.grid_step {
        Some(step) => format!("{prefix} {step}"),
        None => format!("{prefix} {off}"),
    };
    let popup_id = ui.make_persistent_id("mp_grid_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.grid_step.is_some(),
        &label,
        &state.prefs.keybinds.hint_suffix(
            ShortcutAction::ToggleGridSnap,
            lang.t("topbar.snap.grid_tip"),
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
                .selectable_label(snap.grid_step.is_none(), lang.t("topbar.snap.grid_off"))
                .clicked()
            {
                commands.push(
                    WorkspaceCmd::SetSnapSettings(SnapSettings {
                        grid_step: None,
                        ..snap
                    })
                    .into(),
                );
                ui.memory_mut(|m| m.close_popup());
            }
            for step in GRID_STEPS {
                let selected = snap.grid_step.is_some_and(|s| (s - step).abs() < 1e-4);
                if ui.selectable_label(selected, format!("{step}")).clicked() {
                    commands.push(
                        WorkspaceCmd::SetSnapSettings(SnapSettings {
                            grid_step: Some(step),
                            ..snap
                        })
                        .into(),
                    );
                    ui.memory_mut(|m| m.close_popup());
                }
            }
            ui.separator();
            let mut show = show_snap_grid;
            if ui
                .checkbox(&mut show, lang.t("topbar.snap.show_grid"))
                .changed()
            {
                commands.push(WorkspaceCmd::SetShowSnapGrid(show).into());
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
    let lang = state.prefs.ui_lang;
    let prefix = lang.t("topbar.snap.angle");
    let off = lang.t("topbar.snap.off");
    let label = match snap.angle_step_deg {
        Some(deg) => format!("{prefix} {deg}°"),
        None => format!("{prefix} {off}"),
    };
    let popup_id = ui.make_persistent_id("mp_angle_snap_popup");
    let resp = dropdown_label_button(
        ui,
        snap.angle_step_deg.is_some(),
        &label,
        &state.prefs.keybinds.hint_suffix(
            ShortcutAction::ToggleAngleSnap,
            lang.t("topbar.snap.angle_tip"),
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
                    lang.t("topbar.snap.angle_off"),
                )
                .clicked()
            {
                commands.push(
                    WorkspaceCmd::SetSnapSettings(SnapSettings {
                        angle_step_deg: None,
                        ..snap
                    })
                    .into(),
                );
                ui.memory_mut(|m| m.close_popup());
            }
            for deg in ANGLE_STEPS {
                let selected = snap.angle_step_deg.is_some_and(|d| (d - deg).abs() < 1e-3);
                if ui.selectable_label(selected, format!("{deg}°")).clicked() {
                    commands.push(
                        WorkspaceCmd::SetSnapSettings(SnapSettings {
                            angle_step_deg: Some(deg),
                            ..snap
                        })
                        .into(),
                    );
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
    let outdoor_lbl = lang.t("topbar.zone.outdoor");
    let indoor_lbl = lang.t("topbar.zone.indoor");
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
            lang.t("topbar.zone.outdoor_unavailable_tip")
        } else {
            lang.t("topbar.zone.outdoor_tip")
        };
        if ui
            .add_enabled(!single_room, outdoor_btn)
            .on_disabled_hover_text(outdoor_tip)
            .on_hover_text(outdoor_tip)
            .clicked()
            && !exterior_active
        {
            commands.push(WorkspaceCmd::SetActiveScope(ZoneScope::Exterior).into());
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
            .on_hover_text(lang.t("topbar.zone.indoor_tip"))
            .clicked()
            && !interior_active
        {
            commands.push(WorkspaceCmd::SetActiveScope(ZoneScope::Interior).into());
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
    let scope_objects = data.session.document.scope_objects(scope);
    let tip = || {
        let size_name = house_size_label(lang, data.session.document.shell.size);
        let limit_str = status.limit.to_string();
        let used_str = status.used.to_string();
        let limit_key = match scope {
            ZoneScope::Interior => "topbar.slots.interior_tip",
            ZoneScope::Exterior => "topbar.slots.exterior_tip",
        };
        let mut tip = lang.tf(
            limit_key,
            &[
                ("size", size_name),
                ("limit", &limit_str),
                ("used", &used_str),
            ],
        );
        if status.over_limit {
            let over = status.used.saturating_sub(status.limit).to_string();
            tip.push('\n');
            tip.push_str(&lang.tf("topbar.slots.over_limit_warning", &[("over", &over)]));
        }
        let hidden_count = scope_objects.iter().filter(|o| o.hidden).count();
        if hidden_count > 0 {
            let hidden = hidden_count.to_string();
            tip.push('\n');
            tip.push_str(&lang.tf("topbar.slots.hidden_count", &[("count", &hidden)]));
        }
        tip
    };
    attach_tip_lazy(
        ui.label(RichText::new(text).small().strong().color(color)),
        true,
        tip,
    );
}
