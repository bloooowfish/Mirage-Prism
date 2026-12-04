//! First-run "getting around" card: three lines on how to move the camera,
//! pick and move items, and add furniture, with a way into the full controls
//! sheet. Shown until the user closes it once.

use egui::{Pos2, RichText, Vec2};

use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction};
use crate::settings::WheelMode;

use super::command::{EditorUiCommand, SettingsCmd};
use super::floating_hud;
use super::state::EditorUiState;
use super::style::{pill_frame, top_bar_height};
use super::theme::{self, ButtonTone, GLASS_ACCENT, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM, sp};

/// Camera movement keys as the user bound them, e.g. `W A S D`.
pub fn move_keys_label(keybinds: &KeyBindings) -> String {
    [
        ShortcutAction::CameraForward,
        ShortcutAction::CameraLeft,
        ShortcutAction::CameraBackward,
        ShortcutAction::CameraRight,
    ]
    .into_iter()
    .map(|action| keybinds.label(action))
    .filter(|label| !label.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// The card's body lines, filled in with the user's current bindings.
pub fn coach_lines(keybinds: &KeyBindings, lang: UiLanguage) -> [String; 3] {
    let move_keys = move_keys_label(keybinds);
    let camera = if move_keys.is_empty() {
        lang.t("coach.camera_no_keys").to_owned()
    } else {
        lang.tf("coach.camera", &[("keys", &move_keys)])
    };
    let catalog_key = keybinds.label(ShortcutAction::ToggleCatalogDrawer);
    let catalog = if catalog_key.is_empty() {
        lang.t("coach.catalog_no_key").to_owned()
    } else {
        lang.tf("coach.catalog", &[("key", &catalog_key)])
    };
    [camera, lang.t("coach.select").to_owned(), catalog]
}

pub(crate) fn draw_coach_card(
    ctx: &egui::Context,
    viewport_rect: egui::Rect,
    hud: &floating_hud::FloatingHudRects,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let min_top = viewport_rect.top() + top_bar_height(state.prefs.font_size_px).max(46.0) + 10.0;
    let top = [hud.utility_strip, hud.top_left_pill]
        .into_iter()
        .flatten()
        .fold(min_top, |acc, r| acc.max(r.bottom() + 6.0));
    let lines = coach_lines(&state.prefs.keybinds, lang);
    let sheet_key = state.prefs.keybinds.label(ShortcutAction::ShowControls);
    let all_controls = if sheet_key.is_empty() {
        lang.t("coach.all_controls").to_owned()
    } else {
        lang.tf("coach.all_controls_key", &[("key", &sheet_key)])
    };
    let mut dismiss = false;
    let mut open_sheet = false;

    egui::Area::new(egui::Id::new("mp_coach_card"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(viewport_rect.center().x, top))
        .show(ctx, |ui| {
            pill_frame(GLASS_ACCENT).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(
                    RichText::new(lang.t("coach.title"))
                        .strong()
                        .color(GLASS_TEXT),
                );
                ui.add_space(sp::S);
                for line in &lines {
                    ui.add(egui::Label::new(RichText::new(line).color(GLASS_TEXT_DIM)).wrap());
                }
                ui.add_space(sp::M);
                ui.label(
                    RichText::new(lang.t("options.camera.wheel_action"))
                        .small()
                        .color(GLASS_MUTED),
                );
                ui.add_space(sp::XS);
                let mut next_wheel = state.prefs.wheel_mode;
                let wheel_choices = [
                    (
                        WheelMode::FlySpeed,
                        lang.t("options.camera.wheel_fly_speed"),
                        lang.t("options.camera.wheel_fly_speed_tip"),
                    ),
                    (
                        WheelMode::Dolly,
                        lang.t("options.camera.wheel_dolly"),
                        lang.t("options.camera.wheel_dolly_tip"),
                    ),
                ];
                if theme::segmented(ui, &mut next_wheel, &wheel_choices)
                    && next_wheel != state.prefs.wheel_mode
                {
                    state.prefs.wheel_mode = next_wheel;
                    commands.push(SettingsCmd::SetWheelMode(next_wheel).into());
                }
                ui.add_space(sp::M);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(sp::M, 0.0);
                    if theme::toned_button(ui, &all_controls, ButtonTone::Secondary, false, true)
                        .clicked()
                    {
                        open_sheet = true;
                    }
                    if theme::toned_button(
                        ui,
                        lang.t("coach.got_it"),
                        ButtonTone::Primary,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        dismiss = true;
                    }
                });
            });
        });

    if open_sheet {
        state.modals.controls_sheet_open = true;
        dismiss = true;
    }
    if dismiss {
        state.prefs.show_controls_hint = false;
        commands.push(SettingsCmd::DismissControlsHint.into());
    }
}
