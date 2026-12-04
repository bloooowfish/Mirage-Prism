use egui::{Align, Layout, RichText, Vec2};

use crate::i18n::UiLanguage;
use crate::ui::UiActions;

use super::super::theme::{
    self, ButtonTone, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM, GLASS_WARN_TEXT, sp,
};
use super::super::{
    CatalogCmd, EditorUiContext, EditorUiState, FONT_SIZE_PRESETS, MAX_FONT_SIZE_PX,
    MIN_FONT_SIZE_PX, SettingsCmd, UI_SCALE_PRESETS, WorkspaceCmd, apply_font_size_to_context,
    clamp_font_size, panel_font_size_px,
};
use super::{
    OptionsModalArgs, SliderSpec, draw_options_section, draw_row_header, draw_stacked_slider,
    options_label_width,
};

pub(super) fn draw_interface_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_language_card(ui, state, data, args.actions, lang);
    draw_game_install_card(ui, state, args.actions, lang);
    draw_scale_and_font_card(ui, state, data, args, lang);
    draw_placement_validation_card(ui, data, args.actions, lang);
    draw_diagnostics_card(ui, state, args.actions, lang);
}

fn draw_diagnostics_card(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.t("options.diagnostics.section"), None, |ui| {
        ui.label(
            RichText::new(lang.t("options.diagnostics.logs_title"))
                .small()
                .color(GLASS_TEXT_DIM),
        );
        let directory = state.infra.log_dir;
        if let Some(path) = directory {
            ui.add(
                egui::Label::new(
                    RichText::new(path.display().to_string())
                        .monospace()
                        .small()
                        .color(GLASS_TEXT),
                )
                .truncate(),
            );
        } else {
            ui.label(lang.t("options.diagnostics.file_logging_unavailable"));
        }

        ui.add_space(sp::XS);
        if theme::toned_button(
            ui,
            lang.t("options.diagnostics.open_logs_folder"),
            ButtonTone::Secondary,
            false,
            directory.is_some(),
        )
        .clicked()
            && directory.is_some()
        {
            actions
                .editor_commands
                .push(SettingsCmd::OpenLogsFolder.into());
        }

        let mut verbose = state.infra.verbose_logging;
        if ui
            .checkbox(&mut verbose, lang.t("options.diagnostics.verbose_logs"))
            .changed()
        {
            actions
                .editor_commands
                .push(SettingsCmd::SetVerboseLogging(verbose).into());
        }
        if state.infra.env_filter_active {
            ui.label(lang.t("options.diagnostics.env_override_note"));
        }

        ui.add_space(sp::M);
        theme::hairline(ui);
        ui.add_space(sp::S);
        draw_shader_cache_controls(ui, state, actions, lang);
    });
}

fn draw_shader_cache_controls(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    ui.label(
        RichText::new(lang.t("options.diagnostics.shader_cache_title"))
            .small()
            .color(GLASS_TEXT_DIM),
    );
    let has_cache_dir = state.infra.shader_cache_dir.is_some();
    if let Some(path) = state.infra.shader_cache_dir.as_deref() {
        ui.add(
            egui::Label::new(
                RichText::new(path.display().to_string())
                    .monospace()
                    .small()
                    .color(GLASS_TEXT),
            )
            .truncate(),
        );
    }

    ui.add_space(sp::XS);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(sp::S);
        if theme::toned_button(
            ui,
            lang.t("options.diagnostics.open_shader_cache_folder"),
            ButtonTone::Secondary,
            false,
            has_cache_dir,
        )
        .clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::OpenShaderCacheFolder.into());
        }

        if theme::toned_button(
            ui,
            lang.t("options.diagnostics.clear_shader_cache"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::ClearShaderCache.into());
        }
    });

    ui.add_space(sp::XS);
    ui.add(
        egui::Label::new(
            RichText::new(lang.t("options.diagnostics.shader_cache_note"))
                .small()
                .color(GLASS_MUTED),
        )
        .wrap(),
    );
}

fn draw_game_install_card(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.t("options.install.section"), None, |ui| {
        let shown_path = state
            .infra
            .configured_game_dir
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(&state.infra.active_game_dir);
        let path_str = shown_path.to_string_lossy();
        let path_display = if path_str.is_empty() {
            lang.t("options.install.not_set").to_owned()
        } else {
            path_str.into_owned()
        };
        let btn_lbl = lang.t("options.install.change_path");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::M;
            let btn_w = 104.0;
            let text_w = (ui.available_width() - btn_w - sp::M).max(80.0);
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 0.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_max_width(text_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&path_display)
                                .monospace()
                                .small()
                                .color(GLASS_TEXT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&path_display);
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::toned_button(ui, btn_lbl, ButtonTone::Secondary, false, true).clicked() {
                    actions
                        .editor_commands
                        .push(SettingsCmd::PickGameInstallDir.into());
                }
            });
        });

        let pending_restart =
            state.infra.configured_game_dir.as_ref().is_some_and(|cfg| {
                !cfg.as_os_str().is_empty() && cfg != &state.infra.active_game_dir
            });
        if pending_restart {
            ui.add_space(sp::S);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(sp::M);
                ui.label(
                    RichText::new(lang.t("options.install.restart_required"))
                        .small()
                        .color(GLASS_WARN_TEXT),
                );
                if theme::toned_button(
                    ui,
                    lang.t("options.install.restart_now"),
                    ButtonTone::Primary,
                    false,
                    true,
                )
                .clicked()
                {
                    actions.editor_commands.push(SettingsCmd::RestartApp.into());
                }
            });
        }

        ui.add_space(sp::M);
        theme::hairline(ui);
        ui.add_space(sp::S);
        draw_extra_game_dirs_list(ui, state, actions, lang);

        ui.add_space(sp::S);
        ui.add(
            egui::Label::new(
                RichText::new(lang.t("options.install.placeholder_note"))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );
    });
}

fn draw_extra_game_dirs_list(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let add_lbl = lang.t("options.install.add_extra_path");
    let title_lbl = lang.t("options.install.extra_clients_title");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::M;
        let btn_w = theme::measure_toned_btn_width(ui, add_lbl);
        let text_w = (ui.available_width() - btn_w - sp::M).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 0.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_max_width(text_w);
                ui.add(
                    egui::Label::new(RichText::new(title_lbl).small().color(GLASS_TEXT_DIM)).wrap(),
                );
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toned_button(ui, add_lbl, ButtonTone::Secondary, false, true).clicked() {
                actions
                    .editor_commands
                    .push(SettingsCmd::PickExtraGameDir.into());
            }
        });
    });

    if state.infra.extra_game_dirs.is_empty() {
        ui.add_space(sp::XS);
        ui.add(
            egui::Label::new(
                RichText::new(lang.t("options.install.extra_clients_empty_note"))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );
        return;
    }

    let remove_lbl = lang.t("options.install.remove_extra_path");
    for (dir, langs) in &state.infra.extra_game_dirs {
        ui.add_space(sp::XS);
        let lang_tag = crate::game_path::format_languages_summary(langs);
        let dir_str = dir.to_string_lossy();
        let line = format!("[{lang_tag}] {dir_str}");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            let btn_w = theme::measure_toned_btn_width(ui, remove_lbl);
            let text_w = (ui.available_width() - btn_w - sp::S).max(80.0);
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 0.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_max_width(text_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&line).monospace().small().color(GLASS_TEXT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(dir_str.as_ref());
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::toned_button(ui, remove_lbl, ButtonTone::Ghost, false, true).clicked() {
                    actions
                        .editor_commands
                        .push(SettingsCmd::RemoveExtraGameDir(dir.clone()).into());
                }
            });
        });
    }
}

fn draw_placement_validation_card(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.t("options.validation.section"), None, |ui| {
        let mut show_highlights = data.show_validation_highlights;
        if ui
            .checkbox(
                &mut show_highlights,
                lang.t("options.validation.highlight_violations"),
            )
            .changed()
        {
            actions
                .editor_commands
                .push(WorkspaceCmd::SetShowValidationHighlights(show_highlights).into());
        }

        ui.add_space(sp::M);
        let mut auto_attach = data.auto_attach_wall_mounted;
        if ui
            .checkbox(
                &mut auto_attach,
                lang.t("options.validation.auto_attach_wall"),
            )
            .changed()
        {
            actions
                .editor_commands
                .push(WorkspaceCmd::SetAutoAttachWallMounted(auto_attach).into());
        }
    });
}

fn draw_language_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.t("options.language.section"), None, |ui| {
        let ui_lang_label = lang.t("options.language.ui_language");
        let game_lang_label = lang.t("options.language.game_language");
        let label_w = options_label_width(ui, &[ui_lang_label, game_lang_label]);

        theme::labeled_row(ui, ui_lang_label, label_w, |ui, combo_w| {
            let mut selected_ui = state.prefs.ui_lang;
            let mut changed = false;
            egui::ComboBox::from_id_salt("mp_opt_ui_lang")
                .width(combo_w.min(230.0))
                .selected_text(selected_ui.display_label())
                .show_ui(ui, |ui| {
                    for candidate in UiLanguage::available_languages() {
                        if ui
                            .selectable_value(
                                &mut selected_ui,
                                candidate,
                                candidate.display_label(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            if changed && selected_ui != state.prefs.ui_lang {
                state.prefs.ui_lang = selected_ui;
                actions
                    .editor_commands
                    .push(SettingsCmd::SetUiLanguage(selected_ui).into());
            }
        });

        ui.add_space(sp::L);
        theme::labeled_row(ui, game_lang_label, label_w, |ui, combo_w| {
            if let Some(catalog) = data.catalog
                && !catalog.available_langs.is_empty()
            {
                let mut selected_game = catalog.active_lang;
                let mut changed = false;
                egui::ComboBox::from_id_salt("mp_opt_catalog_lang")
                    .width(combo_w.min(230.0))
                    .selected_text(selected_game.display_label())
                    .show_ui(ui, |ui| {
                        for &candidate in &catalog.available_langs {
                            if ui
                                .selectable_value(
                                    &mut selected_game,
                                    candidate,
                                    candidate.display_label(),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
                if changed && selected_game != catalog.active_lang {
                    actions
                        .editor_commands
                        .push(CatalogCmd::SetCatalogLanguage(selected_game).into());
                }
            } else {
                let loading_msg = lang.t("options.language.loading_client_langs");
                ui.add(
                    egui::Label::new(RichText::new(loading_msg).small().color(GLASS_MUTED))
                        .truncate(),
                )
                .on_hover_text(loading_msg);
            }
        });

        draw_missing_font_guidance(ui, state, actions, lang);
    });
}

fn draw_missing_font_guidance(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let target_lang = state.prefs.ui_lang;
    if !state.infra.font_status.missing_for_language(target_lang) {
        return;
    }
    let guide_key = match target_lang {
        UiLanguage::Ko => "options.language.missing_font_ko",
        UiLanguage::Ja => "options.language.missing_font_ja",
        UiLanguage::En | UiLanguage::External(_) => return,
    };
    let fonts_dir = state
        .infra
        .fonts_dir
        .clone()
        .unwrap_or_else(crate::ui::custom_fonts_dir);

    ui.add_space(sp::M);
    theme::hairline(ui);
    ui.add_space(sp::S);
    ui.add(
        egui::Label::new(
            RichText::new(lang.t(guide_key))
                .small()
                .color(GLASS_WARN_TEXT),
        )
        .wrap(),
    );
    ui.add_space(sp::XS);
    ui.add(
        egui::Label::new(
            RichText::new(fonts_dir.display().to_string())
                .monospace()
                .small()
                .color(GLASS_TEXT),
        )
        .truncate(),
    );
    ui.add_space(sp::XS);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(sp::S);
        if theme::toned_button(
            ui,
            lang.t("options.language.missing_font_open_folder"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::OpenFontsFolder.into());
        }
        if theme::toned_button(
            ui,
            lang.t("options.language.missing_font_download"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::OpenFontDownloadPage(target_lang).into());
        }
    });
}

fn draw_scale_and_font_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    let effective_ppp = sanitize_scale(args.display.effective_ppp);
    let dpi_scale = sanitize_scale(data.dpi_scale);

    draw_options_section(ui, lang.t("options.scale.section"), None, |ui| {
        let mut next_px = clamp_font_size(state.prefs.font_size_px);
        let font_px_text = format!("{next_px:.0}px");
        let panel_px_text = format!("{:.0}", panel_font_size_px(next_px));
        let font_tip = lang.tf(
            "options.scale.font_size_tip",
            &[("panel_px", &panel_px_text)],
        );
        let mut font_changed = draw_stacked_slider(
            ui,
            &mut next_px,
            SliderSpec {
                label: lang.t("options.scale.font_size"),
                value_text: font_px_text,
                min: MIN_FONT_SIZE_PX,
                max: MAX_FONT_SIZE_PX,
                step: 1.0,
                logarithmic: false,
                enabled: true,
                tooltip: &font_tip,
            },
        );

        ui.add_space(sp::M);
        let font_labels: Vec<(f32, String)> = FONT_SIZE_PRESETS
            .iter()
            .map(|&p| (p, format!("{p:.0}px")))
            .collect();
        let font_items: Vec<(f32, &str, &str)> = font_labels
            .iter()
            .map(|(v, l)| (*v, l.as_str(), ""))
            .collect();
        // Snap the live value onto a preset so the matching segment highlights; a custom
        // (slider) value matches nothing.
        let mut font_pick = FONT_SIZE_PRESETS
            .iter()
            .copied()
            .find(|p| (next_px - p).abs() < 0.25)
            .unwrap_or(f32::NAN);
        if theme::segmented(ui, &mut font_pick, &font_items) {
            next_px = font_pick;
            font_changed = true;
        }
        if font_changed {
            state.set_font_size_px(next_px);
            apply_font_size_to_context(ui.ctx(), state.prefs.font_size_px);
        }

        theme::hairline(ui);
        draw_row_header(
            ui,
            lang.t("options.scale.ui_scale"),
            &format!("{:.0}%", effective_ppp * 100.0),
            true,
        );
        ui.add_space(sp::S);
        let auto_lbl = lang.t("options.scale.auto");
        // "Auto (N%)" must show what Auto *would* resolve to, not the current override.
        let auto_ppp = crate::settings::compute_effective_ppp(
            args.display.width,
            args.display.height,
            dpi_scale,
            None,
        );
        let auto_label = format!("{auto_lbl} ({:.0}%)", auto_ppp * 100.0);
        let scale_items: Vec<(Option<f32>, &str, &str)> = UI_SCALE_PRESETS
            .iter()
            .map(|&(val, label)| {
                (
                    val,
                    if val.is_none() {
                        auto_label.as_str()
                    } else {
                        label
                    },
                    if val.is_none() {
                        lang.t("options.scale.ui_scale_auto_tip")
                    } else {
                        lang.t("options.scale.ui_scale_fixed_tip")
                    },
                )
            })
            .collect();
        let mut scale_pick = match state.prefs.ui_scale_override {
            None => None,
            Some(cur) => UI_SCALE_PRESETS
                .iter()
                .filter_map(|(v, _)| *v)
                .find(|v| (v - cur).abs() < 0.01)
                .map_or(Some(cur), Some),
        };
        if theme::segmented(ui, &mut scale_pick, &scale_items) {
            state.prefs.ui_scale_override = scale_pick;
            args.actions
                .editor_commands
                .push(SettingsCmd::SetUiScale(scale_pick).into());
        }

        theme::hairline(ui);
        draw_panel_opacity_control(ui, state, lang);

        ui.add_space(sp::M);
        let width_str = args.display.width.to_string();
        let height_str = args.display.height.to_string();
        let os_pct = format!("{:.0}", dpi_scale * 100.0);
        let effective_pct = format!("{:.0}", effective_ppp * 100.0);
        let info_text = lang.tf(
            "options.scale.info_summary",
            &[
                ("width", &width_str),
                ("height", &height_str),
                ("os_pct", &os_pct),
                ("effective_pct", &effective_pct),
            ],
        );
        ui.add(egui::Label::new(RichText::new(info_text).small().color(GLASS_MUTED)).wrap());
    });
}

fn draw_panel_opacity_control(ui: &mut egui::Ui, state: &mut EditorUiState, lang: UiLanguage) {
    let mut pct = (crate::settings::clamp_panel_opacity(state.prefs.panel_opacity) * 100.0).round();
    let value_text = format!("{pct:.0}%");
    if draw_stacked_slider(
        ui,
        &mut pct,
        SliderSpec {
            label: lang.t("options.scale.panel_opacity"),
            value_text,
            min: (crate::settings::MIN_PANEL_OPACITY * 100.0).round(),
            max: (crate::settings::MAX_PANEL_OPACITY * 100.0).round(),
            step: 1.0,
            logarithmic: false,
            enabled: true,
            tooltip: lang.t("options.scale.panel_opacity_tip"),
        },
    ) {
        state.set_panel_opacity(pct / 100.0);
    }
}

fn sanitize_scale(val: f32) -> f32 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        1.0
    }
}
