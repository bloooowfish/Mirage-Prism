use egui::{
    Color32, CornerRadius, FontId, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextStyle, Vec2,
};

use crate::i18n::UiLanguage;
use mirage_housing::editor::validation::ValidationReport;

use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, ButtonTone};
use super::super::top_bar::{draw_slot_counter, draw_zone_pill};
use super::super::validation_text::format_report_summary_tooltip;
use super::super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_DANGER, GLASS_MUTED,
    GLASS_OK, GLASS_TEXT, OutlinerFilter, OutlinerSort, SelectionCmd, WorkspaceCmd, rgba_glass,
};
use super::model::OutlinerFilterCounts;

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

pub(super) fn draw_outliner_header(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    counts: OutlinerFilterCounts,
    selected: usize,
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
            let total_str = counts.total.to_string();
            let summary = if selected > 0 {
                let selected_str = selected.to_string();
                lang.tf(
                    "outliner.header_summary_selected",
                    &[("total", &total_str), ("selected", &selected_str)],
                )
            } else {
                lang.tf("outliner.header_summary", &[("total", &total_str)])
            };
            let right_reserve = estimate_header_actions_width(
                ui,
                clear_lbl,
                unhide_lbl,
                selected > 0,
                counts.hidden > 0,
            );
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
            if selected > 0 || counts.hidden > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    if selected > 0
                        && theme::toned_button(ui, clear_lbl, ButtonTone::Ghost, false, true)
                            .on_hover_text(lang.t("outliner.clear_selection_tip"))
                            .clicked()
                    {
                        commands.push(SelectionCmd::ClearSelection.into());
                    }
                    if counts.hidden > 0
                        && theme::toned_button(ui, unhide_lbl, ButtonTone::Ghost, false, true)
                            .on_hover_text(lang.t("outliner.unhide_all_tip"))
                            .clicked()
                    {
                        commands.push(SelectionCmd::UnhideAll.into());
                    }
                });
            }
        },
    )
    .response
    .rect
}

pub(super) fn draw_outliner_footer(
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
        commands.push(WorkspaceCmd::SetShowValidationHighlights(!active).into());
    }
}

pub(super) fn draw_outliner_search_and_filter(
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
