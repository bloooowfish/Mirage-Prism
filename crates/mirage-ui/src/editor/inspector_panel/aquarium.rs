use egui::{PopupCloseBehavior, TextStyle, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::AquariumFishCatalogEntry;
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::PlacedObject;

use super::super::icons::IconKind;
use super::super::theme::{
    self, GLASS_MUTED, Thumb, dropdown_box_button_with_lead, frameless_icon_button, sp,
    text_style_font,
};
use super::super::{AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState};
use super::material_slot::{draw_choice_row, paint_choice_lead};
use super::stepper::{apply_combo_button_visuals, draw_fixed_label, draw_recessed_text_edit};
use super::vm::matches_item_id_query;

pub(super) fn draw_aquarium_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    tier: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let tier_str = tier.to_string();
    let aq_title = lang.tf("inspector.aquarium_title", &[("tier", &tier_str)]);
    theme::section_header(ui, None, &aq_title, |_| {});
    ui.add_space(sp::XS + 1.0);

    let mut aq = obj.object_data.aquarium.clone().unwrap_or_default();
    let mut changed = false;
    let catalog = data.catalog;

    if let Some(cat) = catalog {
        ui.scope(|ui| {
            apply_combo_button_visuals(ui);
            ui.spacing_mut().item_spacing.y = sp::S;
            changed |= draw_aquarium_trim_combo(ui, &mut aq.trim_item_id, cat, lang);
            changed |= draw_aquarium_water_combo(ui, &mut aq.water_param, cat, lang);
        });
        ui.add_space(sp::M);
        for slot in 0..4usize {
            changed |= draw_aquarium_fish_slot(
                ui,
                slot,
                tier,
                aq.water_param as u8,
                &mut aq.fish_item_ids[slot],
                state,
                data,
            );
        }
    } else {
        ui.colored_label(GLASS_MUTED, lang.t("inspector.loading_catalog"));
    }

    if changed {
        let mut next_data = obj.object_data.clone();
        let is_empty = aq.trim_item_id == 0
            && aq.water_param == 0
            && aq.fish_item_ids.iter().all(|&id| id == 0);
        next_data.aquarium = (!is_empty).then_some(aq);
        commands.push(
            AppearanceCmd::SetObjectCustomData {
                id: obj.id,
                material_item_key: obj.material_item_key,
                sgb_state: obj.sgb_state,
                object_data: Box::new(next_data),
            }
            .into(),
        );
    }
}

fn draw_aquarium_trim_combo(
    ui: &mut egui::Ui,
    trim_item_id: &mut u32,
    catalog: &HousingCatalog,
    lang: UiLanguage,
) -> bool {
    let default_lbl = lang.t("inspector.aquarium_trim_default");
    let selected_name: &str = if *trim_item_id == 0 {
        default_lbl
    } else {
        catalog
            .aquarium_trims
            .iter()
            .find(|t| t.item_id == *trim_item_id || u32::from(t.trim_id) == *trim_item_id)
            .map(|t| t.name.as_str())
            .unwrap_or_else(|| lang.t("inspector.aquarium_trim_unknown"))
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        theme::control_h(ui),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(
            ui,
            label_size,
            lang.t("inspector.aquarium_trim_label"),
            GLASS_MUTED,
        );
        let combo_w = (ui.available_width() - sp::S).max(60.0);
        egui::ComboBox::from_id_salt("mp_aq_trim")
            .width(combo_w)
            .truncate()
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui.selectable_value(trim_item_id, 0, default_lbl).changed() {
                    changed = true;
                }
                for trim in &catalog.aquarium_trims {
                    if ui
                        .selectable_value(trim_item_id, trim.item_id, &trim.name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_water_combo(
    ui: &mut egui::Ui,
    water_param: &mut u16,
    catalog: &HousingCatalog,
    lang: UiLanguage,
) -> bool {
    let auto_lbl = lang.t("inspector.aquarium_water_auto");
    let selected_name: &str = if *water_param == 0 {
        auto_lbl
    } else {
        catalog
            .aquarium_waters
            .iter()
            .find(|(id, _)| u16::from(*id) == *water_param)
            .map(|(_, name)| name.as_str())
            .unwrap_or_else(|| lang.t("inspector.aquarium_water_unknown"))
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        theme::control_h(ui),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(
            ui,
            label_size,
            lang.t("inspector.aquarium_water_label"),
            GLASS_MUTED,
        );
        let combo_w = (ui.available_width() - sp::S).max(60.0);
        egui::ComboBox::from_id_salt("mp_aq_water")
            .width(combo_w)
            .truncate()
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui.selectable_value(water_param, 0, auto_lbl).changed() {
                    changed = true;
                }
                for (id, name) in &catalog.aquarium_waters {
                    if ui
                        .selectable_value(water_param, u16::from(*id), name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_fish_slot(
    ui: &mut egui::Ui,
    slot: usize,
    tier: u8,
    water_kind: u8,
    fish_item_id: &mut u32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let lang = state.prefs.ui_lang;
    let catalog = data.catalog;
    let empty_lbl = lang.t("inspector.fish_empty");
    let unknown_fish = lang.t("inspector.fish_unknown");
    let current_fish = (*fish_item_id != 0)
        .then(|| {
            catalog.and_then(|c| {
                c.aquarium_fish
                    .iter()
                    .find(|f| f.item_id == *fish_item_id || f.fish_id == *fish_item_id)
            })
        })
        .flatten();
    let display_name = if *fish_item_id == 0 {
        empty_lbl
    } else {
        current_fish.map_or(unknown_fish, |f| f.name.as_str())
    };
    let current_name = lang.tf(
        "inspector.fish_slot_value",
        &[("slot", &(slot + 1).to_string()), ("name", display_name)],
    );

    let btn_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);

    let popup_id = ui.make_persistent_id(("mp_aq_fish", slot));
    let mut changed = false;
    let btn_resp = ui
        .horizontal(|ui| {
            let clear_reserve = if *fish_item_id != 0 {
                btn_h + sp::M
            } else {
                0.0
            };
            let btn_w = (ui.available_width() - clear_reserve).max(48.0);
            let (resp, lead) = dropdown_box_button_with_lead(
                ui,
                &current_name,
                Vec2::new(btn_w, btn_h),
                lang.t("inspector.fish_select_tip"),
                icon_side,
            );
            if let Some(lead) = lead {
                paint_choice_lead(
                    ui.painter(),
                    data,
                    lead,
                    current_fish.map(|f| f.icon_id),
                    *fish_item_id == 0,
                );
            }
            if *fish_item_id != 0
                && frameless_icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(btn_h),
                    GLASS_MUTED,
                    true,
                    lang.t("inspector.fish_clear_slot_tip"),
                )
                .clicked()
            {
                *fish_item_id = 0;
                changed = true;
            }
            resp
        })
        .inner;

    let search = &mut state.inspector.fish_search;
    if btn_resp.clicked() {
        search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &btn_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(236.0);
            draw_recessed_text_edit(ui, search, 226.0, lang.t("inspector.fish_search_hint"));
            ui.add_space(sp::S);
            let Some(cat) = catalog else {
                return;
            };
            let q = fold_text(search);
            let list: Vec<&AquariumFishCatalogEntry> = cat
                .aquarium_fish
                .iter()
                .filter(|f| f.size <= tier.max(1))
                .filter(|f| water_kind == 0 || f.water_kind == water_kind)
                .filter(|f| {
                    matches_item_id_query(
                        &f.name_folded,
                        &f.alias_folded,
                        &f.chosung,
                        f.item_id,
                        &q,
                    )
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
                theme::VScroll::new(("mp_aq_fish_scroll", slot))
                    .max_height(220.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, list.len() + 1, |ui, range| {
                        for idx in range {
                            let (item_id, label, icon) = if idx == 0 {
                                (0, empty_lbl.to_owned(), None)
                            } else {
                                let f = list[idx - 1];
                                (
                                    f.item_id,
                                    format!("{} (S{})", f.name, f.size),
                                    Some(f.icon_id),
                                )
                            };
                            let selected = *fish_item_id == item_id;
                            if draw_choice_row(ui, data, row_h, icon_side, icon, &label, selected) {
                                if *fish_item_id != item_id {
                                    *fish_item_id = item_id;
                                    changed = true;
                                }
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    });
            });
        },
    );
    changed
}
