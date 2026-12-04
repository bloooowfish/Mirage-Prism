use egui::{CornerRadius, Pos2, Rect, RichText, Sense, Vec2};

use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, ButtonTone};
use super::super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, PresetCmd,
    house_size_short,
};

pub(super) fn draw_trash_section(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let was_open = state.presets.trash_open;
    let header_label = if state.presets.trash_cache.is_empty() {
        lang.t("presets.trash").to_owned()
    } else {
        let count_str = state.presets.trash_cache.len().to_string();
        lang.tf("presets.trash_count", &[("count", &count_str)])
    };

    let bar_h = theme::control_h(ui);
    let bar_w = ui.available_width().max(80.0);
    let (bar_rect, bar_resp) = ui.allocate_exact_size(Vec2::new(bar_w, bar_h), Sense::click());
    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bar_resp.hovered() {
        painter.rect_filled(bar_rect, cr, theme::GLASS_ROW_HOVER);
    }
    let icon_side = (bar_h * 0.62).clamp(10.0, 16.0);
    let fg = if bar_resp.hovered() || was_open {
        theme::GLASS_TEXT
    } else {
        theme::GLASS_TEXT_DIM
    };
    let trash_rect = Rect::from_center_size(
        Pos2::new(
            bar_rect.left() + theme::sp::S + icon_side * 0.5,
            bar_rect.center().y,
        ),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, trash_rect, IconKind::Trash, fg);

    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let galley = painter.layout_no_wrap(header_label, font, fg);
    let text_x = trash_rect.right() + theme::sp::M;
    painter.galley(
        Pos2::new(text_x, bar_rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );

    let chevron = if was_open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let chevron_side = (bar_h * 0.55).clamp(9.0, 14.0);
    let chevron_rect = Rect::from_center_size(
        Pos2::new(
            bar_rect.right() - theme::sp::S - chevron_side * 0.5,
            bar_rect.center().y,
        ),
        Vec2::splat(chevron_side),
    );
    paint_icon(painter, chevron_rect, chevron, theme::GLASS_MUTED);

    if bar_resp.clicked() {
        state.presets.trash_open = !was_open;
    }

    if state.presets.trash_open {
        if !was_open || state.presets.trash_needs_refresh {
            state.presets.trash_cache = data.repo.list_trash().unwrap_or_default();
            state.presets.trash_needs_refresh = false;
        }
        ui.add_space(theme::sp::S);
        draw_trash_body(ui, state, commands);
    }
}

fn draw_trash_body(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        if theme::toned_button(
            ui,
            lang.t("presets.trash_refresh"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked()
        {
            state.presets.trash_needs_refresh = true;
        }
        if !state.presets.trash_cache.is_empty() {
            if state.presets.confirm_empty_trash {
                if theme::toned_button(
                    ui,
                    lang.t("presets.trash_confirm_empty"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(PresetCmd::EmptyTrash.into());
                    state.presets.confirm_empty_trash = false;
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
                    state.presets.confirm_empty_trash = false;
                }
            } else if theme::toned_button(
                ui,
                lang.t("presets.trash_empty_btn"),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                state.presets.confirm_empty_trash = true;
            }
        }
    });

    if state.presets.trash_cache.is_empty() {
        ui.add_space(theme::sp::S);
        ui.colored_label(theme::GLASS_MUTED, lang.t("presets.trash_empty_msg"));
        return;
    }

    ui.add_space(theme::sp::S);
    let row_h = theme::row_h(ui);
    let entries = std::mem::take(&mut state.presets.trash_cache);
    let mut needs_refresh = false;
    theme::VScroll::new("mp_trash_scroll")
        .max_height(120.0)
        .show_rows(ui, row_h, entries.len(), |ui, row_range| {
            for entry in &entries[row_range] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::S;
                    let text_w = (ui.available_width() - 120.0).max(60.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, row_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "[{}] {}",
                                        house_size_short(lang, entry.size),
                                        entry.name
                                    ))
                                    .small()
                                    .color(theme::GLASS_TEXT),
                                )
                                .truncate(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::sp::S;
                        if theme::toned_button(
                            ui,
                            lang.t("presets.trash_purge"),
                            ButtonTone::Danger,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            commands.push(
                                PresetCmd::PurgeTrashEntry {
                                    size: entry.size,
                                    file_name: entry.file_name.clone(),
                                }
                                .into(),
                            );
                            needs_refresh = true;
                        }
                        if theme::toned_button(
                            ui,
                            lang.t("presets.trash_restore"),
                            ButtonTone::Secondary,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            commands.push(
                                PresetCmd::RestoreTrashEntry {
                                    size: entry.size,
                                    file_name: entry.file_name.clone(),
                                }
                                .into(),
                            );
                            needs_refresh = true;
                        }
                    });
                });
            }
        });
    state.presets.trash_cache = entries;
    if needs_refresh {
        state.presets.trash_needs_refresh = true;
    }
}
