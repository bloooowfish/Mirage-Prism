use egui::{RichText, TextStyle, Vec2};

use mirage_housing::editor::document::PlacedObject;

use super::super::theme::{self, ButtonTone, GLASS_MUTED, GLASS_TEXT, sp, text_style_font};
use super::super::{EditorUiCommand, EditorUiContext, EditorUiState};
use super::stepper::{apply_combo_button_visuals, draw_fixed_label};
use super::vm::build_npc_permit_custom_data_cmd;

pub(super) fn draw_npc_permit_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    npc_list_id: u32,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_header(ui, None, lang.t("inspector.employment_npc"), |_| {});
    ui.add_space(sp::XS + 1.0);

    let Some(cat) = data.catalog else {
        ui.colored_label(GLASS_MUTED, lang.t("inspector.loading_catalog"));
        return;
    };
    let options = cat.employment_npc_options(npc_list_id);
    let Some(resolved) = cat.resolve_permit_variant(npc_list_id, obj.object_data.npc_variant)
    else {
        ui.colored_label(GLASS_MUTED, lang.t("inspector.npc_no_variants"));
        return;
    };

    let mut next_race = resolved.race_id;
    let mut next_gender = resolved.gender;
    let mut changed = false;

    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.6).round().clamp(44.0, 68.0),
        theme::control_h(ui),
    );

    ui.scope(|ui| {
        apply_combo_button_visuals(ui);
        ui.spacing_mut().item_spacing.y = sp::S;

        // Race / Style row
        ui.horizontal(|ui| {
            draw_fixed_label(ui, label_size, lang.t("inspector.npc_race"), GLASS_MUTED);
            if options.len() > 1 {
                let combo_w = (ui.available_width() - sp::S).max(60.0);
                egui::ComboBox::from_id_salt(("mp_npc_race", obj.id.0.get()))
                    .width(combo_w)
                    .truncate()
                    .selected_text(&resolved.race_name)
                    .show_ui(ui, |ui| {
                        for opt in options {
                            if ui
                                .selectable_value(&mut next_race, opt.race_id, &opt.race_name)
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
            } else {
                ui.add(
                    egui::Label::new(RichText::new(&resolved.race_name).color(GLASS_TEXT))
                        .truncate(),
                );
            }
        });

        // Male / Female segmented row ONLY when the active race has both gender slots
        let active_race_opt = options.iter().find(|o| o.race_id == next_race);
        if active_race_opt.is_some_and(|o| o.has_both_genders()) {
            ui.horizontal(|ui| {
                draw_fixed_label(ui, label_size, lang.t("inspector.npc_gender"), GLASS_MUTED);
                let male_lbl = lang.t("inspector.npc_male");
                let female_lbl = lang.t("inspector.npc_female");
                if theme::toned_button(ui, male_lbl, ButtonTone::Secondary, next_gender == 0, true)
                    .clicked()
                    && next_gender != 0
                {
                    next_gender = 0;
                    changed = true;
                }
                if theme::toned_button(
                    ui,
                    female_lbl,
                    ButtonTone::Secondary,
                    next_gender == 1,
                    true,
                )
                .clicked()
                    && next_gender != 1
                {
                    next_gender = 1;
                    changed = true;
                }
            });
        }
    });

    if changed
        && let Some(cmd) =
            build_npc_permit_custom_data_cmd(obj, cat, npc_list_id, next_race, next_gender)
    {
        commands.push(cmd);
    }
}
