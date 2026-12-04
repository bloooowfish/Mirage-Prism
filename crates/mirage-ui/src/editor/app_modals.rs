use egui::{Color32, CornerRadius, RichText, Stroke, Vec2};

use crate::catalog::types::renovation_row_size;
use crate::housing_scene::ids::HouseSize;
use crate::i18n::UiLanguage;

use super::theme::{self, ButtonTone};
use super::{
    ALL_DISTRICTS, AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState,
    PendingUnsavedAction, PresetCmd, SettingsCmd, district_label, house_size_label,
};

pub fn draw_modals(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if state.modals.new_preset_modal.open {
        draw_new_preset_modal(ctx, state, data, commands);
    } else {
        state.modals.new_preset_modal.focus_name = true;
    }
    if state.modals.save_as_modal.open {
        draw_save_as_modal(ctx, state, commands);
    } else {
        state.modals.save_as_modal.focus_name = true;
    }
    if state.modals.unsaved_prompt.is_some() {
        draw_unsaved_modal(ctx, state, data, commands);
    }
    if state.modals.pending_size_change.is_some() {
        draw_size_change_confirm_modal(ctx, state, data, commands);
    }
    if state.modals.quit_confirm_open {
        draw_quit_confirm_modal(ctx, state, commands);
    }
}

/// Blocking dialog: dims the scene and blocks the HUD and drawers until it is
/// answered, like the Options modal. Esc is routed through
/// `EditorUiState::dismiss_top_modal`, so a stray backdrop click does not
/// throw away what was typed.
fn show_dialog<R>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    font_size_px: f32,
    max_width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let clamped_max = (ctx.screen_rect().width() - 48.0).clamp(240.0, max_width);
    egui::Modal::new(egui::Id::new(id))
        .frame(theme::modal_frame())
        .backdrop_color(Color32::from_black_alpha(110))
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), font_size_px);
            ui.set_max_width(clamped_max);
            ui.label(RichText::new(title).strong().color(theme::GLASS_TEXT));
            ui.add_space(theme::sp::M);
            add_contents(ui)
        })
        .inner
}

/// Focuses a dialog's name field once on open (so typing works immediately without
/// fighting Esc or other controls) and reports Enter pressed inside it as "confirm".
fn autofocus_and_enter(ui: &egui::Ui, resp: &egui::Response, focus_pending: &mut bool) -> bool {
    if std::mem::take(focus_pending) {
        resp.request_focus();
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// Explains a greyed-out confirm button. `toned_button` only drops the click
/// sense when disabled, so a normal hover tooltip still shows.
fn name_required_tip(resp: egui::Response, valid: bool, lang: UiLanguage) -> egui::Response {
    if valid {
        resp
    } else {
        resp.on_hover_text(lang.t("presets.name_required"))
    }
}

fn draw_new_preset_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let font_px = state.prefs.font_size_px;
    let mut submit_by_enter = false;
    show_dialog(
        ctx,
        "mp_modal_new_preset",
        lang.t("presets.new_modal_title"),
        font_px,
        400.0,
        |ui| {
            theme::apply_recessed_input_visuals(ui);
            ui.set_min_width(340.0);
            egui::Grid::new("mp_new_preset_grid")
                .num_columns(2)
                .spacing([theme::sp::L, theme::sp::L])
                .show(ui, |ui| {
                    ui.label(lang.t("presets.new_modal_name"));
                    let name_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.modals.new_preset_modal.name)
                            .desired_width(210.0),
                    );
                    submit_by_enter = autofocus_and_enter(
                        ui,
                        &name_resp,
                        &mut state.modals.new_preset_modal.focus_name,
                    );
                    ui.end_row();

                    ui.label(lang.t("presets.new_modal_size"));
                    egui::ComboBox::from_id_salt("mp_new_size")
                        .width(210.0)
                        .truncate()
                        .selected_text(house_size_label(lang, state.modals.new_preset_modal.size))
                        .show_ui(ui, |ui| {
                            for size in HouseSize::UI_ALL {
                                ui.selectable_value(
                                    &mut state.modals.new_preset_modal.size,
                                    size,
                                    house_size_label(lang, size),
                                );
                            }
                        });
                    let modal_size = state.modals.new_preset_modal.size;
                    let reno_id = state.modals.new_preset_modal.renovation_row_id;
                    if reno_id != 0 {
                        let valid = data
                            .catalog
                            .and_then(|c| c.renovations.iter().find(|r| r.row_id == reno_id))
                            .map_or_else(
                                || renovation_row_size(reno_id) == Some(modal_size),
                                |r| r.matches_size(modal_size),
                            );
                        if !valid {
                            state.modals.new_preset_modal.renovation_row_id = 0;
                        }
                    }
                    ui.end_row();

                    ui.label(lang.t("presets.new_modal_district"));
                    egui::ComboBox::from_id_salt("mp_new_district")
                        .width(210.0)
                        .truncate()
                        .selected_text(district_label(lang, state.modals.new_preset_modal.district))
                        .show_ui(ui, |ui| {
                            for dist in ALL_DISTRICTS {
                                ui.selectable_value(
                                    &mut state.modals.new_preset_modal.district,
                                    dist,
                                    district_label(lang, dist),
                                );
                            }
                        });
                    ui.end_row();

                    ui.label(lang.t("presets.new_modal_renovation"));
                    if state.modals.new_preset_modal.size.is_single_room() {
                        state.modals.new_preset_modal.renovation_row_id = 0;
                        ui.colored_label(
                            theme::GLASS_MUTED,
                            lang.t("presets.new_modal_single_room"),
                        );
                    } else {
                        draw_renovation_combo(
                            ui,
                            "mp_new_reno",
                            state.modals.new_preset_modal.size,
                            &mut state.modals.new_preset_modal.renovation_row_id,
                            data.catalog,
                            lang,
                        );
                    }
                    ui.end_row();
                });

            ui.add_space(theme::sp::L);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let valid = !state.modals.new_preset_modal.name.trim().is_empty();
                    let create_clicked = name_required_tip(
                        theme::toned_button(
                            ui,
                            lang.t("presets.create"),
                            ButtonTone::Primary,
                            false,
                            valid,
                        ),
                        valid,
                        lang,
                    )
                    .clicked();
                    if valid && (create_clicked || submit_by_enter) {
                        commands.push(
                            PresetCmd::CreateBlankPreset {
                                name: state.modals.new_preset_modal.name.trim().to_owned(),
                                size: state.modals.new_preset_modal.size,
                                district: state.modals.new_preset_modal.district,
                                renovation_row_id: state.modals.new_preset_modal.renovation_row_id,
                            }
                            .into(),
                        );
                        state.modals.new_preset_modal.open = false;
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
                        state.modals.new_preset_modal.open = false;
                    }
                });
            });
        },
    );
}

fn draw_renovation_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    size: HouseSize,
    row_id: &mut u16,
    catalog: Option<&crate::catalog::HousingCatalog>,
    lang: UiLanguage,
) {
    let default_lbl = lang.t("presets.renovation_default");
    let selected_text = if *row_id == 0 {
        default_lbl.to_owned()
    } else {
        catalog
            .and_then(|c| c.renovations.iter().find(|r| r.row_id == *row_id))
            .map(|r| format!("#{}: {}", r.row_id, r.name))
            .unwrap_or_else(|| {
                let id_str = row_id.to_string();
                lang.tf("presets.renovation_fallback", &[("id", &id_str)])
            })
    };
    egui::ComboBox::from_id_salt(id_salt)
        .width(210.0)
        .truncate()
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            ui.selectable_value(row_id, 0, default_lbl);
            if let Some(cat) = catalog {
                for r in cat.renovations_for_size(size) {
                    ui.selectable_value(row_id, r.row_id, format!("#{}: {}", r.row_id, r.name));
                }
            } else {
                for id in (1..=21u16).filter(|&id| renovation_row_size(id) == Some(size)) {
                    let id_str = id.to_string();
                    ui.selectable_value(
                        row_id,
                        id,
                        lang.tf("presets.renovation_fallback", &[("id", &id_str)]),
                    );
                }
            }
        });
}

fn draw_save_as_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let font_px = state.prefs.font_size_px;
    show_dialog(
        ctx,
        "mp_modal_save_as",
        lang.t("presets.save_as_title"),
        font_px,
        340.0,
        |ui| {
            theme::apply_recessed_input_visuals(ui);
            ui.set_min_width(300.0);
            ui.label(lang.t("presets.save_as_name_label"));
            let name_resp = ui.add(
                egui::TextEdit::singleline(&mut state.modals.save_as_modal.name)
                    .desired_width(280.0),
            );
            let submit_by_enter =
                autofocus_and_enter(ui, &name_resp, &mut state.modals.save_as_modal.focus_name);
            ui.add_space(theme::sp::L);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let valid = !state.modals.save_as_modal.name.trim().is_empty();
                    let save_clicked = name_required_tip(
                        theme::toned_button(
                            ui,
                            lang.t("presets.save"),
                            ButtonTone::Primary,
                            false,
                            valid,
                        ),
                        valid,
                        lang,
                    )
                    .clicked();
                    if valid && (save_clicked || submit_by_enter) {
                        commands.push(
                            PresetCmd::SavePresetAs {
                                new_name: state.modals.save_as_modal.name.trim().to_owned(),
                            }
                            .into(),
                        );
                        state.modals.save_as_modal.open = false;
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
                        state.modals.save_as_modal.open = false;
                    }
                });
            });
        },
    );
}

fn draw_unsaved_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some(pending) = state.modals.unsaved_prompt.clone() else {
        return;
    };
    let lang = state.prefs.ui_lang;
    let prompt_line = unsaved_prompt_line(lang, &pending);
    let dirty_msg = lang.tf(
        "presets.unsaved_dirty_msg",
        &[("name", data.session.document.meta.name.as_str())],
    );

    let font_px = state.prefs.font_size_px;
    show_dialog(
        ctx,
        "mp_modal_unsaved",
        lang.t("presets.unsaved_modal_title"),
        font_px,
        420.0,
        |ui| {
            ui.set_min_width(340.0);
            ui.add(egui::Label::new(RichText::new(dirty_msg).color(theme::GLASS_AMBER)).wrap());
            ui.add(egui::Label::new(prompt_line).wrap());
            ui.add_space(theme::sp::XL);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    if theme::toned_button(
                        ui,
                        lang.t("presets.save_and_continue"),
                        ButtonTone::Primary,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        commands.push(
                            PresetCmd::ResolveUnsaved {
                                action: pending.clone(),
                                save_first: true,
                            }
                            .into(),
                        );
                        state.modals.unsaved_prompt = None;
                    }
                    let dont_save_btn = egui::Button::new(
                        RichText::new(lang.t("presets.dont_save")).color(theme::GLASS_WARN_TEXT),
                    )
                    .fill(theme::GLASS_FILL_SUBTLE)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(theme::radius::CTRL))
                    .min_size(Vec2::new(0.0, theme::control_h(ui)));
                    if ui.add(dont_save_btn).clicked() {
                        commands.push(
                            PresetCmd::ResolveUnsaved {
                                action: pending.clone(),
                                save_first: false,
                            }
                            .into(),
                        );
                        state.modals.unsaved_prompt = None;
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
                        state.modals.unsaved_prompt = None;
                    }
                });
            });
        },
    );
}

fn unsaved_prompt_line(lang: UiLanguage, pending: &PendingUnsavedAction) -> &'static str {
    match pending {
        PendingUnsavedAction::CloseApp => lang.t("presets.unsaved_prompt_close"),
        PendingUnsavedAction::RestoreRecovery(_) => {
            lang.t("presets.unsaved_prompt_restore_recovery")
        }
        PendingUnsavedAction::NewPreset => lang.t("presets.unsaved_prompt_new_preset"),
        PendingUnsavedAction::OpenPreset(_) => lang.t("presets.unsaved_prompt_open_preset"),
        PendingUnsavedAction::ImportJson => lang.t("presets.unsaved_prompt_import_json"),
    }
}

fn draw_quit_confirm_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let font_px = state.prefs.font_size_px;
    show_dialog(
        ctx,
        "mp_modal_quit_confirm",
        lang.t("presets.quit_modal_title"),
        font_px,
        320.0,
        |ui| {
            ui.set_min_width(280.0);
            ui.add(egui::Label::new(lang.t("presets.quit_modal_body")).wrap());
            ui.add_space(theme::sp::XL);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    if theme::toned_button(
                        ui,
                        lang.t("presets.quit_confirm"),
                        ButtonTone::Danger,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        commands.push(SettingsCmd::ConfirmQuitApp.into());
                        state.modals.quit_confirm_open = false;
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
                        state.modals.quit_confirm_open = false;
                    }
                });
            });
        },
    );
}

fn draw_size_change_confirm_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some((next_size, district)) = state.modals.pending_size_change else {
        return;
    };
    let lang = state.prefs.ui_lang;
    let cur_size = data.session.document.shell.size;
    let transition = format!(
        "{} -> {}",
        house_size_label(lang, cur_size),
        house_size_label(lang, next_size)
    );
    let undo_key = state
        .prefs
        .keybinds
        .label(crate::keybinds::ShortcutAction::Undo);
    let warn_body = if undo_key.is_empty() {
        lang.t("presets.size_change_warn_no_key").to_owned()
    } else {
        lang.tf("presets.size_change_warn", &[("key", &undo_key)])
    };

    let font_px = state.prefs.font_size_px;
    show_dialog(
        ctx,
        "mp_modal_size_change_confirm",
        lang.t("presets.size_change_modal_title"),
        font_px,
        420.0,
        |ui| {
            ui.set_min_width(340.0);
            ui.label(
                RichText::new(transition)
                    .strong()
                    .color(theme::GLASS_ACCENT),
            );
            ui.add_space(theme::sp::M);
            ui.add(egui::Label::new(RichText::new(warn_body).color(theme::GLASS_AMBER)).wrap());
            ui.add_space(theme::sp::XL);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    if theme::toned_button(
                        ui,
                        lang.t("presets.size_change_confirm"),
                        ButtonTone::Danger,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        commands.push(
                            AppearanceCmd::ConfirmHouseSizeReset {
                                size: next_size,
                                district,
                            }
                            .into(),
                        );
                        state.modals.pending_size_change = None;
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
                        state.modals.pending_size_change = None;
                    }
                });
            });
        },
    );
}
