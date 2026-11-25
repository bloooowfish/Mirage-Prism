use std::collections::HashMap;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::PlacementCategory;
use crate::editor::document::{ObjectGroup, PlacedObject};
use crate::editor::selection::SelectionMode;
use crate::editor::validation::{ValidationReport, ValidationSeverity};
use crate::i18n::UiLanguage;
use crate::scene::ids::{GroupId, ObjectId, ZoneScope};

use super::dye_picker::stain_color32;
use super::icons::{IconKind, frameless_icon_button};
use super::top_bar::{draw_slot_counter, draw_zone_pill};
use super::validation_text::{format_object_issues_tooltip, format_report_summary_tooltip};
use super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT,
    GLASS_AMBER, GLASS_BORDER, GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_INPUT_STROKE, GLASS_MUTED,
    GLASS_OK, GLASS_TEXT, OutlinerDrawerState, OutlinerFilter, OutlinerSort, clamp_font_size,
    draw_icon_tile, matches_folded_query, resolve_object_name, rgba_glass,
};

pub const OUTLINER_ROW_SPACING_Y: f32 = 3.0;

pub fn outliner_row_height(font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    (px * 1.55 + 4.0).round().max(22.0)
}

fn active_outliner_font_size(ui: &egui::Ui, fallback_font_size_px: f32) -> f32 {
    ui.style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map_or_else(
            || super::panel_font_size_px(fallback_font_size_px),
            |f| clamp_font_size(f.size),
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OutlinerRow {
    Group {
        group_idx: usize,
        member_ids: Vec<ObjectId>,
    },
    Object {
        obj_idx: usize,
        indented: bool,
    },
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
    let hidden_count = objects.iter().filter(|o| o.hidden).count();
    let font_size = active_outliner_font_size(ui, state.font_size_px);
    let row_ctrl_h = (font_size + 7.0).round().clamp(19.0, 26.0);

    let lang = state.ui_lang;
    let header = draw_outliner_header(
        ui,
        lang,
        objects.len(),
        selected_count,
        hidden_count,
        row_ctrl_h,
        commands,
    );
    draw_outliner_search_and_filter(ui, state, data);
    ui.add_space(4.0);

    let footer_h = row_ctrl_h + 10.0;
    let list_h = (ui.available_height() - footer_h).max(32.0);

    let rows = build_visible_rows(state, data, objects, groups, scope);
    let list = if rows.is_empty() {
        let avail_w = ui.available_width();
        ui.allocate_ui(Vec2::new(avail_w, list_h), |ui| {
            ui.centered_and_justified(|ui| {
                ui.colored_label(
                    GLASS_MUTED,
                    lang.pick(
                        "표시할 배치 가구가 없습니다.",
                        "No placed items to show.",
                        "表示する配置家具がありません。",
                    ),
                );
            });
        })
        .response
        .rect
    } else {
        let visible_obj_ids: Vec<ObjectId> = rows
            .iter()
            .filter_map(|r| match r {
                OutlinerRow::Object { obj_idx, .. } => Some(objects[*obj_idx].id),
                OutlinerRow::Group { .. } => None,
            })
            .collect();
        let row_h = outliner_row_height(font_size);

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = OUTLINER_ROW_SPACING_Y;
            egui::ScrollArea::vertical()
                .id_salt("mp_outliner_scroll")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show_rows(ui, row_h, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        match row {
                            OutlinerRow::Group {
                                group_idx,
                                member_ids,
                            } => {
                                draw_group_row(
                                    ui,
                                    &groups[*group_idx],
                                    member_ids,
                                    font_size,
                                    lang,
                                    data,
                                    commands,
                                );
                            }
                            OutlinerRow::Object { obj_idx, indented } => {
                                draw_object_row(
                                    ui,
                                    &objects[*obj_idx],
                                    *indented,
                                    &visible_obj_ids,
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
    };

    let footer = draw_outliner_footer(ui, lang, data, row_ctrl_h, commands);
    (header, list, footer)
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
        .get(&egui::TextStyle::Small)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(12.0));
    let pad_x = ui.spacing().button_padding.x * 2.0 + 4.0;
    let mut w = 0.0f32;
    if has_selected {
        w += ui
            .painter()
            .layout_no_wrap(clear_lbl.to_owned(), font_id.clone(), GLASS_TEXT)
            .size()
            .x
            .ceil()
            + pad_x;
    }
    if has_hidden {
        if w > 0.0 {
            w += 3.0;
        }
        w += ui
            .painter()
            .layout_no_wrap(unhide_lbl.to_owned(), font_id, GLASS_TEXT)
            .size()
            .x
            .ceil()
            + pad_x;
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
    let clear_lbl = lang.pick("선택해제", "Clear", "解除");
    let unhide_lbl = lang.pick("모두표시", "Show", "全表示");
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().button_padding = Vec2::new(4.0, 1.0);
            ui.strong(lang.pick("아웃라이너", "Outliner", "アウトライナー"));
            let summary = match lang {
                UiLanguage::Ko if selected > 0 => format!("{total}개 · 선택 {selected}"),
                UiLanguage::Ko => format!("{total}개"),
                UiLanguage::En if selected > 0 => format!("{total} · {selected} sel"),
                UiLanguage::En => format!("{total}"),
                UiLanguage::Ja if selected > 0 => format!("{total}個 · 選択 {selected}"),
                UiLanguage::Ja => format!("{total}個"),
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
                        && ui
                            .add(egui::Button::new(RichText::new(clear_lbl).small()).small())
                            .on_hover_text(lang.pick("선택 해제", "Clear selection", "選択解除"))
                            .clicked()
                    {
                        commands.push(EditorUiCommand::ClearSelection);
                    }
                    if hidden > 0
                        && ui
                            .add(egui::Button::new(RichText::new(unhide_lbl).small()).small())
                            .on_hover_text(lang.pick(
                                "숨겨진 가구 모두 표시",
                                "Show all hidden items",
                                "非表示の家具をすべて表示",
                            ))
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
        ui.spacing_mut().item_spacing.y = 2.0;
        let sep_rect = ui.allocate_space(Vec2::new(ui.available_width(), 1.0)).1;
        ui.painter().line_segment(
            [sep_rect.left_center(), sep_rect.right_center()],
            Stroke::new(1.0, GLASS_BORDER),
        );
        ui.add_space(2.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                draw_slot_counter(ui, lang, data);
                if let Some(report) = data.validation {
                    draw_validation_footer_badge(ui, lang, report, data, commands);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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
    Warning(usize),
    Error(usize),
}

fn paint_validation_badge_icon(
    painter: &egui::Painter,
    center: Pos2,
    side: f32,
    kind: ValidationBadgeKind,
    color: Color32,
) {
    let r = (side * 0.28).clamp(3.6, 6.2);
    let stroke_w = (side * 0.095).clamp(1.5, 2.1);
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
        ValidationBadgeKind::Warning(_) => {
            let tri = vec![
                center + Vec2::new(0.0, -r * 0.92),
                center + Vec2::new(r * 0.96, r * 0.80),
                center + Vec2::new(-r * 0.96, r * 0.80),
            ];
            painter.add(egui::Shape::Path(egui::epaint::PathShape::closed_line(
                tri,
                Stroke::new((stroke_w * 0.85).max(1.25), color),
            )));
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -r * 0.30),
                    center + Vec2::new(0.0, r * 0.24),
                ],
                Stroke::new((stroke_w * 0.85).max(1.25), color),
            );
            painter.circle_filled(
                center + Vec2::new(0.0, r * 0.54),
                (stroke_w * 0.48).max(0.85),
                color,
            );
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

fn draw_validation_footer_badge(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    report: &ValidationReport,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let (kind, fg, bg, border) = if report.has_errors() {
        let count = if report.error_object_count > 0 {
            report.error_object_count
        } else {
            report.total_errors
        };
        (
            ValidationBadgeKind::Error(count),
            GLASS_DANGER,
            rgba_glass(72, 24, 28, 190),
            rgba_glass(235, 92, 92, 130),
        )
    } else if report.warning_object_count > 0 || report.total_warnings > 0 {
        let count = if report.warning_object_count > 0 {
            report.warning_object_count
        } else {
            report.total_warnings
        };
        (
            ValidationBadgeKind::Warning(count),
            GLASS_AMBER,
            rgba_glass(68, 50, 20, 190),
            rgba_glass(245, 185, 76, 130),
        )
    } else {
        (
            ValidationBadgeKind::Valid,
            GLASS_OK,
            rgba_glass(24, 58, 36, 175),
            rgba_glass(108, 212, 138, 110),
        )
    };
    let active = data.show_validation_highlights;
    let eff_fg = if active { fg } else { fg.gamma_multiply(0.55) };
    let eff_bg = if active {
        bg
    } else {
        rgba_glass(24, 28, 38, 140)
    };
    let eff_border = if active { border } else { GLASS_BORDER };

    let tip = format_report_summary_tooltip(
        report,
        active,
        lang,
        data.catalog,
        scope,
        &data.session.document,
    );
    let side = (ui.text_style_height(&egui::TextStyle::Small) + 6.0)
        .round()
        .clamp(18.0, 22.0);
    let count_galley = match kind {
        ValidationBadgeKind::Valid => None,
        ValidationBadgeKind::Warning(count) | ValidationBadgeKind::Error(count) => {
            let font_id = egui::TextStyle::Small.resolve(ui.style());
            Some(
                ui.painter()
                    .layout_no_wrap(count.to_string(), font_id, eff_fg),
            )
        }
    };
    let size = match &count_galley {
        Some(galley) => Vec2::new(side + galley.size().x + 4.0, side),
        None => Vec2::splat(side),
    };

    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let draw_bg = if hovered {
        eff_bg.gamma_multiply(1.18)
    } else {
        eff_bg
    };
    let draw_border = if hovered { eff_fg } else { eff_border };

    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        draw_bg,
        Stroke::new(1.0, draw_border),
        egui::StrokeKind::Inside,
    );

    let icon_center = if count_galley.is_some() {
        Pos2::new(rect.left() + side * 0.5, rect.center().y)
    } else {
        rect.center()
    };
    paint_validation_badge_icon(painter, icon_center, side, kind, eff_fg);

    if let Some(galley) = count_galley {
        let text_pos = Pos2::new(
            rect.left() + side - 1.0,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, eff_fg);
    }

    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
    {
        commands.push(EditorUiCommand::SetShowValidationHighlights(!active));
    }
}

fn draw_outliner_search_and_filter(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    let font_size = super::panel_font_size_px(state.font_size_px);
    let clear_side = (font_size + 6.0).round().clamp(17.0, 24.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let w = (ui.available_width()
            - if state.outliner.search.is_empty() {
                0.0
            } else {
                clear_side + 6.0
            })
        .max(80.0);
        ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
            ui.add(
                egui::TextEdit::singleline(&mut state.outliner.search)
                    .desired_width(w)
                    .hint_text(lang.pick(
                        "배치 가구 · 그룹 검색...",
                        "Search items or groups...",
                        "配置家具・グループを検索...",
                    )),
            );
        });
        if !state.outliner.search.is_empty()
            && frameless_icon_button(
                ui,
                IconKind::Close,
                Vec2::splat(clear_side),
                GLASS_MUTED,
                true,
                lang.pick("검색어 지우기", "Clear search", "検索をクリア"),
            )
            .clicked()
        {
            state.outliner.search.clear();
        }
    });
    ui.add_space(3.0);
    let row_h = (font_size + 7.0).round().clamp(19.0, 26.0);
    let avail_w = ui.available_width();
    let (err_objs, warn_objs) = data
        .validation
        .map_or((0, 0), |v| (v.error_object_count, v.warning_object_count));
    let issue_objs = err_objs + warn_objs;
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = Vec2::new(3.0, 1.0);
            let filters = [
                (OutlinerFilter::All, lang.pick("전체", "All", "全て")),
                (OutlinerFilter::Hidden, lang.pick("숨김", "Hid", "非表示")),
                (OutlinerFilter::Locked, lang.pick("잠금", "Lock", "固定")),
            ];
            for (flt, lbl) in filters {
                if ui
                    .selectable_label(state.outliner.filter == flt, RichText::new(lbl).small())
                    .clicked()
                {
                    state.outliner.filter = flt;
                }
            }
            let issues_base = lang.pick("이슈", "Issues", "問題");
            let issues_lbl = if issue_objs > 0 && ui.available_width() >= 132.0 {
                format!("{issues_base} {issue_objs}")
            } else {
                issues_base.to_owned()
            };
            let mut issues_rt = RichText::new(&issues_lbl).small();
            if err_objs > 0 {
                issues_rt = issues_rt.color(GLASS_DANGER);
            } else if warn_objs > 0 {
                issues_rt = issues_rt.color(GLASS_AMBER);
            }
            let issues_tip = match lang {
                UiLanguage::Ko => {
                    format!("배치 규칙 이슈 가구만 표시 (오류 {err_objs} · 주의 {warn_objs})")
                }
                UiLanguage::En => {
                    format!(
                        "Show only items with placement issues ({err_objs} err · {warn_objs} warn)"
                    )
                }
                UiLanguage::Ja => {
                    format!(
                        "配置ルール問題のある家具のみ表示 (エラー {err_objs}・注意 {warn_objs})"
                    )
                }
            };
            if ui
                .selectable_label(state.outliner.filter == OutlinerFilter::Issues, issues_rt)
                .on_hover_text(issues_tip)
                .clicked()
            {
                state.outliner.filter = OutlinerFilter::Issues;
            }

            let rem_w = ui.available_width();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                let scale = clamp_font_size(state.font_size_px) / DEFAULT_FONT_SIZE_PX;
                let max_fit = (rem_w - 4.0).max(40.0);
                let sort_w = (84.0 * scale).round().clamp(52.0, 124.0).min(max_fit);
                egui::ComboBox::from_id_salt("mp_outliner_sort")
                    .width(sort_w)
                    .truncate()
                    .selected_text(RichText::new(state.outliner.sort.label_for(lang)).small())
                    .show_ui(ui, |ui| {
                        for sort in OutlinerSort::ALL {
                            ui.selectable_value(
                                &mut state.outliner.sort,
                                sort,
                                sort.label_for(lang),
                            );
                        }
                    })
                    .response
                    .on_hover_text(lang.pick(
                        "아웃라이너 정렬 기준",
                        "Outliner sort order",
                        "アウトライナー並び順",
                    ));
            });
        },
    );
}

fn build_visible_rows(
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
) -> Vec<OutlinerRow> {
    build_outliner_rows(
        &state.outliner,
        objects,
        groups,
        scope,
        data.catalog,
        data.validation,
    )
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
        let all_members: Vec<ObjectId> = objects
            .iter()
            .filter(|o| o.group_id == Some(group.id) && !o.hidden)
            .map(|o| o.id)
            .collect();
        rows.push(OutlinerRow::Group {
            group_idx: g_idx,
            member_ids: all_members,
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

pub(crate) fn draw_group_row(
    ui: &mut egui::Ui,
    group: &ObjectGroup,
    member_ids: &[ObjectId],
    font_size_px: f32,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let any_selected = member_ids
        .iter()
        .any(|id| data.session.selection.contains(*id));
    let row_h = outliner_row_height(font_size_px);
    let btn_side = (row_h - 6.0).clamp(18.0, 26.0);

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let row_hovered = ui.rect_contains_pointer(row_rect);
            let bg = if any_selected {
                GLASS_CARD_SELECTED
            } else if row_hovered {
                Color32::from_rgba_unmultiplied(255, 255, 255, 16)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 8)
            };
            ui.painter()
                .rect_filled(row_rect, CornerRadius::same(4), bg);
            ui.add_space(4.0);

            let chevron = if group.collapsed {
                IconKind::ChevronRight
            } else {
                IconKind::ChevronDown
            };
            let collapse_tip = if group.collapsed {
                lang.pick("그룹 펼치기", "Expand group", "グループを展開")
            } else {
                lang.pick("그룹 접기", "Collapse group", "グループを折りたたむ")
            };
            if frameless_icon_button(
                ui,
                chevron,
                Vec2::splat(btn_side),
                GLASS_TEXT,
                true,
                collapse_tip,
            )
            .clicked()
            {
                commands.push(EditorUiCommand::ToggleGroupCollapsed {
                    id: group.id,
                    collapsed: !group.collapsed,
                });
            }
            if let Some([r, g, b]) = group.color_rgb {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, Color32::from_rgb(r, g, b));
            }
            let right_reserve = btn_side * 3.0 + 16.0;
            let title_w = (ui.available_width() - right_reserve).max(40.0);
            let (title_rect, title_resp) =
                ui.allocate_exact_size(Vec2::new(title_w, btn_side), egui::Sense::click());
            let title = format!("{} ({})", group.name, member_ids.len());
            let title_col = if any_selected {
                GLASS_ACCENT
            } else {
                GLASS_TEXT
            };
            ui.painter().with_clip_rect(title_rect).text(
                Pos2::new(title_rect.left(), title_rect.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                egui::FontId::proportional(font_size_px),
                title_col,
            );
            if title_resp.clicked() && !member_ids.is_empty() {
                commands.push(EditorUiCommand::SelectObjects {
                    ids: member_ids.to_vec(),
                    mode: SelectionMode::Replace,
                    drill_down: true,
                });
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(4.0);
                if frameless_icon_button(
                    ui,
                    IconKind::Ungroup,
                    Vec2::splat(btn_side),
                    GLASS_MUTED,
                    true,
                    lang.pick("그룹 해제", "Ungroup", "グループ解除"),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::UngroupGroup(group.id));
                }
                let lock_col = if group.locked {
                    GLASS_AMBER
                } else {
                    GLASS_MUTED
                };
                if frameless_icon_button(
                    ui,
                    if group.locked {
                        IconKind::Lock
                    } else {
                        IconKind::Unlock
                    },
                    Vec2::splat(btn_side),
                    lock_col,
                    true,
                    lang.pick("그룹 잠금 전환", "Toggle group lock", "グループ固定切替"),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::ToggleGroupLocked {
                        id: group.id,
                        locked: !group.locked,
                    });
                }
                let eye_col = if group.hidden {
                    GLASS_MUTED.gamma_multiply(0.55)
                } else {
                    GLASS_TEXT
                };
                if frameless_icon_button(
                    ui,
                    if group.hidden {
                        IconKind::EyeOff
                    } else {
                        IconKind::Eye
                    },
                    Vec2::splat(btn_side),
                    eye_col,
                    true,
                    lang.pick(
                        "그룹 숨김 전환",
                        "Toggle group visibility",
                        "グループ表示切替",
                    ),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::ToggleGroupHidden {
                        id: group.id,
                        hidden: !group.hidden,
                    });
                }
            });
        },
    );
}

pub(crate) fn draw_object_row(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    indented: bool,
    visible_obj_ids: &[ObjectId],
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
    let icon_side = (row_h - 6.0).clamp(16.0, 24.0);
    let btn_side = (row_h - 5.0).clamp(17.0, 24.0);

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().interact_size.y = btn_side;
            let row_rect = ui.max_rect();
            let bg = if selected {
                GLASS_CARD_SELECTED
            } else if ui.rect_contains_pointer(row_rect) {
                Color32::from_rgba_unmultiplied(255, 255, 255, 14)
            } else {
                Color32::TRANSPARENT
            };
            if bg != Color32::TRANSPARENT {
                ui.painter()
                    .rect_filled(row_rect, CornerRadius::same(4), bg);
            }
            ui.add_space(4.0);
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
            let issue_tip = (severity != ValidationSeverity::Ok).then(|| {
                let issues = data.validation.map_or(&[][..], |v| v.issues_for(obj.id));
                format_object_issues_tooltip(
                    issues,
                    lang,
                    data.catalog,
                    scope,
                    &data.session.document,
                )
            });
            if severity != ValidationSeverity::Ok {
                let dot_col = match severity {
                    ValidationSeverity::Error => GLASS_DANGER,
                    ValidationSeverity::Warning => GLASS_AMBER,
                    ValidationSeverity::Ok => GLASS_OK,
                };
                let (dot_rect, dot_resp) =
                    ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3.0, dot_col);
                if let Some(tip) = &issue_tip {
                    dot_resp.on_hover_text(tip);
                }
            }

            let right_reserve = btn_side * 3.0 + 18.0;
            let text_w = (ui.available_width() - right_reserve).max(48.0);
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(text_w, btn_side), egui::Sense::click());
            let text_col = if obj.hidden {
                GLASS_MUTED.gamma_multiply(0.7)
            } else if selected {
                GLASS_ACCENT
            } else {
                GLASS_TEXT
            };
            ui.painter().with_clip_rect(rect).text(
                Pos2::new(rect.left(), rect.center().y),
                egui::Align2::LEFT_CENTER,
                &name,
                egui::FontId::proportional(font_size),
                text_col,
            );

            handle_row_selection_clicks(&resp, ui, obj.id, visible_obj_ids, state, commands);
            if let Some(tip) = &issue_tip {
                resp.on_hover_text(tip);
            }
            draw_object_row_buttons(ui, obj, btn_side, lang, commands);
        },
    );
}

fn draw_stain_dot(ui: &mut egui::Ui, stain: u8, catalog: Option<&HousingCatalog>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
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
    visible_obj_ids: &[ObjectId],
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
        && let Some(anchor) = state.outliner.last_clicked_id
        && let Some(range_ids) = collect_range_ids(visible_obj_ids, anchor, id)
    {
        commands.push(EditorUiCommand::SelectObjects {
            ids: range_ids,
            mode: SelectionMode::Add,
            drill_down: true,
        });
        state.outliner.last_clicked_id = Some(id);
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
    state.outliner.last_clicked_id = Some(id);
}

fn collect_range_ids(
    visible: &[ObjectId],
    anchor: ObjectId,
    target: ObjectId,
) -> Option<Vec<ObjectId>> {
    let a = visible.iter().position(|&x| x == anchor)?;
    let b = visible.iter().position(|&x| x == target)?;
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    Some(visible[lo..=hi].to_vec())
}

fn draw_object_row_buttons(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    btn_side: f32,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(4.0);
        if frameless_icon_button(
            ui,
            IconKind::Close,
            Vec2::splat(btn_side),
            GLASS_DANGER,
            !obj.locked,
            lang.pick("가구 삭제", "Delete item", "家具を削除"),
        )
        .clicked()
        {
            commands.push(EditorUiCommand::DeleteObjects(vec![obj.id]));
        }
        let lock_col = if obj.locked { GLASS_AMBER } else { GLASS_MUTED };
        if frameless_icon_button(
            ui,
            if obj.locked {
                IconKind::Lock
            } else {
                IconKind::Unlock
            },
            Vec2::splat(btn_side),
            lock_col,
            true,
            if obj.locked {
                lang.pick("잠금 해제", "Unlock", "固定解除")
            } else {
                lang.pick("잠금", "Lock", "固定")
            },
        )
        .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectLocked {
                id: obj.id,
                locked: !obj.locked,
            });
        }
        let eye_col = if obj.hidden {
            GLASS_MUTED.gamma_multiply(0.55)
        } else {
            GLASS_TEXT
        };
        if frameless_icon_button(
            ui,
            if obj.hidden {
                IconKind::EyeOff
            } else {
                IconKind::Eye
            },
            Vec2::splat(btn_side),
            eye_col,
            true,
            if obj.hidden {
                lang.pick("표시", "Show", "表示")
            } else {
                lang.pick("숨기기", "Hide", "非表示")
            },
        )
        .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectHidden {
                id: obj.id,
                hidden: !obj.hidden,
            });
        }
    });
}
