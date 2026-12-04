use egui::{Color32, CornerRadius, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Vec2};

use crate::i18n::UiLanguage;
use mirage_housing::editor::document::PresetId;
use mirage_housing::editor::repo::PresetSummary;

use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, ButtonTone};
use super::super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, PendingUnsavedAction,
    PresetCmd, district_label, house_size_short,
};
use super::request_or_prompt_unsaved;

pub(super) fn draw_preset_cards_grid(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summaries: &[PresetSummary],
    commands: &mut Vec<EditorUiCommand>,
) -> f32 {
    let inner_w = ui.available_width();
    let cols = if inner_w >= 940.0 { 3 } else { 2 };
    let gap = theme::sp::M;
    let card_w = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(80.0);
    let mut max_h = 0.0f32;

    for chunk in summaries.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for summary in chunk {
                ui.allocate_ui_with_layout(
                    Vec2::new(card_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(card_w);
                        ui.set_max_width(card_w);
                        max_h = max_h.max(draw_preset_card(ui, state, data, summary, commands));
                    },
                );
            }
        });
        ui.add_space(theme::sp::S);
    }
    max_h
}

pub(super) struct PresetVirtualGridSpec {
    pub(super) list_max_h: f32,
    pub(super) card_h: f32,
    pub(super) card_h_id: egui::Id,
}

pub(super) fn draw_preset_cards_grid_virtual(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summaries: &[PresetSummary],
    spec: PresetVirtualGridSpec,
    commands: &mut Vec<EditorUiCommand>,
) {
    let PresetVirtualGridSpec {
        list_max_h,
        card_h,
        card_h_id,
    } = spec;
    let inner_w = ui.available_width();
    let cols = if inner_w >= 940.0 { 3 } else { 2 };
    let gap = theme::sp::M;
    let card_w = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(80.0);
    let row_count = summaries.len().div_ceil(cols);
    let row_h = card_h + theme::sp::S;
    theme::VScroll::new("mp_presets_list_scroll")
        .max_height(list_max_h)
        .auto_shrink([false, false])
        .hover_gate(true)
        .show_rows(ui, row_h, row_count, |ui, row_range| {
            for row in row_range {
                let start = row * cols;
                let end = (start + cols).min(summaries.len());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for summary in &summaries[start..end] {
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(card_w);
                                ui.set_max_width(card_w);
                                let h = draw_preset_card(ui, state, data, summary, commands);
                                if (h - card_h).abs() > 0.5 && h > 16.0 {
                                    ui.data_mut(|d| d.insert_temp(card_h_id, h));
                                }
                            },
                        );
                    }
                });
                ui.add_space(theme::sp::S);
            }
        });
}

#[derive(Clone, Copy)]
struct PresetCardFlags {
    is_active: bool,
    is_dirty: bool,
    show_actions: bool,
    more_menu_id: egui::Id,
}

pub(super) fn draw_preset_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summary: &PresetSummary,
    commands: &mut Vec<EditorUiCommand>,
) -> f32 {
    let lang = state.prefs.ui_lang;
    let is_active = data.session.document.meta.id == summary.id;
    let is_dirty = is_active && data.session.is_dirty();
    let is_renaming = state.presets.renaming_id.as_ref() == Some(&summary.id);
    let is_confirming_delete = state.presets.confirm_delete_id.as_ref() == Some(&summary.id);

    let rect_id = egui::Id::new(("mp_preset_card_rect", &summary.id));
    let more_menu_id = egui::Id::new(("mp_preset_more_menu", &summary.id));
    let prev_hovered = ui
        .data(|d| d.get_temp::<Rect>(rect_id))
        .is_some_and(|r| theme::row_hovered_in_scroll(ui, r));
    let more_open = ui.memory(|m| m.is_popup_open(more_menu_id));
    let show_actions = is_active || prev_hovered || more_open;

    let frame = if is_active {
        theme::selected_section_frame()
    } else if prev_hovered && !is_renaming && !is_confirming_delete {
        theme::section_frame().fill(theme::GLASS_FILL_HOVER)
    } else {
        theme::section_frame()
    };

    let mut actions_rect = None;
    let frame_resp = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = theme::sp::XS;

        if is_renaming {
            draw_inline_rename_row(ui, state, &summary.id, commands);
        } else {
            let flags = PresetCardFlags {
                is_active,
                is_dirty,
                show_actions: show_actions && !is_confirming_delete,
                more_menu_id,
            };
            actions_rect =
                draw_preset_title_and_actions(ui, state, summary, flags, prev_hovered, commands);
        }

        if is_confirming_delete {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                if theme::toned_button(
                    ui,
                    lang.t("presets.confirm_delete"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(PresetCmd::SoftDeletePreset(summary.id.clone()).into());
                    state.presets.confirm_delete_id = None;
                    state.presets.trash_needs_refresh = true;
                }
                if theme::toned_button(
                    ui,
                    lang.t("presets.cancel"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    state.presets.confirm_delete_id = None;
                }
            });
        } else {
            let count_str = summary.interior_count.to_string();
            let meta_line = lang.tf(
                "presets.card_meta",
                &[
                    ("size", house_size_short(lang, summary.size)),
                    ("district", district_label(lang, summary.district)),
                    ("count", &count_str),
                ],
            );
            ui.add(
                egui::Label::new(RichText::new(meta_line).small().color(theme::GLASS_MUTED))
                    .truncate(),
            );
        }
    });

    let card_rect = frame_resp.response.rect;
    ui.data_mut(|d| d.insert_temp(rect_id, card_rect));
    if is_active {
        theme::paint_left_accent_bar(ui.painter(), card_rect, theme::GLASS_ACCENT);
    }
    let pointer_over_actions =
        actions_rect.is_some_and(|r| ui.rect_contains_pointer(r.expand(2.0)));
    if !is_active && !is_renaming && !is_confirming_delete && !more_open && !pointer_over_actions {
        let hit_rect = card_rect.intersect(ui.clip_rect());
        if hit_rect.is_positive() {
            let card_resp = ui
                .interact(
                    hit_rect,
                    egui::Id::new(("mp_preset_card_hit", &summary.id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(lang.t("presets.double_click_open_tip"));
            if card_resp.double_clicked() {
                request_or_prompt_unsaved(
                    state,
                    data,
                    PendingUnsavedAction::OpenPreset(summary.id.clone()),
                    commands,
                );
            }
        }
    }
    card_rect.height()
}

fn draw_preset_title_and_actions(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    summary: &PresetSummary,
    flags: PresetCardFlags,
    card_hovered: bool,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<Rect> {
    let lang = state.prefs.ui_lang;
    let ctrl_h = theme::control_h(ui);
    let actions_w = if flags.show_actions {
        ctrl_h * 4.0 + theme::sp::XS * 3.0 + theme::sp::S
    } else {
        0.0
    };
    let dirty_w = if flags.is_dirty { 12.0 } else { 0.0 };

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ctrl_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::XS;
            let title_max_w = (ui.available_width() - actions_w - dirty_w).max(40.0);

            ui.allocate_ui_with_layout(
                Vec2::new(title_max_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    draw_preset_title_label(
                        ui,
                        &summary.name,
                        flags.is_active,
                        flags.is_dirty,
                        card_hovered,
                        lang,
                        ctrl_h,
                    );
                },
            );

            if flags.show_actions {
                let actions_resp =
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::sp::XS;
                        draw_preset_more_menu(ui, state, summary, flags.more_menu_id);

                        if theme::icon_btn(
                            ui,
                            IconKind::Trash,
                            ButtonTone::Danger,
                            true,
                            lang.t("presets.delete"),
                        )
                        .clicked()
                        {
                            state.presets.confirm_delete_id = Some(summary.id.clone());
                            state.presets.renaming_id = None;
                        }

                        if theme::icon_btn(
                            ui,
                            IconKind::Export,
                            ButtonTone::Ghost,
                            true,
                            lang.t("presets.export_json"),
                        )
                        .clicked()
                        {
                            commands.push(
                                PresetCmd::ExportJsonFile {
                                    preset_id: Some(summary.id.clone()),
                                }
                                .into(),
                            );
                        }

                        if theme::icon_btn(
                            ui,
                            IconKind::Duplicate,
                            ButtonTone::Ghost,
                            true,
                            lang.t("presets.duplicate"),
                        )
                        .clicked()
                        {
                            commands.push(PresetCmd::DuplicatePreset(summary.id.clone()).into());
                        }
                    });
                Some(actions_resp.response.rect)
            } else {
                None
            }
        },
    )
    .inner
}

fn draw_preset_title_label(
    ui: &mut egui::Ui,
    name: &str,
    is_active: bool,
    is_dirty: bool,
    card_hovered: bool,
    lang: UiLanguage,
    ctrl_h: f32,
) {
    if !is_active && card_hovered {
        let icon_side = (ctrl_h * 0.54).clamp(9.0, 12.0);
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(icon_side), Sense::hover());
        paint_icon(
            ui.painter(),
            icon_rect,
            IconKind::ChevronRight,
            theme::GLASS_ACCENT,
        );
    }

    let label = egui::Label::new(RichText::new(name).strong().color(theme::GLASS_TEXT))
        .truncate()
        .selectable(false);
    ui.add(label);

    if is_dirty {
        let (dot_rect, dot_resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_rect.center(), 3.0, theme::GLASS_AMBER);
        dot_resp.on_hover_text(lang.t("presets.unsaved_dot_tip"));
    }
}

fn draw_preset_more_menu(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    summary: &PresetSummary,
    more_menu_id: egui::Id,
) {
    let lang = state.prefs.ui_lang;
    let more_resp = theme::icon_btn(
        ui,
        IconKind::MoreHoriz,
        ButtonTone::Ghost,
        true,
        lang.t("presets.more_actions"),
    );
    if more_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(more_menu_id));
    }
    egui::popup_below_widget(
        ui,
        more_menu_id,
        &more_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(136.0);
            if draw_popup_menu_row(ui, IconKind::Presets, lang.t("presets.rename")).clicked() {
                state.presets.renaming_id = Some(summary.id.clone());
                state.presets.rename_buffer = summary.name.clone();
                state.presets.confirm_delete_id = None;
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}

fn draw_popup_menu_row(ui: &mut egui::Ui, icon: IconKind, label: &str) -> egui::Response {
    let h = theme::control_h(ui);
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let (bg, fg) = if resp.is_pointer_button_down_on() {
        (theme::GLASS_FILL_PRESSED, Color32::WHITE)
    } else if resp.hovered() {
        (theme::GLASS_FILL_HOVER, theme::GLASS_TEXT)
    } else {
        (Color32::TRANSPARENT, theme::GLASS_TEXT)
    };
    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    let icon_side = (h * 0.62).clamp(10.0, 16.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(
            rect.left() + theme::sp::M + icon_side * 0.5,
            rect.center().y,
        ),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, icon, fg);
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let galley = painter.layout_no_wrap(label.to_owned(), font, fg);
    let text_x = icon_rect.right() + theme::sp::M;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_x, rect.top() + 1.0),
        Pos2::new(
            (rect.right() - theme::sp::S).max(text_x),
            rect.bottom() - 1.0,
        ),
    );
    painter.with_clip_rect(text_clip).galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}

fn draw_inline_rename_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    id: &PresetId,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let btn_side = theme::control_h(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let resp = ui
            .scope(|ui| {
                theme::apply_recessed_input_visuals(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut state.presets.rename_buffer)
                        .desired_width((ui.available_width() - btn_side * 2.0 - 16.0).max(64.0)),
                )
            })
            .inner;
        let commit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || theme::icon_btn(
                ui,
                IconKind::Check,
                ButtonTone::Primary,
                true,
                lang.t("presets.apply_rename_tip"),
            )
            .clicked();
        if commit {
            let trimmed = state.presets.rename_buffer.trim().to_owned();
            if !trimmed.is_empty() {
                commands.push(
                    PresetCmd::RenamePreset {
                        id: id.clone(),
                        new_name: trimmed,
                    }
                    .into(),
                );
            }
            state.presets.renaming_id = None;
        }
        if theme::icon_btn(
            ui,
            IconKind::Close,
            ButtonTone::Secondary,
            true,
            lang.t("presets.cancel"),
        )
        .clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            state.presets.renaming_id = None;
        }
    });
}
