use egui::{RichText, Vec2};

use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction, ShortcutGroup};
use crate::scene::camera::{
    Camera, HFOV_MAX_DEG, HFOV_MIN_DEG, MOVE_SPEED_MAX, MOVE_SPEED_MIN, MOVE_SPEED_STEP,
};
use crate::settings::{MAX_LOOK_SENSITIVITY, MIN_LOOK_SENSITIVITY, WheelMode};
use crate::ui::UiActions;

use super::super::theme::{self, ButtonTone, GLASS_MUTED, GLASS_TEXT_DIM, sp};
use super::super::{EditorUiState, SettingsCmd};
use super::keycap_layout::draw_keybind_row;
use super::{OptionsModalArgs, SliderSpec, draw_options_section, draw_stacked_slider};

const FOV_PRESETS: [(f32, &str); 5] = [
    (60.0, "60°"),
    (75.0, "75°"),
    (90.0, "90°"),
    (105.0, "105°"),
    (120.0, "120°"),
];

pub(super) fn draw_camera_controls_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_camera_settings_card(ui, state, args, lang);
    draw_keybind_editor_card(ui, state, args.actions, lang);
}

fn draw_camera_settings_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.t("options.camera.section"), None, |ui| {
        let move_speed_text = format!("{:.1}", args.camera.move_speed);
        draw_stacked_slider(
            ui,
            &mut args.camera.move_speed,
            SliderSpec {
                label: lang.t("options.camera.move_speed"),
                value_text: move_speed_text,
                min: MOVE_SPEED_MIN,
                max: MOVE_SPEED_MAX,
                step: f64::from(MOVE_SPEED_STEP),
                logarithmic: true,
                enabled: true,
                tooltip: lang.t("options.camera.move_speed_tip"),
            },
        );

        ui.add_space(sp::L);
        ui.label(
            RichText::new(lang.t("options.camera.wheel_action"))
                .small()
                .color(GLASS_MUTED),
        );
        ui.add_space(sp::S);
        let mut next_wheel = *args.wheel_mode;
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
        if theme::segmented(ui, &mut next_wheel, &wheel_choices) && next_wheel != *args.wheel_mode {
            *args.wheel_mode = next_wheel;
            state.prefs.wheel_mode = next_wheel;
            args.actions
                .editor_commands
                .push(SettingsCmd::SetWheelMode(next_wheel).into());
        }
        ui.add_space(sp::S);
        ui.add(
            egui::Label::new(
                RichText::new(lang.t("options.camera.alt_wheel_note"))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );

        theme::hairline(ui);
        draw_look_feel_controls(ui, state, lang);

        theme::hairline(ui);
        draw_camera_fov_controls(ui, args.camera, !args.locks.camera, lang);
    });
}

/// Mouse-look speed and vertical inversion. Edits land in `state.prefs.look`;
/// the window loop persists them with the other preferences.
fn draw_look_feel_controls(ui: &mut egui::Ui, state: &mut EditorUiState, lang: UiLanguage) {
    let look = &mut state.prefs.look;
    let value_text = format!("×{:.2}", look.sensitivity);
    draw_stacked_slider(
        ui,
        &mut look.sensitivity,
        SliderSpec {
            label: lang.t("options.camera.look_sensitivity"),
            value_text,
            min: MIN_LOOK_SENSITIVITY,
            max: MAX_LOOK_SENSITIVITY,
            step: 0.05,
            logarithmic: false,
            enabled: true,
            tooltip: lang.t("options.camera.look_sensitivity_tip"),
        },
    );
    ui.add_space(sp::M);
    ui.checkbox(&mut look.invert_y, lang.t("options.camera.invert_look_y"))
        .on_hover_text(lang.t("options.camera.invert_look_y_tip"));
}

fn draw_camera_fov_controls(
    ui: &mut egui::Ui,
    camera: &mut Camera,
    fov_enabled: bool,
    lang: UiLanguage,
) {
    let mut hfov_deg = camera.hfov_deg();
    let retail_default_fov = camera.is_retail_default_fov();
    let vfov_deg = format!("{:.2}", camera.fov_y_deg());
    let vfov_rad = format!("{:.4}", camera.fov_y_rad);
    let fov_tip = lang.tf(
        "options.camera.fov_tip",
        &[("vfov_deg", &vfov_deg), ("vfov_rad", &vfov_rad)],
    );
    let hfov_text = format!("{hfov_deg:.1}°");
    if draw_stacked_slider(
        ui,
        &mut hfov_deg,
        SliderSpec {
            label: lang.t("options.camera.hfov_label"),
            value_text: hfov_text,
            min: HFOV_MIN_DEG,
            max: HFOV_MAX_DEG,
            step: 0.5,
            logarithmic: false,
            enabled: fov_enabled,
            tooltip: &fov_tip,
        },
    ) {
        camera.set_hfov_deg(hfov_deg);
    }

    ui.add_space(sp::M);
    let retail_tip = lang.t("options.camera.retail_fov_tip");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
        let ffxiv_resp = theme::toned_button(
            ui,
            "FFXIV",
            ButtonTone::Secondary,
            retail_default_fov,
            fov_enabled,
        );
        let ffxiv_resp = if fov_enabled {
            ffxiv_resp.on_hover_text(retail_tip)
        } else {
            ffxiv_resp.on_disabled_hover_text(retail_tip)
        };
        if ffxiv_resp.clicked() {
            camera.reset_retail_fov();
        }
        for (val, label) in FOV_PRESETS {
            let selected = !retail_default_fov && (camera.hfov_deg() - val).abs() < 0.25;
            if theme::toned_button(ui, label, ButtonTone::Secondary, selected, fov_enabled)
                .clicked()
            {
                camera.set_hfov_deg(val);
            }
        }
    });
}

fn draw_keybind_editor_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let any_modified = state.prefs.keybinds != KeyBindings::default();
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("options.keybinds.section"), |ui| {
            let reset_all_lbl = lang.t("options.keybinds.reset_all");
            if theme::toned_button(ui, reset_all_lbl, ButtonTone::Ghost, false, any_modified)
                .clicked()
            {
                state.prefs.capturing_keybind = None;
                actions
                    .editor_commands
                    .push(SettingsCmd::ResetAllKeyBindings.into());
            }
        });
        ui.add_space(sp::S);

        let help = if state.prefs.capturing_keybind.is_some() {
            lang.t("options.keybinds.help_capturing")
        } else {
            lang.t("options.keybinds.help_idle")
        };
        ui.add(egui::Label::new(RichText::new(help).small().color(GLASS_MUTED)).wrap());

        for (group_idx, group) in ShortcutGroup::ALL.into_iter().enumerate() {
            if group_idx > 0 {
                ui.add_space(sp::M);
            }
            theme::hairline(ui);
            ui.label(
                RichText::new(group.label(lang))
                    .small()
                    .strong()
                    .color(GLASS_TEXT_DIM),
            );
            ui.add_space(sp::XS);
            let group_actions = ShortcutAction::ALL
                .into_iter()
                .filter(|action| action.group() == group);
            for (idx, action) in group_actions.enumerate() {
                draw_keybind_row(ui, idx, action, state, actions, lang);
            }
        }

        ui.add_space(sp::M);
        theme::hairline(ui);
        let mouse_note = lang.t("options.keybinds.fixed_mouse_note");
        ui.add(egui::Label::new(RichText::new(mouse_note).small().color(GLASS_MUTED)).wrap());
    });
}
