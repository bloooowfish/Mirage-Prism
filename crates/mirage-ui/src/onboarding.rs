use std::path::{Path, PathBuf};

use egui::{Align, FontId, Frame, Layout, Margin, RichText};

use crate::editor::theme::{
    self, ButtonTone, GLASS_DANGER_TEXT, GLASS_HUD_BG, GLASS_MUTED, GLASS_OK, GLASS_TEXT, sp,
};
use crate::game_path::{
    self, GameDirError, GameDirInfo, discover_installed_game_dirs, format_languages_summary,
    inspect_game_dir, inspect_language_client_dir, paths_same,
};
use crate::i18n::UiLanguage;
use crate::settings::{AppSettings, GraphicsPreset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingAction {
    BrowseGameDir,
    AddExtraDir,
    Start,
    Exit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnboardingOutcome {
    pub action: Option<OnboardingAction>,
}

impl OnboardingOutcome {
    pub fn request(&mut self, action: OnboardingAction) {
        self.action = Some(action);
    }

    pub fn take(&mut self) -> Option<OnboardingAction> {
        self.action.take()
    }
}

#[derive(Clone, Debug)]
pub struct OnboardingState {
    pub ui_lang: UiLanguage,
    pub path_text: String,
    pub detected: Vec<GameDirInfo>,
    pub validation: Result<GameDirInfo, GameDirError>,
    pub extra_dirs: Vec<GameDirInfo>,
    pub preset: GraphicsPreset,
}

impl OnboardingState {
    pub fn from_settings(settings: &AppSettings) -> Self {
        let detected = discover_installed_game_dirs();
        let initial_path = settings
            .game_dir
            .clone()
            .or_else(|| detected.first().map(|d| d.game_dir.clone()))
            .unwrap_or_default();
        let path_text = initial_path.to_string_lossy().into_owned();
        let validation = inspect_game_dir(Path::new(&path_text));
        let extra_dirs = settings
            .extra_game_dirs
            .iter()
            .filter_map(|p| inspect_language_client_dir(p).ok())
            .filter(|info| !info.languages.is_empty())
            .collect();
        Self {
            ui_lang: settings.resolved_ui_language(),
            path_text,
            detected,
            validation,
            extra_dirs,
            preset: GraphicsPreset::detect_settings(&settings.graphics)
                .unwrap_or(GraphicsPreset::Maximum),
        }
    }

    pub fn can_start(&self) -> bool {
        self.validation.is_ok()
    }

    pub fn initial_browse_dir(&self) -> Option<PathBuf> {
        let initial = PathBuf::from(self.path_text.trim());
        initial.is_dir().then_some(initial)
    }

    pub fn browse_game_dir_title(&self) -> &'static str {
        self.ui_lang.t("onboarding.browse_game_dir_title")
    }

    pub fn browse_extra_dir_title(&self) -> &'static str {
        self.ui_lang.t("onboarding.browse_extra_dir_title")
    }

    pub fn set_path_text(&mut self, path_text: String) {
        self.path_text = path_text;
        self.revalidate();
    }

    pub fn apply_picked_game_dir(&mut self, picked: &Path) {
        self.path_text = game_path::normalize_game_dir(picked)
            .to_string_lossy()
            .into_owned();
        self.revalidate();
    }

    pub fn revalidate(&mut self) {
        let primary = Path::new(self.path_text.trim());
        self.validation = inspect_game_dir(primary);
        self.extra_dirs
            .retain(|info| !paths_same(&info.game_dir, primary));
    }

    pub fn add_extra_dir(&mut self, info: GameDirInfo) {
        let primary = Path::new(self.path_text.trim());
        if info.languages.is_empty()
            || paths_same(&info.game_dir, primary)
            || self
                .extra_dirs
                .iter()
                .any(|e| paths_same(&e.game_dir, &info.game_dir))
        {
            return;
        }
        self.extra_dirs.push(info);
    }

    pub fn try_add_extra_dir(&mut self, picked: &Path) -> bool {
        let Ok(info) = inspect_language_client_dir(picked) else {
            return false;
        };
        let prev_len = self.extra_dirs.len();
        self.add_extra_dir(info);
        self.extra_dirs.len() > prev_len
    }

    pub fn remove_extra_dir(&mut self, idx: usize) {
        if idx < self.extra_dirs.len() {
            self.extra_dirs.remove(idx);
        }
    }

    pub fn apply_to_settings(&self, settings: &mut AppSettings) -> Option<PathBuf> {
        let valid = self.validation.as_ref().ok()?;
        settings.interface.ui_language = Some(self.ui_lang);
        settings.game_dir = Some(valid.game_dir.clone());
        settings.extra_game_dirs = self
            .extra_dirs
            .iter()
            .map(|info| info.game_dir.clone())
            .collect();
        settings.onboarding_completed = true;
        self.preset.apply_to_settings(&mut settings.graphics);
        Some(valid.game_dir.clone())
    }
}

pub fn draw_onboarding_ui(ctx: &egui::Context, state: &mut OnboardingState) -> OnboardingOutcome {
    let mut outcome = OnboardingOutcome::default();
    let lang = state.ui_lang;
    let panel_frame = Frame::NONE
        .fill(GLASS_HUD_BG)
        .inner_margin(Margin::same(22));
    egui::CentralPanel::default()
        .frame(panel_frame)
        .show(ctx, |ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            theme::VScroll::new("mp_onboarding_scroll")
                .max_height((ui.available_height() - 48.0).max(160.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    draw_header(ui, lang);
                    draw_language_section(ui, state);
                    ui.add_space(sp::M);
                    draw_path_section(ui, state, &mut outcome);
                    ui.add_space(sp::M);
                    draw_preset_section(ui, state);
                });

            ui.add_space(sp::M);
            theme::hairline(ui);
            draw_footer(ui, state, &mut outcome);
        });
    outcome
}

fn draw_header(ui: &mut egui::Ui, lang: UiLanguage) {
    ui.label(
        RichText::new(lang.t("onboarding.title"))
            .font(FontId::proportional(20.0))
            .strong()
            .color(GLASS_TEXT),
    );
    ui.add_space(sp::XS);
    ui.add(
        egui::Label::new(
            RichText::new(lang.t("onboarding.subtitle"))
                .small()
                .color(GLASS_MUTED),
        )
        .wrap(),
    );
    ui.add_space(sp::L);
}

fn draw_footer(ui: &mut egui::Ui, state: &OnboardingState, outcome: &mut OnboardingOutcome) {
    let lang = state.ui_lang;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = sp::M;
        let can_start = state.can_start();
        if theme::toned_button(
            ui,
            lang.t("onboarding.start"),
            ButtonTone::Primary,
            false,
            can_start,
        )
        .clicked()
        {
            outcome.request(OnboardingAction::Start);
        }
        if theme::toned_button(
            ui,
            lang.t("onboarding.exit"),
            ButtonTone::Ghost,
            false,
            true,
        )
        .clicked()
        {
            outcome.request(OnboardingAction::Exit);
        }
    });
}

fn draw_language_section(ui: &mut egui::Ui, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("onboarding.section_language"), |_| {});
        ui.add_space(sp::S);
        let langs = UiLanguage::available_languages();
        if langs.len() <= 5 {
            let choices: Vec<(UiLanguage, &str, &str)> = langs
                .into_iter()
                .map(|candidate| (candidate, candidate.display_label(), ""))
                .collect();
            theme::segmented(ui, &mut state.ui_lang, &choices);
        } else {
            let combo_w = ui.available_width().clamp(200.0, 320.0);
            egui::ComboBox::from_id_salt("mp_onboard_ui_lang")
                .width(combo_w)
                .selected_text(state.ui_lang.display_label())
                .show_ui(ui, |ui| {
                    for candidate in langs {
                        ui.selectable_value(
                            &mut state.ui_lang,
                            candidate,
                            candidate.display_label(),
                        );
                    }
                });
        }
    });
}

fn draw_path_section(
    ui: &mut egui::Ui,
    state: &mut OnboardingState,
    outcome: &mut OnboardingOutcome,
) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("onboarding.section_game_path"), |_| {});
        ui.add_space(sp::S);

        draw_detected_clients(ui, state, lang);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            let btn_lbl = lang.t("onboarding.browse");
            let btn_w = 112.0;
            let edit_w = (ui.available_width() - btn_w - sp::S).max(120.0);
            let resp = ui
                .scope(|ui| {
                    theme::apply_recessed_input_visuals(ui);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.path_text)
                            .desired_width(edit_w)
                            .hint_text(r"C:\Program Files (x86)\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game"),
                    )
                })
                .inner;
            if resp.changed() {
                state.revalidate();
            }
            if theme::toned_button(ui, btn_lbl, ButtonTone::Secondary, false, true).clicked() {
                outcome.request(OnboardingAction::BrowseGameDir);
            }
        });
        ui.add_space(sp::S);

        draw_validation_status(ui, &state.validation, lang);

        ui.add_space(sp::S);
        draw_extra_paths_section(ui, state, lang, outcome);

        ui.add_space(sp::S);
        let baseline_note = lang.t("onboarding.placeholder_note");
        ui.add(
            egui::Label::new(RichText::new(baseline_note).small().color(GLASS_MUTED)).wrap(),
        );
    });
}

fn draw_detected_clients(ui: &mut egui::Ui, state: &mut OnboardingState, lang: UiLanguage) {
    if state.detected.is_empty() {
        return;
    }
    ui.label(
        RichText::new(lang.t("onboarding.detected_clients"))
            .small()
            .color(GLASS_MUTED),
    );
    ui.add_space(sp::XS);
    let mut selected_path = None;
    for info in &state.detected {
        let path_str = info.game_dir.to_string_lossy().into_owned();
        let selected = Path::new(state.path_text.trim()) == info.game_dir.as_path();
        let ver = info.version.as_deref().unwrap_or("7.x");
        let langs = format_languages_summary(&info.languages);
        let label = format!("{path_str}  ({ver} · {langs})");
        if ui.selectable_label(selected, label).clicked() {
            selected_path = Some(path_str);
        }
    }
    if let Some(path_str) = selected_path {
        state.set_path_text(path_str);
    }
    ui.add_space(sp::S);
}

fn draw_validation_status(
    ui: &mut egui::Ui,
    validation: &Result<GameDirInfo, GameDirError>,
    lang: UiLanguage,
) {
    match validation {
        Ok(info) => {
            let ver = info.version.as_deref().unwrap_or("7.x");
            let langs = format_languages_summary(&info.languages);
            let msg = lang.tf(
                "onboarding.path_verified",
                &[("version", ver), ("langs", &langs)],
            );
            ui.add(egui::Label::new(RichText::new(msg).small().color(GLASS_OK)).wrap());
        }
        Err(GameDirError::MissingDirectory) => {
            ui.add(
                egui::Label::new(
                    RichText::new(lang.t("onboarding.error_missing_dir"))
                        .small()
                        .color(GLASS_DANGER_TEXT),
                )
                .wrap(),
            );
        }
        Err(GameDirError::MissingSqPack) => {
            ui.add(
                egui::Label::new(
                    RichText::new(lang.t("onboarding.error_missing_sqpack"))
                        .small()
                        .color(GLASS_DANGER_TEXT),
                )
                .wrap(),
            );
        }
        Err(GameDirError::PreDawntrail { version }) => {
            let ver_str = version.as_deref().unwrap_or("unknown");
            let msg = lang.tf("onboarding.error_pre_dawntrail", &[("version", ver_str)]);
            ui.add(egui::Label::new(RichText::new(msg).small().color(GLASS_DANGER_TEXT)).wrap());
        }
    }
}

fn draw_extra_paths_section(
    ui: &mut egui::Ui,
    state: &mut OnboardingState,
    lang: UiLanguage,
    outcome: &mut OnboardingOutcome,
) {
    theme::hairline(ui);
    ui.add_space(sp::S);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(lang.t("onboarding.extra_clients_title"))
                .small()
                .color(GLASS_TEXT),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toned_button(
                ui,
                lang.t("onboarding.extra_clients_add"),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                outcome.request(OnboardingAction::AddExtraDir);
            }
        });
    });

    let primary_trimmed = state.path_text.trim().to_owned();
    let mut quick_add = None;
    for info in &state.detected {
        let already = paths_same(&info.game_dir, Path::new(&primary_trimmed))
            || state
                .extra_dirs
                .iter()
                .any(|e| paths_same(&e.game_dir, &info.game_dir));
        if already || info.languages.is_empty() {
            continue;
        }
        ui.add_space(sp::XS);
        let langs = format_languages_summary(&info.languages);
        let btn_text = format!("+ {}  ({langs})", info.game_dir.display());
        if ui.selectable_label(false, btn_text).clicked() {
            quick_add = Some(info.clone());
        }
    }
    if let Some(info) = quick_add {
        state.add_extra_dir(info);
    }

    let mut remove_idx = None;
    for (idx, info) in state.extra_dirs.iter().enumerate() {
        ui.add_space(sp::XS);
        let langs = format_languages_summary(&info.languages);
        let label = format!("[{langs}] {}", info.game_dir.display());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            ui.add(egui::Label::new(RichText::new(label).small().color(GLASS_TEXT)).truncate());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::toned_button(
                    ui,
                    lang.t("onboarding.extra_clients_remove"),
                    ButtonTone::Ghost,
                    false,
                    true,
                )
                .clicked()
                {
                    remove_idx = Some(idx);
                }
            });
        });
    }
    if let Some(idx) = remove_idx {
        state.remove_extra_dir(idx);
    }
}

fn draw_preset_section(ui: &mut egui::Ui, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.t("onboarding.section_graphics_presets"),
            |_| {},
        );
        ui.add_space(sp::S);
        let combo_w = ui.available_width().clamp(200.0, 320.0);
        egui::ComboBox::from_id_salt("mp_onboard_graphics_preset")
            .width(combo_w)
            .selected_text(state.preset.label(lang))
            .show_ui(ui, |ui| {
                for preset in GraphicsPreset::ALL {
                    ui.selectable_value(&mut state.preset, preset, preset.label(lang));
                }
            });
        ui.add_space(sp::XS);
        ui.add(
            egui::Label::new(
                RichText::new(state.preset.description(lang))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );
    });
}
