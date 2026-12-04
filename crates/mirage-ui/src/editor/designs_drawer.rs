use egui::{Color32, CornerRadius, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Vec2};

use crate::catalog::search::fold_text;
use crate::i18n::UiLanguage;
use mirage_housing::editor::designs::DesignSummary;

use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone, Thumb};
use super::{DesignCmd, EditorUiCommand, EditorUiContext, EditorUiState, draw_icon_tile};

const CARD_GRID_GAP: f32 = theme::sp::M;
const PREVIEW_ICON_SIDE: f32 = theme::thumb(Thumb::Card);

#[derive(Clone, Copy)]
struct DesignCardLayout {
    card_w: f32,
    inner_h: f32,
    title_row_h: f32,
}

enum DesignCardMode {
    Normal { is_armed: bool },
    Renaming { submit: bool, cancel: bool },
    ConfirmingDelete,
    ConfirmingOverwrite,
}

pub fn draw_designs_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let sel_count = data.session.selection.len();
    draw_designs_toolbar(ui, state, sel_count, commands);
    ui.add_space(theme::sp::M);

    let lang = state.prefs.ui_lang;
    let mut fp = data.designs.len() as u64;
    for d in data.designs {
        fp = fp.rotate_left(7) ^ d.updated_at_unix ^ (d.name.len() as u64);
    }
    if !state.designs.cached_valid
        || state.designs.cached_fingerprint != fp
        || state.designs.cached_folded_names.len() != data.designs.len()
    {
        state.designs.cached_folded_names =
            data.designs.iter().map(|d| fold_text(&d.name)).collect();
        state.designs.cached_fingerprint = fp;
        state.designs.cached_valid = false;
    }
    if !state.designs.cached_valid || state.designs.cached_search != state.designs.search {
        let query = fold_text(&state.designs.search);
        state.designs.cached_filtered = data
            .designs
            .iter()
            .enumerate()
            .filter_map(|(idx, d)| {
                let folded = state
                    .designs
                    .cached_folded_names
                    .get(idx)
                    .map_or("", String::as_str);
                (query.is_empty() || folded.contains(&query) || d.id.as_str().contains(&query))
                    .then_some(idx)
            })
            .collect();
        state.designs.cached_search = state.designs.search.clone();
        state.designs.cached_valid = true;
    }
    let filtered = std::mem::take(&mut state.designs.cached_filtered);

    if data.designs.is_empty() {
        state.designs.cached_filtered = filtered;
        theme::VScroll::new("mp_designs_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                draw_designs_empty_state(ui, lang);
            });
        return;
    }

    if filtered.is_empty() {
        state.designs.cached_filtered = filtered;
        theme::VScroll::new("mp_designs_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let clear_lbl = lang.t("designs.clear_search");
                let clicked = ui
                    .scope(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        theme::empty_state(
                            ui,
                            IconKind::Search,
                            lang.t("designs.empty_search"),
                            Some(clear_lbl),
                        )
                    })
                    .inner;
                if clicked {
                    state.designs.search.clear();
                }
            });
        return;
    }

    let ctrl_h = theme::control_h(ui);
    let title_row_h = (ui.text_style_height(&egui::TextStyle::Body) + theme::sp::S)
        .ceil()
        .max(ctrl_h);
    let card_inner_h = PREVIEW_ICON_SIDE + theme::sp::S + title_row_h + theme::sp::S + ctrl_h;
    let card_h = card_inner_h + theme::sp::S * 2.0 + 2.0;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = CARD_GRID_GAP;
        let avail_w = (ui.available_width() - theme::SCROLL_BAR_TOTAL_W).max(180.0);
        let panel_px = super::panel_font_size_px(state.prefs.font_size_px);
        let min_card_w = (196.0 + (panel_px - 12.0).max(0.0) * 8.0).clamp(196.0, 244.0);
        let cols = ((avail_w + CARD_GRID_GAP) / (min_card_w + CARD_GRID_GAP))
            .floor()
            .clamp(1.0, 4.0) as usize;
        let card_w = ((avail_w - CARD_GRID_GAP * (cols - 1) as f32) / cols as f32)
            .floor()
            .max(150.0);
        let row_count = filtered.len().div_ceil(cols);

        let layout = DesignCardLayout {
            card_w,
            inner_h: card_inner_h,
            title_row_h,
        };

        theme::VScroll::new("mp_designs_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, card_h, row_count, |ui, row_range| {
                for row_idx in row_range {
                    let start = row_idx * cols;
                    let end = (start + cols).min(filtered.len());
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = CARD_GRID_GAP;
                        for &design_idx in &filtered[start..end] {
                            let summary = &data.designs[design_idx];
                            ui.allocate_ui_with_layout(
                                Vec2::new(card_w, card_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(card_w);
                                    ui.set_max_width(card_w);
                                    draw_design_card(
                                        ui, layout, summary, sel_count, state, data, commands,
                                    );
                                },
                            );
                        }
                    });
                }
            });
    });
    state.designs.cached_filtered = filtered;
}

fn draw_designs_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    sel_count: usize,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let avail_w = ui.available_width().max(200.0);
    let sel_count_str = sel_count.to_string();
    let save_lbl = lang.tf("designs.save_selection", &[("count", &sel_count_str)]);
    let name_hint = lang.t("designs.name_hint");
    let search_hint = lang.t("designs.search_hint");
    let ctrl_h = theme::control_h(ui);
    let btn_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| {
            egui::FontId::proportional(super::panel_font_size_px(state.prefs.font_size_px))
        });
    let measured_save_w = ui
        .painter()
        .layout_no_wrap(save_lbl.clone(), btn_font.clone(), theme::GLASS_TEXT)
        .size()
        .x
        .ceil()
        + theme::sp::L * 2.0;
    let import_lbl = lang.t("designs.import_btn");
    let measured_import_w = ui
        .painter()
        .layout_no_wrap(import_lbl.to_owned(), btn_font, theme::GLASS_TEXT)
        .size()
        .x
        .ceil()
        + theme::sp::L * 2.0;

    let mut submit_save = false;
    let mut trigger_import = false;
    let mut trigger_open_trash = false;
    let trash_slot = ctrl_h + theme::sp::M;
    let stacked = avail_w < measured_save_w + measured_import_w + trash_slot + 320.0;

    ui.scope(|ui| {
        theme::apply_recessed_input_visuals(ui);
        ui.spacing_mut().interact_size.y = ctrl_h;
        if stacked {
            ui.allocate_ui_with_layout(
                Vec2::new(avail_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(avail_w);
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let save_w = measured_save_w.min((avail_w * 0.48).max(90.0));
                    let input_w = (avail_w - save_w - theme::sp::XL - theme::sp::M).max(80.0);
                    submit_save = draw_new_design_input(ui, state, input_w, name_hint, sel_count);
                    if draw_save_selection_button(ui, &save_lbl, sel_count > 0, lang).clicked() {
                        submit_save = true;
                    }
                },
            );
            ui.add_space(theme::sp::S);
            ui.allocate_ui_with_layout(
                Vec2::new(avail_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(avail_w);
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let import_w = measured_import_w.min((avail_w * 0.38).max(70.0));
                    let search_w =
                        (avail_w - import_w - trash_slot - theme::sp::XL - theme::sp::M).max(80.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.designs.search)
                            .desired_width(search_w)
                            .hint_text(search_hint),
                    );
                    if draw_import_design_button(ui, import_lbl, lang).clicked() {
                        trigger_import = true;
                    }
                    if draw_design_trash_button(ui, lang).clicked() {
                        trigger_open_trash = true;
                    }
                },
            );
        } else {
            ui.allocate_ui_with_layout(
                Vec2::new(avail_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(avail_w);
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let search_w = ((avail_w - measured_save_w - measured_import_w - trash_slot)
                        * 0.34)
                        .clamp(110.0, 190.0);
                    let name_w = (avail_w
                        - measured_save_w
                        - measured_import_w
                        - trash_slot
                        - search_w
                        - 48.0)
                        .max(100.0);
                    submit_save = draw_new_design_input(ui, state, name_w, name_hint, sel_count);
                    if draw_save_selection_button(ui, &save_lbl, sel_count > 0, lang).clicked() {
                        submit_save = true;
                    }
                    if draw_import_design_button(ui, import_lbl, lang).clicked() {
                        trigger_import = true;
                    }
                    if draw_design_trash_button(ui, lang).clicked() {
                        trigger_open_trash = true;
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut state.designs.search)
                            .desired_width(search_w)
                            .hint_text(search_hint),
                    );
                },
            );
        }
    });

    if submit_save && sel_count > 0 {
        let name = state.designs.new_name.trim().to_owned();
        commands.push(DesignCmd::SaveCustomDesign { name }.into());
        state.designs.new_name.clear();
    }
    if trigger_import {
        commands.push(DesignCmd::ImportCustomDesigns.into());
    }
    if trigger_open_trash {
        commands.push(DesignCmd::OpenDesignTrashFolder.into());
    }
}

fn draw_import_design_button(ui: &mut egui::Ui, label: &str, lang: UiLanguage) -> egui::Response {
    theme::toned_button(ui, label, ButtonTone::Secondary, false, true)
        .on_hover_text(lang.t("designs.import_tip"))
}

fn draw_design_trash_button(ui: &mut egui::Ui, lang: UiLanguage) -> egui::Response {
    theme::icon_btn(
        ui,
        IconKind::Trash,
        ButtonTone::Ghost,
        true,
        lang.t("designs.open_trash_tip"),
    )
}

fn draw_new_design_input(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    width: f32,
    hint: &str,
    sel_count: usize,
) -> bool {
    let resp = ui.add(
        egui::TextEdit::singleline(&mut state.designs.new_name)
            .desired_width(width)
            .hint_text(hint),
    );
    if state.designs.focus_new_name {
        resp.request_focus();
        state.designs.focus_new_name = false;
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && sel_count > 0
}

fn draw_save_selection_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    lang: UiLanguage,
) -> egui::Response {
    let tip = if enabled {
        lang.t("designs.save_selection_tip")
    } else {
        lang.t("designs.save_selection_disabled_tip")
    };
    let resp = theme::toned_button(ui, label, ButtonTone::Primary, false, enabled);
    if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

fn draw_designs_empty_state(ui: &mut egui::Ui, lang: UiLanguage) {
    let msg = lang.t("designs.empty_none");
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::empty_state(ui, IconKind::Designs, msg, None);
    });
}

fn draw_design_card(
    ui: &mut egui::Ui,
    layout: DesignCardLayout,
    summary: &DesignSummary,
    sel_count: usize,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let is_armed = matches!(data.placement_hint, Some(super::PlacementHint::Design{id,..}) if id == summary.id.as_str());
    let frame = if is_armed {
        theme::selected_section_frame()
    } else {
        theme::section_frame()
    };
    let inner_w = (layout.card_w - frame.total_margin().sum().x).max(120.0);

    let frame_resp = frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);
        ui.set_min_height(layout.inner_h);

        draw_design_preview_row(ui, inner_w, summary, lang, data);
        ui.add_space(theme::sp::S);

        let is_renaming = state.designs.rename_id.as_ref() == Some(&summary.id);
        let is_confirming_delete = state.designs.confirm_delete_id.as_ref() == Some(&summary.id);
        let is_confirming_overwrite =
            state.designs.confirm_overwrite_id.as_ref() == Some(&summary.id);
        let confirm_prompt = if is_confirming_delete {
            Some(lang.t("designs.confirm_delete_prompt"))
        } else if is_confirming_overwrite {
            Some(lang.t("designs.confirm_overwrite_prompt"))
        } else {
            None
        };
        let (rename_submit, rename_cancel) = ui
            .allocate_ui_with_layout(
                Vec2::new(inner_w, layout.title_row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    draw_design_middle_row(ui, inner_w, summary, is_renaming, confirm_prompt, state)
                },
            )
            .inner;

        ui.add_space(theme::sp::S);
        let mode = if is_renaming {
            DesignCardMode::Renaming {
                submit: rename_submit,
                cancel: rename_cancel,
            }
        } else if is_confirming_delete {
            DesignCardMode::ConfirmingDelete
        } else if is_confirming_overwrite {
            DesignCardMode::ConfirmingOverwrite
        } else {
            DesignCardMode::Normal { is_armed }
        };
        draw_design_card_actions(ui, summary, sel_count, mode, state, commands);
    });
    if is_armed {
        theme::paint_left_accent_bar(ui.painter(), frame_resp.response.rect, theme::GLASS_ACCENT);
    }
}

fn draw_design_preview_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    lang: UiLanguage,
    data: &mut EditorUiContext<'_>,
) {
    let count_str = summary.item_count.to_string();
    let badge = lang.tf("designs.card_group_badge", &[("count", &count_str)]);
    ui.allocate_ui_with_layout(
        Vec2::new(inner_w, PREVIEW_ICON_SIDE),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            let max_icons = summary.preview_catalog_ids.len().min(4);
            for &cid in &summary.preview_catalog_ids[..max_icons] {
                let icon_id = data
                    .catalog
                    .and_then(|c| c.furniture_by_catalog(summary.scope, cid))
                    .map(|e| e.icon_id)
                    .unwrap_or(0);
                draw_icon_tile(
                    ui,
                    data.icon_atlas,
                    data.icon_atlas_texture_id,
                    data.frame_index,
                    icon_id,
                    Vec2::splat(PREVIEW_ICON_SIDE),
                );
            }
            if max_icons == 0 {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::splat(PREVIEW_ICON_SIDE), Sense::hover());
                paint_icon(
                    ui.painter(),
                    rect.shrink(theme::sp::S),
                    IconKind::Designs,
                    theme::GLASS_MUTED,
                );
            }
            let rem_w = ui.available_width().max(12.0);
            let (badge_rect, _) =
                ui.allocate_exact_size(Vec2::new(rem_w, PREVIEW_ICON_SIDE), Sense::hover());
            let small_font = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Small)
                .cloned()
                .unwrap_or_else(|| egui::FontId::proportional(11.0));
            let galley = ui
                .painter()
                .layout_no_wrap(badge, small_font, theme::GLASS_MUTED);
            let text_x = (badge_rect.right() - galley.size().x).max(badge_rect.left());
            let text_y = badge_rect.center().y - galley.size().y * 0.5;
            ui.painter().with_clip_rect(badge_rect).galley(
                Pos2::new(text_x, text_y),
                galley,
                theme::GLASS_MUTED,
            );
        },
    );
}

fn draw_design_middle_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    is_renaming: bool,
    confirm_prompt: Option<&str>,
    state: &mut EditorUiState,
) -> (bool, bool) {
    let lang = state.prefs.ui_lang;
    if is_renaming {
        let mut submit = false;
        let mut cancel = false;
        ui.scope(|ui| {
            theme::apply_recessed_input_visuals(ui);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.designs.rename_buffer)
                    .desired_width((inner_w - theme::sp::L).max(60.0))
                    .hint_text(lang.t("designs.rename_hint")),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
        return (submit, cancel);
    }

    if let Some(prompt) = confirm_prompt {
        ui.add(
            egui::Label::new(RichText::new(prompt).small().color(theme::GLASS_DANGER)).truncate(),
        );
        return (false, false);
    }

    ui.add(
        egui::Label::new(
            RichText::new(&summary.name)
                .strong()
                .color(theme::GLASS_TEXT),
        )
        .truncate(),
    )
    .on_hover_text(&summary.name);
    (false, false)
}

fn draw_design_card_actions(
    ui: &mut egui::Ui,
    summary: &DesignSummary,
    sel_count: usize,
    mode: DesignCardMode,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let is_armed = match mode {
        DesignCardMode::Renaming {
            mut submit,
            mut cancel,
        } => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                if theme::toned_button(ui, lang.t("designs.save"), ButtonTone::Primary, false, true)
                    .clicked()
                {
                    submit = true;
                }
                if theme::toned_button(
                    ui,
                    lang.t("designs.cancel"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    cancel = true;
                }
            });
            if submit {
                let trimmed = state.designs.rename_buffer.trim().to_owned();
                if !trimmed.is_empty() {
                    commands.push(
                        DesignCmd::RenameCustomDesign {
                            id: summary.id.clone(),
                            new_name: trimmed,
                        }
                        .into(),
                    );
                }
                state.designs.rename_id = None;
            } else if cancel {
                state.designs.rename_id = None;
            }
            return;
        }
        DesignCardMode::ConfirmingDelete => {
            if let Some(confirmed) = draw_card_confirm_row(ui, lang) {
                if confirmed {
                    commands.push(DesignCmd::DeleteCustomDesign(summary.id.clone()).into());
                }
                state.designs.confirm_delete_id = None;
            }
            return;
        }
        DesignCardMode::ConfirmingOverwrite => {
            if let Some(confirmed) = draw_card_confirm_row(ui, lang) {
                // Selection may have been cleared while the prompt was open.
                if confirmed && sel_count > 0 {
                    commands.push(DesignCmd::OverwriteCustomDesign(summary.id.clone()).into());
                }
                state.designs.confirm_overwrite_id = None;
            }
            return;
        }
        DesignCardMode::Normal { is_armed } => is_armed,
    };

    let mut place_clicked = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            let place_resp = theme::toned_button(
                ui,
                lang.t("designs.place"),
                ButtonTone::Primary,
                is_armed,
                true,
            )
            .on_hover_text(lang.t("designs.place_tip"));
            place_clicked = place_resp.clicked();
        },
        |ui| {
            draw_design_overflow_menu(ui, summary, sel_count, state);
        },
    );
    if place_clicked {
        commands.push(DesignCmd::ArmDesignGhost(summary.id.clone()).into());
        state.dock.bottom_dock_open = false;
        state.modals.catalog_fav_menu = None;
    }
}

/// Danger "Confirm" + "Cancel" pair shared by the destructive card prompts.
/// Returns `Some(true)` on confirm, `Some(false)` on cancel, `None` otherwise.
fn draw_card_confirm_row(ui: &mut egui::Ui, lang: UiLanguage) -> Option<bool> {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let confirm = theme::toned_button(
            ui,
            lang.t("designs.confirm"),
            ButtonTone::Danger,
            false,
            true,
        )
        .clicked();
        let cancel = theme::toned_button(
            ui,
            lang.t("designs.cancel"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked();
        if confirm {
            Some(true)
        } else if cancel {
            Some(false)
        } else {
            None
        }
    })
    .inner
}

fn draw_design_overflow_menu(
    ui: &mut egui::Ui,
    summary: &DesignSummary,
    sel_count: usize,
    state: &mut EditorUiState,
) {
    let lang = state.prefs.ui_lang;
    let menu_id = ui.make_persistent_id(("mp_design_more_menu", &summary.id));
    let more_resp = theme::icon_btn(
        ui,
        IconKind::MoreHoriz,
        ButtonTone::Ghost,
        true,
        lang.t("designs.actions_tip"),
    );
    if more_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(menu_id));
    }

    egui::popup_below_widget(
        ui,
        menu_id,
        &more_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(148.0);
            ui.spacing_mut().item_spacing.y = theme::sp::XS;
            let ow_enabled = sel_count > 0;
            let ow_resp = draw_popup_action_item(
                ui,
                IconKind::Export,
                lang.t("designs.overwrite"),
                ow_enabled,
                false,
            )
            .on_hover_text(lang.t("designs.overwrite_tip"))
            .on_disabled_hover_text(lang.t("designs.overwrite_disabled_tip"));
            if ow_resp.clicked() {
                state.designs.confirm_overwrite_id = Some(summary.id.clone());
                state.designs.confirm_delete_id = None;
                state.designs.rename_id = None;
                ui.memory_mut(|m| m.close_popup());
            }

            if draw_popup_action_item(ui, IconKind::Designs, lang.t("designs.rename"), true, false)
                .clicked()
            {
                state.designs.rename_id = Some(summary.id.clone());
                state.designs.rename_buffer = summary.name.clone();
                state.designs.confirm_delete_id = None;
                state.designs.confirm_overwrite_id = None;
                ui.memory_mut(|m| m.close_popup());
            }

            theme::hairline(ui);

            if draw_popup_action_item(ui, IconKind::Trash, lang.t("designs.delete"), true, true)
                .clicked()
            {
                state.designs.confirm_delete_id = Some(summary.id.clone());
                state.designs.confirm_overwrite_id = None;
                state.designs.rename_id = None;
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}

fn draw_popup_action_item(
    ui: &mut egui::Ui,
    icon: IconKind,
    label: &str,
    enabled: bool,
    danger: bool,
) -> egui::Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let h = theme::control_h(ui);
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = actual_enabled && resp.hovered();
    let pressed = actual_enabled && resp.is_pointer_button_down_on();
    let (bg, fg) = if !actual_enabled {
        (Color32::TRANSPARENT, theme::GLASS_DISABLED)
    } else if danger {
        if pressed {
            (theme::GLASS_DANGER_TINT_PRESSED, theme::GLASS_DANGER_TEXT)
        } else if hovered {
            (theme::GLASS_DANGER_TINT_HOVER, theme::GLASS_DANGER)
        } else {
            (Color32::TRANSPARENT, theme::GLASS_TEXT_DIM)
        }
    } else if pressed {
        (theme::GLASS_FILL_PRESSED, Color32::WHITE)
    } else if hovered {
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
        .unwrap_or_else(|| egui::FontId::proportional(super::DEFAULT_FONT_SIZE_PX));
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
