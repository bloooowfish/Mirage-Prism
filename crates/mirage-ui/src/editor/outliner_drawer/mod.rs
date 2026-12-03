mod model;
mod render;
mod rows;

pub(crate) use self::model::{
    GroupRowMeta, OutlinerCacheKey, OutlinerRangeCtx, OutlinerRow, OutlinerRowAnchor,
    compute_centered_scroll_offset, find_selected_row_idx,
};
#[cfg(test)]
pub(crate) use self::model::{
    RowActionTarget, build_outliner_rows, compute_row_action_target, sort_object_indices_with,
};
pub(crate) use self::rows::{draw_group_row, draw_object_row};

use egui::{Rect, Sense, TextStyle, Vec2};

use crate::i18n::UiLanguage;

pub(crate) use self::model::OutlinerFilterCounts;
use self::model::{collect_filter_counts, refresh_visible_rows_cache};
use self::render::{draw_outliner_footer, draw_outliner_header, draw_outliner_search_and_filter};
use super::icons::IconKind;
use super::theme;
use super::{EditorUiCommand, EditorUiContext, EditorUiState, OutlinerFilter, clamp_font_size};

pub const OUTLINER_ROW_SPACING_Y: f32 = 1.0;

pub fn outliner_row_height(font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    ((px + 6.0).round().clamp(18.0, 24.0) + 2.0).round()
}

pub(super) fn active_outliner_font_size(ui: &egui::Ui, fallback_font_size_px: f32) -> f32 {
    ui.style().text_styles.get(&TextStyle::Body).map_or_else(
        || super::panel_font_size_px(fallback_font_size_px),
        |f| clamp_font_size(f.size),
    )
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct OutlinerLayoutRects {
    pub header: Rect,
    pub list: Rect,
    pub footer: Rect,
}

pub fn draw_outliner_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let _ = draw_outliner_drawer_impl(ui, state, data, commands);
}

#[cfg(test)]
pub(crate) fn draw_outliner_drawer_measured(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> OutlinerLayoutRects {
    let (header, list, footer) = draw_outliner_drawer_impl(ui, state, data, commands);
    OutlinerLayoutRects {
        header,
        list,
        footer,
    }
}

fn draw_outliner_drawer_impl(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> (Rect, Rect, Rect) {
    let scope = data.session.active_scope();
    let objects = data.session.document.scope_objects(scope);
    let groups = data.session.document.scope_groups(scope);
    let selected_count = data.session.selection.len();
    let counts_key = (
        data.session.history.current_revision(),
        scope,
        objects.len(),
        data.validation.map_or(0, |v| v.error_object_count),
    );
    let counts = if state.outliner.cached_counts_key == Some(counts_key)
        && let Some(cached) = state.outliner.cached_counts
    {
        cached
    } else {
        let computed = collect_filter_counts(objects, data.validation);
        state.outliner.cached_counts_key = Some(counts_key);
        state.outliner.cached_counts = Some(computed);
        computed
    };
    let font_size = active_outliner_font_size(ui, state.prefs.font_size_px);
    let ctrl_h = theme::control_h(ui);
    let lang = state.prefs.ui_lang;

    let header = draw_outliner_header(ui, lang, counts, selected_count, ctrl_h, commands);
    draw_outliner_search_and_filter(ui, state, lang, counts);
    ui.add_space(theme::sp::S);

    let footer_h = ctrl_h + theme::sp::S * 2.0 + 1.0 + 4.0;
    let list_h = (ui.available_height() - footer_h).max(32.0);

    refresh_visible_rows_cache(state, data, objects, groups, scope);
    let rows = std::mem::take(&mut state.outliner.cached_rows);
    // Draw the list inside a fixed slot so any horizontal overflow from rows or the scroll
    // area cannot widen the parent's max_rect (which would push the footer's right-aligned
    // zone pill past the card clip).
    let (list_slot, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), list_h), Sense::hover());
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_slot)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list_ui.set_clip_rect(ui.clip_rect().intersect(list_slot));
    let list = if rows.is_empty() {
        state.outliner.suppress_next_auto_scroll = false;
        state.outliner.last_seen_primary = data.session.selection.primary();
        state.outliner.last_seen_scope = Some(scope);
        draw_outliner_empty_state(&mut list_ui, state, list_h, lang)
    } else {
        draw_outliner_row_list(
            &mut list_ui,
            &rows,
            list_h,
            font_size,
            state,
            data,
            commands,
        )
    };
    state.outliner.cached_rows = rows;

    let footer = draw_outliner_footer(ui, lang, data, ctrl_h, commands);
    (header, list, footer)
}

fn draw_outliner_empty_state(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    list_h: f32,
    lang: UiLanguage,
) -> Rect {
    let avail_w = ui.available_width();
    let has_filter = state.outliner.filter != OutlinerFilter::All;
    let has_search = !state.outliner.search.is_empty();
    let (icon, msg, action) = match state.outliner.filter {
        OutlinerFilter::Hidden => (
            IconKind::EyeOff,
            lang.t("outliner.empty_hidden"),
            Some(lang.t("outliner.clear_filter")),
        ),
        OutlinerFilter::Locked => (
            IconKind::Lock,
            lang.t("outliner.empty_locked"),
            Some(lang.t("outliner.clear_filter")),
        ),
        OutlinerFilter::Issues => (
            IconKind::Warning,
            lang.t("outliner.empty_issues"),
            Some(lang.t("outliner.clear_filter")),
        ),
        OutlinerFilter::All if has_search => (
            IconKind::Search,
            lang.t("outliner.empty_search"),
            Some(lang.t("outliner.clear_search_action")),
        ),
        OutlinerFilter::All => (IconKind::Outliner, lang.t("outliner.empty_none"), None),
    };
    let mut clear_clicked = false;
    let rect = ui
        .allocate_ui(Vec2::new(avail_w, list_h), |ui| {
            theme::VScroll::new("mp_outliner_empty_scroll")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    clear_clicked = theme::empty_state(ui, icon, msg, action);
                });
        })
        .response
        .rect;
    if clear_clicked && (has_filter || has_search) {
        state.outliner.filter = OutlinerFilter::All;
        state.outliner.search.clear();
    }
    rect
}

fn draw_outliner_row_list(
    ui: &mut egui::Ui,
    rows: &[OutlinerRow],
    list_h: f32,
    font_size: f32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let scope = data.session.active_scope();
    let objects = data.session.document.scope_objects(scope);
    let groups = data.session.document.scope_groups(scope);
    let row_h = outliner_row_height(font_size);

    let suppress = std::mem::take(&mut state.outliner.suppress_next_auto_scroll);
    let current_primary = data.session.selection.primary();
    let selection_changed = current_primary != state.outliner.last_seen_primary
        || state.outliner.last_seen_scope != Some(scope);
    state.outliner.last_seen_primary = current_primary;
    state.outliner.last_seen_scope = Some(scope);

    let scroll_offset = if selection_changed && !suppress && current_primary.is_some() {
        find_selected_row_idx(rows, objects, groups, &data.session.selection).map(|row_idx| {
            compute_centered_scroll_offset(
                row_idx,
                rows.len(),
                row_h,
                OUTLINER_ROW_SPACING_Y,
                list_h,
            )
        })
    } else {
        None
    };

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = OUTLINER_ROW_SPACING_Y;
        theme::VScroll::new("mp_outliner_scroll")
            .max_height(list_h)
            .auto_shrink([false, false])
            .hover_gate(true)
            .vertical_scroll_offset(scroll_offset)
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                let start = range.start;
                for (offset, row) in rows[range].iter().enumerate() {
                    let range_ctx = OutlinerRangeCtx {
                        rows,
                        objects,
                        groups,
                        row_idx: start + offset,
                    };
                    match row {
                        OutlinerRow::Group {
                            group_idx,
                            member_ids,
                            total_members,
                            all_hidden,
                        } => {
                            let meta = GroupRowMeta {
                                group: &groups[*group_idx],
                                member_ids,
                                total_members: *total_members,
                                all_hidden: *all_hidden,
                            };
                            draw_group_row(ui, &meta, Some(&range_ctx), state, data, commands);
                        }
                        OutlinerRow::Object { obj_idx, indented } => {
                            draw_object_row(
                                ui,
                                &objects[*obj_idx],
                                *indented,
                                Some(&range_ctx),
                                state,
                                data,
                                commands,
                            );
                        }
                    }
                }
            });
    })
    .response
    .rect
}
