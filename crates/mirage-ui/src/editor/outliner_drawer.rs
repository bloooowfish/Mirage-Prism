use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use egui::{
    Color32, CornerRadius, FontId, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextStyle, Vec2,
};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::PlacementCategory;
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use mirage_housing::editor::EditorSession;
use mirage_housing::editor::document::{ObjectGroup, PlacedObject, group_subtree_ids};
use mirage_housing::editor::selection::{SelectionMode, SelectionState};
use mirage_housing::editor::validation::{ValidationReport, ValidationSeverity};

use super::dye_picker::stain_color32;
use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone};
use super::top_bar::{draw_slot_counter, draw_zone_pill};
use super::validation_text::{format_object_issues_tooltip, format_report_summary_tooltip};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_BORDER, GLASS_DANGER,
    GLASS_MUTED, GLASS_OK, GLASS_TEXT, OutlinerDrawerState, OutlinerFilter, OutlinerSort,
    clamp_font_size, draw_icon_tile, matches_folded_query, resolve_object_name, rgba_glass,
};

pub const OUTLINER_ROW_SPACING_Y: f32 = 1.0;

pub fn outliner_row_height(font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    ((px + 6.0).round().clamp(18.0, 24.0) + 2.0).round()
}

fn active_outliner_font_size(ui: &egui::Ui, fallback_font_size_px: f32) -> f32 {
    ui.style().text_styles.get(&TextStyle::Body).map_or_else(
        || super::panel_font_size_px(fallback_font_size_px),
        |f| clamp_font_size(f.size),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutlinerCacheKey {
    pub doc_id: String,
    pub revision: u64,
    pub scope: ZoneScope,
    pub filter: OutlinerFilter,
    pub sort: OutlinerSort,
    pub search: String,
    pub groups_collapsed_hash: u64,
    pub objects_len: usize,
    pub groups_len: usize,
    pub validation_sig: u64,
    pub catalog_sig: Option<(ExhLang, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutlinerRowAnchor {
    Group(GroupId),
    Object(ObjectId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OutlinerRow {
    Group {
        group_idx: usize,
        member_ids: Vec<ObjectId>,
        total_members: usize,
        all_hidden: bool,
    },
    Object {
        obj_idx: usize,
        indented: bool,
    },
}

pub(crate) struct GroupRowMeta<'a> {
    pub group: &'a ObjectGroup,
    pub member_ids: &'a [ObjectId],
    pub total_members: usize,
    pub all_hidden: bool,
}

pub(crate) struct OutlinerRangeCtx<'a> {
    pub rows: &'a [OutlinerRow],
    pub objects: &'a [PlacedObject],
    pub groups: &'a [ObjectGroup],
    pub row_idx: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowActionTarget {
    pub batch_count: Option<usize>,
    pub target_ids: Vec<ObjectId>,
    pub can_delete: bool,
}

pub(crate) fn compute_row_action_target(
    obj: &PlacedObject,
    group_locked: bool,
    session: &EditorSession,
    scope: ZoneScope,
) -> RowActionTarget {
    if session.selection.contains(obj.id) && session.selection.len() >= 2 {
        let (editable, _) = session
            .selection
            .partition_editable(&session.document, scope);
        RowActionTarget {
            batch_count: Some(session.selection.len()),
            target_ids: session.selection.ordered_ids().to_vec(),
            can_delete: !editable.is_empty(),
        }
    } else {
        RowActionTarget {
            batch_count: None,
            target_ids: vec![obj.id],
            can_delete: !obj.locked && !group_locked,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct OutlinerFilterCounts {
    total: usize,
    hidden: usize,
    locked: usize,
    err_objs: usize,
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

fn collect_filter_counts(
    objects: &[PlacedObject],
    validation: Option<&ValidationReport>,
) -> OutlinerFilterCounts {
    let mut hidden = 0usize;
    let mut locked = 0usize;
    for obj in objects {
        if obj.hidden {
            hidden += 1;
        }
        if obj.locked {
            locked += 1;
        }
    }
    let err_objs = validation.map_or(0, |v| v.error_object_count);
    OutlinerFilterCounts {
        total: objects.len(),
        hidden,
        locked,
        err_objs,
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
    let counts = collect_filter_counts(objects, data.validation);
    let font_size = active_outliner_font_size(ui, state.font_size_px);
    let ctrl_h = theme::control_h(ui);
    let lang = state.ui_lang;

    let header = draw_outliner_header(
        ui,
        lang,
        counts.total,
        selected_count,
        counts.hidden,
        ctrl_h,
        commands,
    );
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

pub(crate) fn compute_centered_scroll_offset(
    row_idx: usize,
    row_count: usize,
    row_h: f32,
    row_spacing_y: f32,
    viewport_h: f32,
) -> f32 {
    if row_count == 0 || row_idx >= row_count || !viewport_h.is_finite() || viewport_h <= 0.0 {
        return 0.0;
    }
    let stride = row_h + row_spacing_y;
    let total_h = (row_count as f32 * stride - row_spacing_y).max(0.0);
    let max_offset = (total_h - viewport_h).max(0.0);
    let row_center = row_idx as f32 * stride + row_h * 0.5;
    (row_center - viewport_h * 0.5).clamp(0.0, max_offset)
}

fn find_row_idx_for_object(
    rows: &[OutlinerRow],
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    target: ObjectId,
) -> Option<usize> {
    if let Some(idx) = rows.iter().position(|row| {
        matches!(
            row,
            OutlinerRow::Object { obj_idx, .. } if objects[*obj_idx].id == target
        )
    }) {
        return Some(idx);
    }
    let target_gid = objects
        .iter()
        .find(|obj| obj.id == target)
        .and_then(|obj| obj.group_id)?;
    rows.iter().position(|row| {
        matches!(
            row,
            OutlinerRow::Group { group_idx, .. }
                if group_subtree_ids(groups, groups[*group_idx].id).contains(&target_gid)
        )
    })
}

pub(crate) fn find_selected_row_idx(
    rows: &[OutlinerRow],
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    selection: &SelectionState,
) -> Option<usize> {
    if let Some(primary) = selection.primary()
        && let Some(idx) = find_row_idx_for_object(rows, objects, groups, primary)
    {
        return Some(idx);
    }
    selection
        .ordered_ids()
        .iter()
        .find_map(|&id| find_row_idx_for_object(rows, objects, groups, id))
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

fn estimate_header_actions_width(
    ui: &egui::Ui,
    clear_lbl: &str,
    unhide_lbl: &str,
    has_selected: bool,
    has_hidden: bool,
) -> f32 {
    let font_id = ui
        .style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(12.0));
    let min_w = theme::control_h(ui);
    let pad_x = theme::sp::L * 2.0;
    let mut w = 0.0f32;
    if has_selected {
        let txt_w = ui
            .painter()
            .layout_no_wrap(clear_lbl.to_owned(), font_id.clone(), GLASS_TEXT)
            .size()
            .x;
        w += (txt_w + pad_x).ceil().max(min_w);
    }
    if has_hidden {
        if w > 0.0 {
            w += 3.0;
        }
        let txt_w = ui
            .painter()
            .layout_no_wrap(unhide_lbl.to_owned(), font_id, GLASS_TEXT)
            .size()
            .x;
        w += (txt_w + pad_x).ceil().max(min_w);
    }
    if w > 0.0 {
        w += 4.0;
    }
    w
}

fn draw_outliner_header(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    total: usize,
    selected: usize,
    hidden: usize,
    row_h: f32,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let clear_lbl = lang.t("outliner.clear_btn");
    let unhide_lbl = lang.t("outliner.show_all_btn");
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            ui.strong(lang.t("outliner.title"));
            let total_str = total.to_string();
            let summary = if selected > 0 {
                let selected_str = selected.to_string();
                lang.tf(
                    "outliner.header_summary_selected",
                    &[("total", &total_str), ("selected", &selected_str)],
                )
            } else {
                lang.tf("outliner.header_summary", &[("total", &total_str)])
            };
            let right_reserve =
                estimate_header_actions_width(ui, clear_lbl, unhide_lbl, selected > 0, hidden > 0);
            let summary_w = (ui.available_width() - right_reserve).max(20.0);
            ui.allocate_ui_with_layout(
                Vec2::new(summary_w, row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&summary).small().color(GLASS_MUTED))
                            .truncate(),
                    );
                },
            );
            if selected > 0 || hidden > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    if selected > 0
                        && theme::toned_button(ui, clear_lbl, ButtonTone::Ghost, false, true)
                            .on_hover_text(lang.t("outliner.clear_selection_tip"))
                            .clicked()
                    {
                        commands.push(EditorUiCommand::ClearSelection);
                    }
                    if hidden > 0
                        && theme::toned_button(ui, unhide_lbl, ButtonTone::Ghost, false, true)
                            .on_hover_text(lang.t("outliner.unhide_all_tip"))
                            .clicked()
                    {
                        commands.push(EditorUiCommand::UnhideAll);
                    }
                });
            }
        },
    )
    .response
    .rect
}

fn draw_outliner_footer(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    row_h: f32,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        theme::hairline(ui);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                draw_slot_counter(ui, lang, data);
                if let Some(report) = data.validation {
                    draw_validation_footer_badge(ui, lang, report, data, commands);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::S;
                    draw_zone_pill(ui, lang, data, commands);
                });
            },
        );
    })
    .response
    .rect
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValidationBadgeKind {
    Valid,
    Error(usize),
}

/// Paints the badge glyph so its visual height is roughly `extent` (normally the digit cap height
/// of the adjacent count text) centred on `center`.
fn paint_validation_badge_icon(
    painter: &egui::Painter,
    center: Pos2,
    extent: f32,
    kind: ValidationBadgeKind,
    color: Color32,
) {
    let r = (extent * 0.62).clamp(3.0, 6.2);
    let stroke_w = (extent * 0.17).clamp(1.25, 1.8);
    let stroke = Stroke::new(stroke_w, color);
    match kind {
        ValidationBadgeKind::Valid => {
            let pts = vec![
                center + Vec2::new(-r * 0.92, r * 0.05),
                center + Vec2::new(-r * 0.20, r * 0.78),
                center + Vec2::new(r * 0.96, -r * 0.78),
            ];
            painter.add(egui::Shape::Path(egui::epaint::PathShape::line(
                pts, stroke,
            )));
        }
        ValidationBadgeKind::Error(_) => {
            let d = r * 0.76;
            painter.line_segment(
                [center + Vec2::new(-d, -d), center + Vec2::new(d, d)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(d, -d), center + Vec2::new(-d, d)],
                stroke,
            );
        }
    }
}

/// Vertical ink extent `(top, bottom)` of all visible glyphs, relative to the galley origin.
pub(crate) fn galley_ink_span_y(galley: &egui::Galley) -> Option<(f32, f32)> {
    let mut top = f32::INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for row in &galley.rows {
        for glyph in &row.glyphs {
            if glyph.uv_rect.size.y <= 0.0 {
                continue;
            }
            let t = glyph.pos.y + glyph.uv_rect.offset.y;
            top = top.min(t);
            bottom = bottom.max(t + glyph.uv_rect.size.y);
        }
    }
    (top.is_finite() && bottom > top).then_some((top, bottom))
}

fn draw_validation_footer_badge(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    report: &ValidationReport,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let (kind, fg, bg) = if report.has_errors() {
        let count = report.summary_violation_count();
        (
            ValidationBadgeKind::Error(count),
            GLASS_DANGER,
            rgba_glass(72, 24, 28, 120),
        )
    } else {
        (
            ValidationBadgeKind::Valid,
            GLASS_OK,
            rgba_glass(24, 58, 36, 110),
        )
    };
    let active = data.show_validation_highlights;
    let eff_fg = if active { fg } else { fg.gamma_multiply(0.55) };
    let eff_bg = if active {
        bg
    } else {
        rgba_glass(24, 28, 38, 110)
    };

    // Size the badge to the small text row (like the adjacent "595 / 600" label) instead of a
    // full control height, so it reads as an inline status chip rather than a button.
    let font_id = TextStyle::Small.resolve(ui.style());
    let count_galley = match kind {
        ValidationBadgeKind::Valid => None,
        ValidationBadgeKind::Error(count) => Some(ui.painter().layout_no_wrap(
            count.to_string(),
            font_id.clone(),
            eff_fg,
        )),
    };
    let text_row_h = ui.fonts(|f| f.row_height(&font_id));
    let badge_h = (text_row_h + 4.0).round().min(theme::control_h(ui));
    let (ink_top, ink_bottom) = count_galley
        .as_ref()
        .and_then(|g| galley_ink_span_y(g))
        .unwrap_or((text_row_h * 0.22, text_row_h * 0.78));
    let ink_h = (ink_bottom - ink_top).max(5.0);
    let icon_w = (ink_h * 1.15).ceil();
    let pad_x = theme::sp::S + 1.0;
    let gap = 3.0;
    let width = match &count_galley {
        Some(galley) => pad_x + icon_w + gap + galley.size().x + pad_x,
        None => pad_x * 2.0 + icon_w,
    };

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.ceil(), badge_h), Sense::click());
    let hovered = resp.hovered();
    let draw_bg = if hovered {
        eff_bg.gamma_multiply(1.25)
    } else {
        eff_bg
    };

    // Optical centring: the count text keeps the same line-box centring as the adjacent
    // "595 / 600" label (so both share a baseline), while the chip background and the icon are
    // centred on the digits' ink box instead of the line box (which carries descender space).
    let line_top = rect.center().y - text_row_h * 0.5;
    let ink_center_y = line_top + (ink_top + ink_bottom) * 0.5;
    let chip = rect.translate(Vec2::new(0.0, (ink_center_y - rect.center().y).round()));
    let painter = ui.painter();
    painter.rect_filled(chip, CornerRadius::same(theme::radius::CTRL), draw_bg);

    let icon_center = Pos2::new(rect.left() + pad_x + icon_w * 0.5, ink_center_y);
    paint_validation_badge_icon(painter, icon_center, ink_h, kind, eff_fg);

    if let Some(galley) = count_galley {
        let text_pos = Pos2::new(rect.left() + pad_x + icon_w + gap, line_top);
        painter.galley(text_pos, galley, eff_fg);
    }

    let doc = &data.session.document;
    let catalog = data.catalog;
    let clicked = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            let tip = format_report_summary_tooltip(report, active, lang, catalog, scope, doc);
            ui.label(tip);
        })
        .clicked();
    if clicked {
        commands.push(EditorUiCommand::SetShowValidationHighlights(!active));
    }
}

fn draw_outliner_search_and_filter(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang: UiLanguage,
    counts: OutlinerFilterCounts,
) {
    let ctrl_h = theme::control_h(ui);
    ui.add_space(theme::sp::S);
    ui.horizontal(|ui| {
        let w = (ui.available_width()
            - if state.outliner.search.is_empty() {
                0.0
            } else {
                ctrl_h + theme::sp::M
            })
        .max(80.0);
        ui.scope(|ui| {
            theme::apply_recessed_input_visuals(ui);
            ui.add(
                egui::TextEdit::singleline(&mut state.outliner.search)
                    .desired_width(w)
                    .hint_text(lang.t("outliner.search_hint")),
            );
        });
        if !state.outliner.search.is_empty()
            && theme::icon_btn(
                ui,
                IconKind::Close,
                ButtonTone::Ghost,
                true,
                lang.t("outliner.clear_search"),
            )
            .clicked()
        {
            state.outliner.search.clear();
        }
    });
    ui.add_space(3.0);

    let avail_w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, ctrl_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            draw_filter_segments(ui, &mut state.outliner.filter, lang, counts);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                draw_sort_dropdown_button(ui, &mut state.outliner.sort, lang);
            });
        },
    );
}

fn filter_segment_corner(idx: usize, len: usize) -> CornerRadius {
    let r = theme::radius::CTRL;
    CornerRadius {
        nw: if idx == 0 { r } else { 0 },
        sw: if idx == 0 { r } else { 0 },
        ne: if idx + 1 == len { r } else { 0 },
        se: if idx + 1 == len { r } else { 0 },
    }
}

fn draw_filter_segments(
    ui: &mut egui::Ui,
    current: &mut OutlinerFilter,
    lang: UiLanguage,
    counts: OutlinerFilterCounts,
) {
    let issue_objs = counts.err_objs;
    let total_str = counts.total.to_string();
    let hidden_str = counts.hidden.to_string();
    let locked_str = counts.locked.to_string();
    let err_str = counts.err_objs.to_string();
    let issues_tip = lang.tf("outliner.filter_issues_tip", &[("count", &err_str)]);
    let segments = [
        (
            OutlinerFilter::All,
            IconKind::Outliner,
            counts.total,
            None,
            lang.tf("outliner.filter_all_tip", &[("count", &total_str)]),
        ),
        (
            OutlinerFilter::Hidden,
            IconKind::EyeOff,
            counts.hidden,
            None,
            lang.tf("outliner.filter_hidden_tip", &[("count", &hidden_str)]),
        ),
        (
            OutlinerFilter::Locked,
            IconKind::Lock,
            counts.locked,
            None,
            lang.tf("outliner.filter_locked_tip", &[("count", &locked_str)]),
        ),
        (
            OutlinerFilter::Issues,
            IconKind::Warning,
            issue_objs,
            (counts.err_objs > 0).then_some(GLASS_DANGER),
            issues_tip,
        ),
    ];

    let h = theme::control_h(ui);
    let small_font = TextStyle::Small.resolve(ui.style());
    let icon_side = (h * 0.58).clamp(10.0, 15.0);
    let len = segments.len();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (idx, (flt, icon, count, tint, tip)) in segments.into_iter().enumerate() {
            let selected = *current == flt;
            let count_galley = (count > 0).then(|| {
                let col = if selected {
                    theme::GLASS_ACCENT_TEXT
                } else {
                    tint.unwrap_or(theme::GLASS_TEXT_DIM)
                };
                ui.painter()
                    .layout_no_wrap(count.to_string(), small_font.clone(), col)
            });
            let pad_x = theme::sp::S;
            let content_w = match &count_galley {
                Some(g) => icon_side + 3.0 + g.size().x,
                None => icon_side,
            };
            let w = (pad_x * 2.0 + content_w).ceil().max(h);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
            let (bg, icon_fg) = if selected {
                let bg = if resp.hovered() {
                    theme::GLASS_ACCENT_TINT_HOVER
                } else {
                    theme::GLASS_ACCENT_TINT
                };
                (bg, tint.unwrap_or(theme::GLASS_ACCENT_TEXT))
            } else if resp.is_pointer_button_down_on() {
                (theme::GLASS_FILL_PRESSED, tint.unwrap_or(GLASS_TEXT))
            } else if resp.hovered() {
                (theme::GLASS_FILL_HOVER, tint.unwrap_or(GLASS_TEXT))
            } else {
                (
                    theme::GLASS_FILL_SUBTLE,
                    tint.unwrap_or(theme::GLASS_TEXT_DIM),
                )
            };
            let cr = filter_segment_corner(idx, len);
            let painter = ui.painter();
            painter.rect_filled(rect, cr, bg);
            if resp.has_focus() {
                painter.rect_stroke(
                    rect,
                    cr,
                    Stroke::new(1.5, GLASS_ACCENT),
                    StrokeKind::Outside,
                );
            }

            let left = rect.center().x - content_w * 0.5;
            let icon_rect = Rect::from_center_size(
                Pos2::new(left + icon_side * 0.5, rect.center().y),
                Vec2::splat(icon_side),
            );
            paint_icon(painter, icon_rect, icon, icon_fg);
            if let Some(galley) = count_galley {
                let text_col = if selected {
                    Color32::WHITE
                } else {
                    tint.unwrap_or(theme::GLASS_TEXT_DIM)
                };
                let text_pos = Pos2::new(
                    left + icon_side + 3.0,
                    rect.center().y - galley.size().y * 0.5,
                );
                painter.galley(text_pos, galley, text_col);
            }

            if resp.on_hover_text(tip).clicked() && !selected {
                *current = flt;
            }
        }
    });
}

fn draw_sort_dropdown_button(ui: &mut egui::Ui, current: &mut OutlinerSort, lang: UiLanguage) {
    let popup_id = ui.make_persistent_id("mp_outliner_sort_popup");
    let tone = if *current == OutlinerSort::PlacementOrder {
        ButtonTone::Secondary
    } else {
        ButtonTone::Primary
    };
    let tip = lang.tf(
        "outliner.sort_button_tip",
        &[("sort", current.label_for(lang))],
    );
    let resp = theme::icon_btn(ui, IconKind::Sort, tone, true, &tip);
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(136.0);
            for sort in OutlinerSort::ALL {
                let selected = *current == sort;
                if ui
                    .selectable_label(selected, sort.label_for(lang))
                    .clicked()
                {
                    *current = sort;
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        },
    );
}

fn hash_groups_collapsed(groups: &[ObjectGroup]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for g in groups {
        g.id.0.get().hash(&mut hasher);
        g.collapsed.hash(&mut hasher);
    }
    hasher.finish()
}

fn compute_validation_sig(validation: Option<&ValidationReport>) -> u64 {
    let Some(report) = validation else {
        return 0;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut hasher);
    report.error_object_count.hash(&mut hasher);
    report.total_errors.hash(&mut hasher);
    report.per_object.len().hash(&mut hasher);
    let mut order_independent = 0u64;
    for (id, val) in &report.per_object {
        let entry_mix = id.0.get().wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (val.worst as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        order_independent ^= entry_mix;
    }
    order_independent.hash(&mut hasher);
    hasher.finish()
}

fn refresh_visible_rows_cache(
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
) {
    let key = OutlinerCacheKey {
        doc_id: data.session.document.meta.id.as_str().to_owned(),
        revision: data.session.history.current_revision(),
        scope,
        filter: state.outliner.filter,
        sort: state.outliner.sort,
        search: state.outliner.search.clone(),
        groups_collapsed_hash: hash_groups_collapsed(groups),
        objects_len: objects.len(),
        groups_len: groups.len(),
        validation_sig: compute_validation_sig(data.validation),
        catalog_sig: data.catalog.map(|c| (c.active_lang, c.furniture.len())),
    };
    let live_height_gesture = data.session.history.gesture_active()
        && matches!(
            state.outliner.sort,
            OutlinerSort::HeightDesc | OutlinerSort::HeightAsc
        );
    if !live_height_gesture && state.outliner.cached_key.as_ref() == Some(&key) {
        return;
    }
    state.outliner.cached_rows = build_outliner_rows(
        &state.outliner,
        objects,
        groups,
        scope,
        data.catalog,
        data.validation,
    );
    state.outliner.cached_key = if live_height_gesture { None } else { Some(key) };
}

pub(crate) fn build_outliner_rows(
    outliner: &OutlinerDrawerState,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    validation: Option<&ValidationReport>,
) -> Vec<OutlinerRow> {
    let query = fold_text(&outliner.search);
    let mut by_group: HashMap<GroupId, Vec<usize>> = HashMap::new();
    let mut ungrouped: Vec<usize> = Vec::new();

    for (idx, obj) in objects.iter().enumerate() {
        if !passes_object_filter(obj, outliner.filter, &query, catalog, scope, validation) {
            continue;
        }
        if let Some(gid) = obj.group_id
            && groups.iter().any(|g| g.id == gid)
        {
            by_group.entry(gid).or_default().push(idx);
        } else {
            ungrouped.push(idx);
        }
    }

    let mut rows = Vec::with_capacity(groups.len() + objects.len());
    for (g_idx, group) in groups.iter().enumerate() {
        let mut matched = by_group.remove(&group.id).unwrap_or_default();
        sort_object_indices(&mut matched, objects, scope, catalog, outliner.sort);
        let group_matches = query.is_empty() || fold_text(&group.name).contains(&query);
        if matched.is_empty() && (!group_matches || outliner.filter != OutlinerFilter::All) {
            continue;
        }
        let subtree_ids = group_subtree_ids(groups, group.id);
        let mut total_members = 0usize;
        let mut visible_members: Vec<ObjectId> = Vec::new();
        for o in objects {
            if o.group_id.is_some_and(|gid| subtree_ids.contains(&gid)) {
                total_members += 1;
                if !o.hidden {
                    visible_members.push(o.id);
                }
            }
        }
        let all_hidden = if total_members > 0 {
            visible_members.is_empty()
        } else {
            group.hidden
        };
        rows.push(OutlinerRow::Group {
            group_idx: g_idx,
            member_ids: visible_members,
            total_members,
            all_hidden,
        });
        if !group.collapsed || !query.is_empty() || outliner.filter == OutlinerFilter::Issues {
            for obj_idx in matched {
                rows.push(OutlinerRow::Object {
                    obj_idx,
                    indented: true,
                });
            }
        }
    }

    sort_object_indices(&mut ungrouped, objects, scope, catalog, outliner.sort);
    for obj_idx in ungrouped {
        rows.push(OutlinerRow::Object {
            obj_idx,
            indented: false,
        });
    }
    rows
}

fn placement_category_rank(category: Option<PlacementCategory>) -> u8 {
    match category {
        Some(PlacementCategory::Floor) => 0,
        Some(PlacementCategory::Table) => 1,
        Some(PlacementCategory::Tabletop) => 2,
        Some(PlacementCategory::WallMounted) => 3,
        Some(PlacementCategory::Rug) => 4,
        Some(PlacementCategory::OutdoorFurnishing) => 5,
        None => 6,
    }
}

fn sort_object_indices(
    indices: &mut [usize],
    objects: &[PlacedObject],
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    sort: OutlinerSort,
) {
    sort_object_indices_with(
        indices,
        objects,
        sort,
        |obj| {
            catalog
                .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
                .map_or(u16::MAX, |e| e.sort_key)
        },
        |obj| {
            catalog
                .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
                .map(|e| e.category)
        },
    );
}

pub(crate) fn sort_object_indices_with(
    indices: &mut [usize],
    objects: &[PlacedObject],
    sort: OutlinerSort,
    sort_key_of: impl Fn(&PlacedObject) -> u16,
    category_of: impl Fn(&PlacedObject) -> Option<PlacementCategory>,
) {
    match sort {
        OutlinerSort::PlacementOrder => {}
        OutlinerSort::Kind => {
            indices.sort_by_cached_key(|&idx| {
                let obj = &objects[idx];
                (sort_key_of(obj), obj.catalog_id, obj.id.0.get())
            });
        }
        OutlinerSort::Category => {
            indices.sort_by_cached_key(|&idx| {
                let obj = &objects[idx];
                (
                    placement_category_rank(category_of(obj)),
                    sort_key_of(obj),
                    obj.catalog_id,
                    obj.id.0.get(),
                )
            });
        }
        OutlinerSort::HeightDesc => {
            indices.sort_by(|&a, &b| {
                let oa = &objects[a];
                let ob = &objects[b];
                ob.transform.pos[1]
                    .total_cmp(&oa.transform.pos[1])
                    .then_with(|| oa.id.0.get().cmp(&ob.id.0.get()))
            });
        }
        OutlinerSort::HeightAsc => {
            indices.sort_by(|&a, &b| {
                let oa = &objects[a];
                let ob = &objects[b];
                oa.transform.pos[1]
                    .total_cmp(&ob.transform.pos[1])
                    .then_with(|| oa.id.0.get().cmp(&ob.id.0.get()))
            });
        }
    }
}

fn passes_object_filter(
    obj: &PlacedObject,
    filter: OutlinerFilter,
    query: &str,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    validation: Option<&ValidationReport>,
) -> bool {
    let state_ok = match filter {
        OutlinerFilter::All => true,
        OutlinerFilter::Hidden => obj.hidden,
        OutlinerFilter::Locked => obj.locked,
        OutlinerFilter::Issues => {
            validation.is_some_and(|v| v.severity_for(obj.id) != ValidationSeverity::Ok)
        }
    };
    if !state_ok {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let label_folded = fold_text(&obj.label);
    if !label_folded.is_empty() && label_folded.contains(query) {
        return true;
    }
    let id_text = obj.catalog_id.to_string();
    if let Some(entry) = catalog.and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id)) {
        return matches_folded_query(
            &entry.name_folded,
            &entry.alias_folded,
            &entry.chosung,
            &id_text,
            query,
        );
    }
    id_text.contains(query)
}

fn paint_state_indicator(ui: &mut egui::Ui, kind: IconKind, side: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let icon_side = (side * 0.62).clamp(10.0, 16.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_side));
    paint_icon(ui.painter(), icon_rect, kind, theme::GLASS_TEXT_DIM);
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
    if mods.shift
        && let Some(ctx) = range_ctx
        && let Some(anchor) = state.outliner.anchor()
        && let Some(range_ids) = collect_outliner_range_ids(ctx, anchor)
    {
        commands.push(EditorUiCommand::SelectObjects {
            ids: range_ids,
            mode: SelectionMode::Add,
            drill_down: true,
        });
        state.outliner.suppress_next_auto_scroll = true;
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
    commands.push(EditorUiCommand::SelectObjects {
        ids: row.member_ids.to_vec(),
        mode,
        drill_down: true,
    });
    state.outliner.suppress_next_auto_scroll = true;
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
    let font_size = active_outliner_font_size(ui, state.font_size_px);
    let row_h = outliner_row_height(font_size);
    let btn_side = (row_h - 2.0).clamp(18.0, 24.0);
    let lang = state.ui_lang;

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let row_hovered = theme::row_hovered_in_scroll(ui, row_rect);
            if any_selected {
                ui.painter().rect_filled(
                    row_rect,
                    CornerRadius::same(theme::radius::CTRL),
                    theme::GLASS_ACCENT_TINT,
                );
                theme::paint_left_accent_bar(ui.painter(), row_rect, GLASS_ACCENT);
            } else if row_hovered {
                ui.painter().rect_filled(
                    row_rect,
                    CornerRadius::same(theme::radius::CTRL),
                    theme::GLASS_ROW_HOVER,
                );
            }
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
                commands.push(EditorUiCommand::ToggleGroupCollapsed {
                    id: group.id,
                    collapsed: !group.collapsed,
                });
            }
            if let Some([r, g, b]) = group.color_rgb {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, Color32::from_rgb(r, g, b));
            }

            let state_count = usize::from(row.all_hidden) + usize::from(group.locked);
            let trailing_pad = ui.spacing().item_spacing.x + theme::sp::S;
            let right_reserve = trailing_pad
                + if row_hovered {
                    btn_side * 3.0 + theme::sp::XS * 3.0
                } else if state_count > 0 {
                    state_count as f32 * (btn_side + theme::sp::XS)
                } else {
                    0.0
                };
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
        if row_hovered {
            if theme::icon_btn(
                ui,
                IconKind::Ungroup,
                ButtonTone::Ghost,
                true,
                lang.t("outliner.group_ungroup_tip"),
            )
            .clicked()
            {
                commands.push(EditorUiCommand::UngroupGroup(group.id));
            }
            if theme::icon_btn(
                ui,
                if group.locked {
                    IconKind::Lock
                } else {
                    IconKind::Unlock
                },
                ButtonTone::Ghost,
                true,
                if group.locked {
                    lang.t("outliner.group_unlock_tip")
                } else {
                    lang.t("outliner.group_lock_tip")
                },
            )
            .clicked()
            {
                commands.push(EditorUiCommand::ToggleGroupLocked {
                    id: group.id,
                    locked: !group.locked,
                });
            }
            if theme::icon_btn(
                ui,
                if all_hidden {
                    IconKind::EyeOff
                } else {
                    IconKind::Eye
                },
                ButtonTone::Ghost,
                true,
                if all_hidden {
                    lang.t("outliner.group_show_tip")
                } else {
                    lang.t("outliner.group_hide_tip")
                },
            )
            .clicked()
            {
                commands.push(EditorUiCommand::ToggleGroupHidden {
                    id: group.id,
                    hidden: !all_hidden,
                });
            }
        } else {
            if group.locked {
                paint_state_indicator(ui, IconKind::Lock, btn_side);
            }
            if all_hidden {
                paint_state_indicator(ui, IconKind::EyeOff, btn_side);
            }
        }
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
    let lang = state.ui_lang;
    let name = resolve_object_name(obj, scope, data.catalog, lang);

    let font_size = active_outliner_font_size(ui, state.font_size_px);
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
    let target = compute_row_action_target(obj, group_locked, data.session, scope);

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let row_hovered = theme::row_hovered_in_scroll(ui, row_rect);
            if selected {
                ui.painter().rect_filled(
                    row_rect,
                    CornerRadius::same(theme::radius::CTRL),
                    theme::GLASS_ACCENT_TINT,
                );
                theme::paint_left_accent_bar(ui.painter(), row_rect, GLASS_ACCENT);
            } else if row_hovered {
                ui.painter().rect_filled(
                    row_rect,
                    CornerRadius::same(theme::radius::CTRL),
                    theme::GLASS_ROW_HOVER,
                );
            }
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
                let doc = &data.session.document;
                let catalog = data.catalog;
                let validation = data.validation;
                let obj_id = obj.id;
                dot_resp.on_hover_ui(|ui| {
                    let issues = validation.map_or(&[][..], |v| v.issues_for(obj_id));
                    let tip = format_object_issues_tooltip(issues, lang, catalog, scope, doc);
                    ui.label(tip);
                });
            }

            let state_count = usize::from(obj.hidden) + usize::from(obj.locked);
            // Trailing cluster = item spacing before it + its own leading `sp::S` pad + widgets.
            let trailing_pad = ui.spacing().item_spacing.x + theme::sp::S;
            let right_reserve = trailing_pad
                + if row_hovered {
                    let trash_w = target
                        .batch_count
                        .map_or(btn_side, |n| measure_trash_badge_width(ui, n, btn_side));
                    btn_side * 2.0 + trash_w + theme::sp::XS * 3.0
                } else if state_count > 0 {
                    state_count as f32 * (btn_side + theme::sp::XS)
                } else {
                    0.0
                };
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
                let doc = &data.session.document;
                let catalog = data.catalog;
                let validation = data.validation;
                let obj_id = obj.id;
                resp.on_hover_ui(|ui| {
                    let issues = validation.map_or(&[][..], |v| v.issues_for(obj_id));
                    let tip = format_object_issues_tooltip(issues, lang, catalog, scope, doc);
                    ui.label(tip);
                });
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
        commands.push(EditorUiCommand::FocusObject(id));
        return;
    }
    if !resp.clicked() {
        return;
    }
    let mods = ui.input(|i| i.modifiers);
    if mods.shift
        && let Some(ctx) = range_ctx
        && let Some(anchor) = state.outliner.anchor()
        && let Some(range_ids) = collect_outliner_range_ids(ctx, anchor)
    {
        commands.push(EditorUiCommand::SelectObjects {
            ids: range_ids,
            mode: SelectionMode::Add,
            drill_down: true,
        });
        state.outliner.suppress_next_auto_scroll = true;
        state.outliner.set_object_anchor(id);
        return;
    }
    let mode = if mods.ctrl || mods.command {
        SelectionMode::Toggle
    } else {
        SelectionMode::Replace
    };
    commands.push(EditorUiCommand::SelectObjects {
        ids: vec![id],
        mode,
        drill_down: true,
    });
    state.outliner.suppress_next_auto_scroll = true;
    state.outliner.set_object_anchor(id);
}

fn find_anchor_row_idx(ctx: &OutlinerRangeCtx<'_>, anchor: OutlinerRowAnchor) -> Option<usize> {
    match anchor {
        OutlinerRowAnchor::Group(gid) => ctx.rows.iter().position(|row| {
            matches!(
                row,
                OutlinerRow::Group { group_idx, .. } if ctx.groups[*group_idx].id == gid
            )
        }),
        OutlinerRowAnchor::Object(oid) => ctx
            .rows
            .iter()
            .position(|row| {
                matches!(
                    row,
                    OutlinerRow::Object { obj_idx, .. } if ctx.objects[*obj_idx].id == oid
                )
            })
            .or_else(|| {
                ctx.rows.iter().position(|row| {
                    matches!(
                        row,
                        OutlinerRow::Group { member_ids, .. } if member_ids.contains(&oid)
                    )
                })
            }),
    }
}

fn collect_outliner_range_ids(
    ctx: &OutlinerRangeCtx<'_>,
    anchor: OutlinerRowAnchor,
) -> Option<Vec<ObjectId>> {
    let a = find_anchor_row_idx(ctx, anchor)?;
    let b = ctx.row_idx;
    if b >= ctx.rows.len() {
        return None;
    }
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in &ctx.rows[lo..=hi] {
        match row {
            OutlinerRow::Group { member_ids, .. } => {
                for &id in member_ids {
                    if seen.insert(id) {
                        out.push(id);
                    }
                }
            }
            OutlinerRow::Object { obj_idx, .. } => {
                let id = ctx.objects[*obj_idx].id;
                if seen.insert(id) {
                    out.push(id);
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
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
    let measure = ui
        .painter()
        .layout_no_wrap(count.to_string(), font_id.clone(), GLASS_TEXT);
    let w = (side + measure.size().x + 4.0).ceil();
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

fn batch_or_single_hide_tip(
    batch_count: Option<usize>,
    currently_hidden: bool,
    lang: UiLanguage,
) -> String {
    match (batch_count, currently_hidden) {
        (Some(n), true) => {
            let count = n.to_string();
            lang.tf("outliner.show_selected_tip", &[("count", &count)])
        }
        (Some(n), false) => {
            let count = n.to_string();
            lang.tf("outliner.hide_selected_tip", &[("count", &count)])
        }
        (None, true) => lang.t("outliner.show_item_tip").to_owned(),
        (None, false) => lang.t("outliner.hide_item_tip").to_owned(),
    }
}

fn batch_or_single_lock_tip(
    batch_count: Option<usize>,
    currently_locked: bool,
    lang: UiLanguage,
) -> String {
    match (batch_count, currently_locked) {
        (Some(n), true) => {
            let count = n.to_string();
            lang.tf("outliner.unlock_selected_tip", &[("count", &count)])
        }
        (Some(n), false) => {
            let count = n.to_string();
            lang.tf("outliner.lock_selected_tip", &[("count", &count)])
        }
        (None, true) => lang.t("outliner.unlock_item_tip").to_owned(),
        (None, false) => lang.t("outliner.lock_item_tip").to_owned(),
    }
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
    let lang = state.ui_lang;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::XS;
        ui.add_space(theme::sp::S);
        if !row_hovered {
            if obj.locked {
                paint_state_indicator(ui, IconKind::Lock, btn_side);
            }
            if obj.hidden {
                paint_state_indicator(ui, IconKind::EyeOff, btn_side);
            }
            return;
        }

        let delete_clicked = if let Some(n) = target.batch_count {
            let count_str = n.to_string();
            let base = lang.tf("outliner.delete_selected_tip", &[("count", &count_str)]);
            let tip = state
                .keybinds
                .hint_suffix(crate::keybinds::ShortcutAction::DeleteSelection, &base);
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
                commands.push(EditorUiCommand::DeleteSelected);
            } else {
                commands.push(EditorUiCommand::DeleteObjects(vec![obj.id]));
            }
        }

        let lock_tip = batch_or_single_lock_tip(target.batch_count, obj.locked, lang);
        if theme::icon_btn(
            ui,
            if obj.locked {
                IconKind::Lock
            } else {
                IconKind::Unlock
            },
            ButtonTone::Ghost,
            true,
            &lock_tip,
        )
        .clicked()
        {
            if target.batch_count.is_some() {
                commands.push(EditorUiCommand::SetObjectsLocked {
                    ids: target.target_ids.clone(),
                    locked: !obj.locked,
                });
            } else {
                commands.push(EditorUiCommand::ToggleObjectLocked {
                    id: obj.id,
                    locked: !obj.locked,
                });
            }
        }

        let hide_tip = batch_or_single_hide_tip(target.batch_count, obj.hidden, lang);
        if theme::icon_btn(
            ui,
            if obj.hidden {
                IconKind::EyeOff
            } else {
                IconKind::Eye
            },
            ButtonTone::Ghost,
            true,
            &hide_tip,
        )
        .clicked()
        {
            if target.batch_count.is_some() {
                commands.push(EditorUiCommand::SetObjectsHidden {
                    ids: target.target_ids.clone(),
                    hidden: !obj.hidden,
                });
            } else {
                commands.push(EditorUiCommand::ToggleObjectHidden {
                    id: obj.id,
                    hidden: !obj.hidden,
                });
            }
        }
    });
}
