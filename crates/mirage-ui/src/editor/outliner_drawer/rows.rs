use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, TextStyle, Vec2};

use crate::catalog::HousingCatalog;
use crate::housing_scene::ids::{ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::{ObjectGroup, PlacedObject};
use mirage_housing::editor::selection::SelectionMode;
use mirage_housing::editor::validation::ValidationSeverity;

use super::super::dye_picker::stain_color32;
use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, ButtonTone};
use super::super::validation_text::format_object_issues_tooltip;
use super::super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_BORDER, GLASS_DANGER,
    GLASS_MUTED, GLASS_TEXT, SelectionCmd, draw_icon_tile, resolve_object_name,
};
use super::model::{
    GroupRowMeta, OutlinerRangeCtx, RowActionTarget, collect_outliner_range_ids,
    compute_row_action_target_with,
};
use super::{active_outliner_font_size, outliner_row_height};

fn paint_row_background(ui: &egui::Ui, row_rect: Rect, selected: bool, hovered: bool) {
    if selected {
        ui.painter().rect_filled(
            row_rect,
            CornerRadius::same(theme::radius::CTRL),
            theme::GLASS_ACCENT_TINT,
        );
        theme::paint_left_accent_bar(ui.painter(), row_rect, GLASS_ACCENT);
    } else if hovered {
        ui.painter().rect_filled(
            row_rect,
            CornerRadius::same(theme::radius::CTRL),
            theme::GLASS_ROW_HOVER,
        );
    }
}

fn compute_row_right_reserve(
    ui: &egui::Ui,
    row_hovered: bool,
    hovered_w: f32,
    state_count: usize,
    btn_side: f32,
) -> f32 {
    // Trailing cluster = item spacing before it + its own leading `sp::S` pad + widgets.
    let trailing_pad = ui.spacing().item_spacing.x + theme::sp::S;
    let body = if row_hovered {
        hovered_w
    } else if state_count > 0 {
        state_count as f32 * (btn_side + theme::sp::XS)
    } else {
        0.0
    };
    trailing_pad + body
}

fn paint_state_indicator(ui: &mut egui::Ui, kind: IconKind, side: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let icon_side = (side * 0.62).clamp(10.0, 16.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    paint_icon(ui.painter(), icon_rect, kind, theme::GLASS_TEXT_DIM);
}

fn paint_trailing_state_indicators(ui: &mut egui::Ui, locked: bool, hidden: bool, btn_side: f32) {
    if locked {
        paint_state_indicator(ui, IconKind::Lock, btn_side);
    }
    if hidden {
        paint_state_indicator(ui, IconKind::EyeOff, btn_side);
    }
}

fn push_select_objects(
    ids: Vec<ObjectId>,
    mode: SelectionMode,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    commands.push(
        SelectionCmd::SelectObjects {
            ids,
            mode,
            drill_down: true,
        }
        .into(),
    );
    state.outliner.suppress_next_auto_scroll = true;
}

fn try_select_outliner_range(
    shift: bool,
    range_ctx: Option<&OutlinerRangeCtx<'_>>,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) -> bool {
    if shift
        && let Some(ctx) = range_ctx
        && let Some(anchor) = state.outliner.anchor()
        && let Some(range_ids) = collect_outliner_range_ids(ctx, anchor)
    {
        push_select_objects(range_ids, SelectionMode::Add, state, commands);
        return true;
    }
    false
}

fn handle_group_row_clicks(
    resp: &egui::Response,
    ui: &egui::Ui,
    row: &GroupRowMeta<'_>,
    range_ctx: Option<&OutlinerRangeCtx<'_>>,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if !resp.clicked() {
        return;
    }
    let gid = row.group.id;
    let mods = ui.input(|i| i.modifiers);
    if try_select_outliner_range(mods.shift, range_ctx, state, commands) {
        state.outliner.set_group_anchor(gid);
        return;
    }
    if row.member_ids.is_empty() {
        return;
    }
    let mode = if mods.ctrl || mods.command {
        let all_selected = row
            .member_ids
            .iter()
            .all(|id| data.session.selection.contains(*id));
        if all_selected {
            SelectionMode::Remove
        } else {
            SelectionMode::Add
        }
    } else {
        SelectionMode::Replace
    };
    push_select_objects(row.member_ids.to_vec(), mode, state, commands);
    state.outliner.set_group_anchor(gid);
}

pub(crate) fn draw_group_row(
    ui: &mut egui::Ui,
    row: &GroupRowMeta<'_>,
    range_ctx: Option<&OutlinerRangeCtx<'_>>,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let group = row.group;
    let any_selected = row
        .member_ids
        .iter()
        .any(|id| data.session.selection.contains(*id));
    let font_size = active_outliner_font_size(ui, state.prefs.font_size_px);
    let row_h = outliner_row_height(font_size);
    let btn_side = (row_h - 2.0).clamp(18.0, 24.0);
    let lang = state.prefs.ui_lang;

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let row_hovered = theme::row_hovered_in_scroll(ui, row_rect);
            paint_row_background(ui, row_rect, any_selected, row_hovered);
            ui.add_space(theme::sp::S);

            let chevron = if group.collapsed {
                IconKind::ChevronRight
            } else {
                IconKind::ChevronDown
            };
            let collapse_tip = if group.collapsed {
                lang.t("outliner.group_expand_tip")
            } else {
                lang.t("outliner.group_collapse_tip")
            };
            if theme::icon_btn(ui, chevron, ButtonTone::Ghost, true, collapse_tip).clicked() {
                commands.push(
                    SelectionCmd::ToggleGroupCollapsed {
                        id: group.id,
                        collapsed: !group.collapsed,
                    }
                    .into(),
                );
            }
            if let Some([r, g, b]) = group.color_rgb {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, Color32::from_rgb(r, g, b));
            }

            let state_count = usize::from(row.all_hidden) + usize::from(group.locked);
            let hovered_w = btn_side * 3.0 + theme::sp::XS * 3.0;
            let right_reserve =
                compute_row_right_reserve(ui, row_hovered, hovered_w, state_count, btn_side);
            let title_w = (ui.available_width() - right_reserve).max(40.0);
            let title = format!("{} ({})", group.name, row.total_members);
            let title_col = if row.all_hidden {
                GLASS_MUTED
            } else if any_selected || row_hovered {
                GLASS_TEXT
            } else {
                theme::GLASS_TEXT_DIM
            };
            let (title_rect, title_resp) =
                ui.allocate_exact_size(Vec2::new(title_w, btn_side), Sense::click());
            let title_font = TextStyle::Small.resolve(ui.style());
            ui.painter().with_clip_rect(title_rect).text(
                Pos2::new(title_rect.left(), title_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &title,
                title_font,
                title_col,
            );
            handle_group_row_clicks(&title_resp, ui, row, range_ctx, state, data, commands);

            draw_group_row_trailing(
                ui,
                group,
                row.all_hidden,
                row_hovered,
                btn_side,
                lang,
                commands,
            );
        },
    );
}

fn draw_group_row_trailing(
    ui: &mut egui::Ui,
    group: &ObjectGroup,
    all_hidden: bool,
    row_hovered: bool,
    btn_side: f32,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::XS;
        ui.add_space(theme::sp::S);
        if !row_hovered {
            paint_trailing_state_indicators(ui, group.locked, all_hidden, btn_side);
            return;
        }
        if theme::icon_btn(
            ui,
            IconKind::Ungroup,
            ButtonTone::Ghost,
            true,
            lang.t("outliner.group_ungroup_tip"),
        )
        .clicked()
        {
            commands.push(SelectionCmd::UngroupGroup(group.id).into());
        }
        let (lock_icon, lock_tip) = if group.locked {
            (IconKind::Lock, lang.t("outliner.group_unlock_tip"))
        } else {
            (IconKind::Unlock, lang.t("outliner.group_lock_tip"))
        };
        if theme::icon_btn(ui, lock_icon, ButtonTone::Ghost, true, lock_tip).clicked() {
            commands.push(
                SelectionCmd::ToggleGroupLocked {
                    id: group.id,
                    locked: !group.locked,
                }
                .into(),
            );
        }
        let (hide_icon, hide_tip) = if all_hidden {
            (IconKind::EyeOff, lang.t("outliner.group_show_tip"))
        } else {
            (IconKind::Eye, lang.t("outliner.group_hide_tip"))
        };
        if theme::icon_btn(ui, hide_icon, ButtonTone::Ghost, true, hide_tip).clicked() {
            commands.push(
                SelectionCmd::ToggleGroupHidden {
                    id: group.id,
                    hidden: !all_hidden,
                }
                .into(),
            );
        }
    });
}

fn show_object_issues_tooltip(
    resp: egui::Response,
    data: &EditorUiContext<'_>,
    obj_id: ObjectId,
    lang: UiLanguage,
    scope: ZoneScope,
) {
    let doc = &data.session.document;
    let catalog = data.catalog;
    let validation = data.validation;
    resp.on_hover_ui(|ui| {
        let issues = validation.map_or(&[][..], |v| v.issues_for(obj_id));
        let tip = format_object_issues_tooltip(issues, lang, catalog, scope, doc);
        ui.label(tip);
    });
}

pub(crate) fn draw_object_row(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    indented: bool,
    range_ctx: Option<&OutlinerRangeCtx<'_>>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let selected = data.session.selection.contains(obj.id);
    let scope = data.session.active_scope();
    let icon_id = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
        .map(|e| e.icon_id)
        .unwrap_or(0);
    let lang = state.prefs.ui_lang;
    let name = resolve_object_name(obj, scope, data.catalog, lang);

    let font_size = active_outliner_font_size(ui, state.prefs.font_size_px);
    let row_h = outliner_row_height(font_size);
    let icon_side = (row_h - 4.0).clamp(14.0, 22.0);
    let btn_side = (row_h - 2.0).clamp(16.0, 24.0);
    let group_locked = obj.group_id.is_some_and(|gid| {
        data.session
            .document
            .scope_groups(scope)
            .iter()
            .any(|g| g.id == gid && g.locked)
    });
    let target = compute_row_action_target_with(obj, group_locked, data.session, || {
        state.selection_summary.get(data.session).editable.len()
    });

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let row_hovered = theme::row_hovered_in_scroll(ui, row_rect);
            paint_row_background(ui, row_rect, selected, row_hovered);
            ui.add_space(theme::sp::S);
            if indented {
                ui.add_space(14.0);
            }
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                icon_id,
                Vec2::splat(icon_side),
            );
            draw_stain_dot(ui, obj.stain, data.catalog);
            let severity = data
                .validation
                .map_or(ValidationSeverity::Ok, |v| v.severity_for(obj.id));
            if severity != ValidationSeverity::Ok {
                let (dot_rect, dot_resp) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.0, GLASS_DANGER);
                show_object_issues_tooltip(dot_resp, data, obj.id, lang, scope);
            }

            let state_count = usize::from(obj.hidden) + usize::from(obj.locked);
            let hovered_w = if row_hovered {
                let trash_w = target
                    .batch_count
                    .map_or(btn_side, |n| measure_trash_badge_width(ui, n, btn_side));
                btn_side * 2.0 + trash_w + theme::sp::XS * 3.0
            } else {
                0.0
            };
            let right_reserve =
                compute_row_right_reserve(ui, row_hovered, hovered_w, state_count, btn_side);
            let text_w = (ui.available_width() - right_reserve).max(40.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(text_w, btn_side), Sense::click());
            let text_col = if obj.hidden {
                GLASS_MUTED.gamma_multiply(0.75)
            } else {
                GLASS_TEXT
            };
            ui.painter().with_clip_rect(rect).text(
                Pos2::new(rect.left(), rect.center().y),
                egui::Align2::LEFT_CENTER,
                &name,
                FontId::proportional(font_size),
                text_col,
            );

            handle_row_selection_clicks(&resp, ui, obj.id, range_ctx, state, commands);
            if severity != ValidationSeverity::Ok {
                show_object_issues_tooltip(resp, data, obj.id, lang, scope);
            }
            draw_object_row_trailing(ui, obj, row_hovered, &target, btn_side, state, commands);
        },
    );
}

fn draw_stain_dot(ui: &mut egui::Ui, stain: u8, catalog: Option<&HousingCatalog>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    if stain != 0 {
        let col = stain_color32(stain, catalog);
        ui.painter().circle_filled(rect.center(), 4.0, col);
        ui.painter()
            .circle_stroke(rect.center(), 4.0, Stroke::new(0.8, GLASS_BORDER));
    }
}

fn handle_row_selection_clicks(
    resp: &egui::Response,
    ui: &egui::Ui,
    id: ObjectId,
    range_ctx: Option<&OutlinerRangeCtx<'_>>,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    if resp.double_clicked() {
        commands.push(SelectionCmd::FocusObject(id).into());
        return;
    }
    if !resp.clicked() {
        return;
    }
    let mods = ui.input(|i| i.modifiers);
    if try_select_outliner_range(mods.shift, range_ctx, state, commands) {
        state.outliner.set_object_anchor(id);
        return;
    }
    let mode = if mods.ctrl || mods.command {
        SelectionMode::Toggle
    } else {
        SelectionMode::Replace
    };
    push_select_objects(vec![id], mode, state, commands);
    state.outliner.set_object_anchor(id);
}

fn measure_trash_badge_width(ui: &egui::Ui, count: usize, btn_side: f32) -> f32 {
    let font_id = TextStyle::Small.resolve(ui.style());
    let text_w = ui
        .painter()
        .layout_no_wrap(count.to_string(), font_id, GLASS_TEXT)
        .size()
        .x;
    (btn_side + text_w + 4.0).ceil()
}

fn draw_trash_badge_button(
    ui: &mut egui::Ui,
    count: usize,
    side: f32,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let font_id = TextStyle::Small.resolve(ui.style());
    let w = measure_trash_badge_width(ui, count, side);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, side), sense);

    let (bg, fg) = if !actual_enabled {
        (Color32::TRANSPARENT, theme::GLASS_DISABLED)
    } else if resp.is_pointer_button_down_on() {
        (theme::GLASS_DANGER_TINT_PRESSED, theme::GLASS_DANGER_TEXT)
    } else if resp.hovered() {
        (theme::GLASS_DANGER_TINT_HOVER, GLASS_DANGER)
    } else {
        (Color32::TRANSPARENT, GLASS_MUTED)
    };

    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, GLASS_ACCENT),
            StrokeKind::Outside,
        );
    }

    let icon_side = (side * 0.62).clamp(10.0, 18.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, IconKind::Trash, fg);

    let galley = painter.layout_no_wrap(count.to_string(), font_id, fg);
    let text_pos = Pos2::new(rect.left() + side, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, fg);

    if actual_enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

fn batch_or_single_tip(
    batch_count: Option<usize>,
    active: bool,
    batch_keys: (&'static str, &'static str),
    single_keys: (&'static str, &'static str),
    lang: UiLanguage,
) -> String {
    match (batch_count, active) {
        (Some(n), true) => lang.tf(batch_keys.0, &[("count", &n.to_string())]),
        (Some(n), false) => lang.tf(batch_keys.1, &[("count", &n.to_string())]),
        (None, true) => lang.t(single_keys.0).to_owned(),
        (None, false) => lang.t(single_keys.1).to_owned(),
    }
}

#[derive(Clone, Copy)]
enum RowToggle {
    Lock,
    Hide,
}

fn draw_object_toggle_btn(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    target: &RowActionTarget,
    kind: RowToggle,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    let (active, icons, batch_keys, single_keys) = match kind {
        RowToggle::Lock => (
            obj.locked,
            (IconKind::Lock, IconKind::Unlock),
            ("outliner.unlock_selected_tip", "outliner.lock_selected_tip"),
            ("outliner.unlock_item_tip", "outliner.lock_item_tip"),
        ),
        RowToggle::Hide => (
            obj.hidden,
            (IconKind::EyeOff, IconKind::Eye),
            ("outliner.show_selected_tip", "outliner.hide_selected_tip"),
            ("outliner.show_item_tip", "outliner.hide_item_tip"),
        ),
    };
    let batch_count = target.batch_count;
    let icon = if active { icons.0 } else { icons.1 };
    if !theme::icon_btn_lazy_tip(ui, icon, ButtonTone::Ghost, true, move || {
        batch_or_single_tip(batch_count, active, batch_keys, single_keys, lang)
    })
    .clicked()
    {
        return;
    }
    let next = !active;
    let cmd = match (kind, target.batch_count.is_some()) {
        (RowToggle::Lock, true) => SelectionCmd::SetObjectsLocked {
            ids: target.target_ids.clone(),
            locked: next,
        },
        (RowToggle::Lock, false) => SelectionCmd::ToggleObjectLocked {
            id: obj.id,
            locked: next,
        },
        (RowToggle::Hide, true) => SelectionCmd::SetObjectsHidden {
            ids: target.target_ids.clone(),
            hidden: next,
        },
        (RowToggle::Hide, false) => SelectionCmd::ToggleObjectHidden {
            id: obj.id,
            hidden: next,
        },
    };
    commands.push(cmd.into());
}

fn draw_object_row_trailing(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    row_hovered: bool,
    target: &RowActionTarget,
    btn_side: f32,
    state: &EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::XS;
        ui.add_space(theme::sp::S);
        if !row_hovered {
            paint_trailing_state_indicators(ui, obj.locked, obj.hidden, btn_side);
            return;
        }

        let delete_clicked = if target.batch_count.is_some() {
            let n = target.deletable_count;
            let tip = if n == 0 {
                lang.t("inspector.all_selected_locked").to_owned()
            } else {
                let count_str = n.to_string();
                let base = lang.tf("outliner.delete_selected_tip", &[("count", &count_str)]);
                state
                    .prefs
                    .keybinds
                    .hint_suffix(crate::keybinds::ShortcutAction::DeleteSelection, &base)
            };
            draw_trash_badge_button(ui, n, btn_side, target.can_delete, &tip).clicked()
        } else {
            let tip = lang.t("outliner.delete_item_tip");
            theme::icon_btn(
                ui,
                IconKind::Trash,
                ButtonTone::Danger,
                target.can_delete,
                tip,
            )
            .clicked()
        };
        if delete_clicked {
            if target.batch_count.is_some() {
                commands.push(SelectionCmd::DeleteSelected.into());
            } else {
                commands.push(SelectionCmd::DeleteObjects(vec![obj.id]).into());
            }
        }

        draw_object_toggle_btn(ui, obj, target, RowToggle::Lock, lang, commands);
        draw_object_toggle_btn(ui, obj, target, RowToggle::Hide, lang, commands);
    });
}
