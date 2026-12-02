use std::path::{Path, PathBuf};

use egui::{FontId, RichText, TextStyle, Vec2};

use mirage_housing::ffxiv_cfg::{
    DetectedFfxivCfg, FfxivCfgEdition, FfxivCfgFieldChange, FfxivCfgNotice, FfxivCfgNoticeKind,
};

use crate::i18n::UiLanguage;
use crate::ui::UiActions;

use super::theme::{self, ButtonTone, GLASS_ACCENT, GLASS_AMBER, GLASS_MUTED, GLASS_TEXT, sp};
use super::{EditorUiCommand, EditorUiState, FfxivCfgImportUiState};

pub fn draw_ffxiv_cfg_import_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("options.ffxiv_cfg.section"), |_| {});
        ui.add_space(sp::S);
        ui.add(
            egui::Label::new(
                RichText::new(lang.t("options.ffxiv_cfg.description"))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );
        ui.add_space(sp::M);

        let active_source = state
            .ffxiv_cfg_import
            .as_ref()
            .map(|preview| (preview.plan.path.as_path(), preview.plan.edition));
        draw_source_selector(ui, &state.detected_ffxiv_cfgs, active_source, actions, lang);

        if let Some(import_state) = state.ffxiv_cfg_import.as_mut() {
            ui.add_space(sp::M);
            draw_import_preview_card(ui, import_state, actions, lang);
        }
    });
    ui.add_space(sp::M);
}

fn measure_browse_btn_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = ui
        .style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(14.0));
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, GLASS_TEXT)
        .size()
        .x;
    (text_w + sp::L * 2.0).ceil().max(theme::control_h(ui))
}

fn format_detected_label(
    item: &DetectedFfxivCfg,
    detected: &[DetectedFfxivCfg],
    lang: UiLanguage,
) -> String {
    let base = item.edition.label(lang);
    let same_edition_count = detected
        .iter()
        .filter(|d| d.edition == item.edition)
        .count();
    if same_edition_count <= 1 {
        return base.to_owned();
    }
    let lower = item.path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("onedrive")
        && detected
            .iter()
            .filter(|d| {
                d.edition == item.edition
                    && d.path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains("onedrive")
            })
            .count()
            == 1
    {
        return format!("{base} (OneDrive)");
    }
    let rank = detected
        .iter()
        .filter(|d| d.edition == item.edition)
        .position(|d| d.path == item.path)
        .map_or(1, |idx| idx + 1);
    format!("{base} (#{rank})")
}

fn draw_detected_combo(
    ui: &mut egui::Ui,
    combo_w: f32,
    detected: &[DetectedFfxivCfg],
    active_source: Option<(&Path, FfxivCfgEdition)>,
    selected_path: &mut Option<PathBuf>,
    lang: UiLanguage,
) {
    let selected_text = match active_source {
        Some((path, edition)) => detected
            .iter()
            .find(|item| item.path.as_path() == path)
            .map_or_else(
                || edition.label(lang).to_owned(),
                |item| format_detected_label(item, detected, lang),
            ),
        None => lang.t("options.ffxiv_cfg.select_placeholder").to_owned(),
    };
    let active_path = active_source.map(|(p, _)| p);
    egui::ComboBox::from_id_salt("mp_opt_ffxiv_cfg_source")
        .width(combo_w)
        .truncate()
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            for item in detected {
                let is_active = active_path == Some(item.path.as_path());
                let label = format_detected_label(item, detected, lang);
                let resp = ui
                    .selectable_label(is_active, label)
                    .on_hover_text(item.path.to_string_lossy().as_ref());
                if resp.clicked() {
                    *selected_path = Some(item.path.clone());
                }
            }
        });
}

fn draw_source_selector(
    ui: &mut egui::Ui,
    detected: &[DetectedFfxivCfg],
    active_source: Option<(&Path, FfxivCfgEdition)>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let mut selected: Option<PathBuf> = None;
    let mut browse = false;
    let browse_label = lang.t("options.ffxiv_cfg.browse");

    if detected.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
            ui.label(
                RichText::new(lang.t("options.ffxiv_cfg.not_found"))
                    .small()
                    .color(GLASS_MUTED),
            );
            if theme::toned_button(ui, browse_label, ButtonTone::Secondary, false, true).clicked() {
                browse = true;
            }
        });
    } else {
        let avail_w = ui.available_width().max(150.0);
        let browse_w = measure_browse_btn_width(ui, browse_label);
        if avail_w >= 150.0 + browse_w + sp::M {
            let combo_w = (avail_w - browse_w - sp::M).clamp(150.0, 320.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::M;
                draw_detected_combo(ui, combo_w, detected, active_source, &mut selected, lang);
                if theme::toned_button(ui, browse_label, ButtonTone::Secondary, false, true)
                    .clicked()
                {
                    browse = true;
                }
            });
        } else {
            let combo_w = avail_w.clamp(150.0, 320.0);
            draw_detected_combo(ui, combo_w, detected, active_source, &mut selected, lang);
            ui.add_space(sp::S);
            if theme::toned_button(ui, browse_label, ButtonTone::Secondary, false, true).clicked() {
                browse = true;
            }
        }
    }

    if let Some(path) = selected {
        actions
            .editor_commands
            .push(EditorUiCommand::PreviewFfxivCfgPath(path));
    }
    if browse {
        actions
            .editor_commands
            .push(EditorUiCommand::PickFfxivCfgFile);
    }
}

fn draw_import_preview_card(
    ui: &mut egui::Ui,
    import_state: &mut FfxivCfgImportUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    theme::banner_frame(GLASS_ACCENT.gamma_multiply(0.32)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let plan = &import_state.plan;
        let path_text = plan.path.to_string_lossy();
        ui.label(
            RichText::new(format!("{} · {path_text}", plan.edition.label(lang)))
                .small()
                .strong()
                .color(GLASS_TEXT),
        );
        ui.add_space(sp::S);
        ui.checkbox(
            &mut import_state.include_display,
            lang.t("options.ffxiv_cfg.include_display"),
        );
        ui.add_space(sp::S);

        draw_change_rows(
            ui,
            &plan.display_changes,
            &plan.graphics_changes,
            import_state.include_display,
            plan.unchanged_count,
            lang,
        );
        draw_notice_rows(ui, &plan.notices, lang);

        ui.add_space(sp::M);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
            if theme::toned_button(
                ui,
                lang.t("options.ffxiv_cfg.apply"),
                ButtonTone::Primary,
                false,
                true,
            )
            .clicked()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::ApplyFfxivCfgImport {
                        include_display: import_state.include_display,
                    });
            }
            if theme::toned_button(
                ui,
                lang.t("options.ffxiv_cfg.cancel"),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::CancelFfxivCfgImport);
            }
        });
    });
}

fn draw_change_rows(
    ui: &mut egui::Ui,
    display_changes: &[FfxivCfgFieldChange],
    graphics_changes: &[FfxivCfgFieldChange],
    include_display: bool,
    unchanged_count: usize,
    lang: UiLanguage,
) {
    let mut visible = Vec::new();
    if include_display {
        visible.extend(display_changes.iter());
    }
    visible.extend(graphics_changes.iter());

    if visible.is_empty() {
        ui.label(
            RichText::new(lang.t("options.ffxiv_cfg.no_changes"))
                .small()
                .color(GLASS_MUTED),
        );
    } else {
        for change in visible {
            draw_single_change(ui, change, lang);
        }
    }

    if unchanged_count > 0 {
        let count_str = unchanged_count.to_string();
        let note = lang.tf(
            "options.ffxiv_cfg.unchanged_count",
            &[("count", count_str.as_str())],
        );
        ui.add_space(sp::XS);
        ui.label(RichText::new(note).small().color(GLASS_MUTED));
    }
}

fn draw_single_change(ui: &mut egui::Ui, change: &FfxivCfgFieldChange, lang: UiLanguage) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::S, sp::XS);
        ui.label(
            RichText::new(format!(
                "{}: {} → {}",
                change.label, change.before, change.after
            ))
            .small()
            .color(GLASS_TEXT),
        );
        if change.approximate {
            ui.label(
                RichText::new(lang.t("options.ffxiv_cfg.approx_badge"))
                    .small()
                    .strong()
                    .color(GLASS_AMBER),
            );
        }
    });
}

fn draw_notice_rows(ui: &mut egui::Ui, notices: &[FfxivCfgNotice], lang: UiLanguage) {
    if notices.is_empty() {
        return;
    }
    ui.add_space(sp::S);
    ui.label(
        RichText::new(lang.t("options.ffxiv_cfg.notices_heading"))
            .small()
            .strong()
            .color(GLASS_MUTED),
    );
    for notice in notices {
        let color = match notice.kind {
            FfxivCfgNoticeKind::Approximate => GLASS_AMBER,
            FfxivCfgNoticeKind::Unsupported => GLASS_MUTED,
        };
        ui.add(
            egui::Label::new(
                RichText::new(format!("• {}", notice.message))
                    .small()
                    .color(color),
            )
            .wrap(),
        );
    }
}
