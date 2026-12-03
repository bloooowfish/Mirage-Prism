use egui::Vec2;

use crate::catalog::types::{FurnitureEntry, SpecialBehavior};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::PlacedObject;

use super::super::theme::{self, ButtonTone, sp};
use super::super::{AppearanceCmd, EditorUiCommand, SelectionCmd};
use super::vm::{binary_switch_button_state, next_binary_switch_state};

fn emit_sgb_state_command(obj: &PlacedObject, next_state: u8, commands: &mut Vec<EditorUiCommand>) {
    commands.push(
        AppearanceCmd::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: next_state,
            object_data: Box::new(obj.object_data.clone()),
        }
        .into(),
    );
}

fn draw_multi_state_switch(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    alt_states: &[u8],
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::XS, sp::XS);
        let default_lbl = lang.t("inspector.switch_default_option");
        if theme::toned_button(
            ui,
            default_lbl,
            ButtonTone::Secondary,
            obj.sgb_state == 0,
            true,
        )
        .clicked()
            && obj.sgb_state != 0
        {
            emit_sgb_state_command(obj, 0, commands);
        }
        for (i, &state_idx) in alt_states.iter().enumerate() {
            let idx_str = (i + 1).to_string();
            let lbl = lang.tf("inspector.switch_state_option", &[("index", &idx_str)]);
            if theme::toned_button(
                ui,
                &lbl,
                ButtonTone::Secondary,
                obj.sgb_state == state_idx,
                true,
            )
            .clicked()
                && obj.sgb_state != state_idx
            {
                emit_sgb_state_command(obj, state_idx, commands);
            }
        }
    });
}

pub(super) fn draw_state_and_effects_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    let special = entry.map(|e| e.special).unwrap_or(SpecialBehavior::None);
    let switch_spec = entry.map(|e| e.sgb_switch).unwrap_or_default();
    let has_switch =
        switch_spec.has_switch() || matches!(special, SpecialBehavior::InteractiveSwitch);
    let has_vfx = entry.is_some_and(|e| e.has_vfx) || obj.vfx_disabled;
    let title = match (has_switch, has_vfx) {
        (true, true) => lang.t("inspector.state_and_effects"),
        (true, false) => lang.t("inspector.interactive_switch"),
        (false, true) => lang.t("inspector.effects"),
        (false, false) => return,
    };
    theme::section_header(ui, None, title, |_| {});
    ui.add_space(sp::XS + 1.0);
    ui.add_enabled_ui(!is_locked, |ui| {
        if has_switch {
            if switch_spec.alt_count >= 2 {
                draw_multi_state_switch(ui, obj, switch_spec.alt_slice(), lang, commands);
            } else {
                let (label_key, active) =
                    binary_switch_button_state(obj.sgb_state, switch_spec, special);
                let label = lang.t(label_key);
                let tip = lang.t("inspector.switch_toggle_tip");
                if theme::toned_button(ui, label, ButtonTone::Secondary, active, true)
                    .on_hover_text(tip)
                    .clicked()
                {
                    let next_state = next_binary_switch_state(obj.sgb_state, switch_spec);
                    emit_sgb_state_command(obj, next_state, commands);
                }
            }
            if has_vfx {
                ui.add_space(sp::XS + 1.0);
            }
        }
        if has_vfx {
            let mut vfx_enabled = !obj.vfx_disabled;
            if ui
                .checkbox(&mut vfx_enabled, lang.t("inspector.show_effects"))
                .changed()
            {
                commands.push(
                    SelectionCmd::SetObjectsVfxDisabled {
                        ids: vec![obj.id],
                        vfx_disabled: !vfx_enabled,
                    }
                    .into(),
                );
            }
        }
    });
}
