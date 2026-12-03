use egui::{TextStyle, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::AquariumFishCatalogEntry;
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::PlacedObject;

use super::super::icons::IconKind;
use super::super::picker_flyout::{
    FlyoutAnchor, FlyoutSpec, PickerListRow, draw_flyout_search_box, draw_picker_list_row,
    show_picker_flyout,
};
use super::super::theme::{
    self, GLASS_MUTED, Thumb, dropdown_box_button_with_lead, frameless_icon_button, sp,
    text_style_font,
};
use super::super::{AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState};
use super::material_slot::paint_choice_lead;
use super::stepper::{apply_combo_button_visuals, draw_fixed_label};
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
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));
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

    let mut just_opened = false;
    if btn_resp.clicked() {
        if !was_open {
            state.inspector.fish_search.clear();
        }
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        just_opened = !was_open;
    }

    let flyout_spec = FlyoutSpec {
        popup_id,
        title: lang.t("inspector.fish_select_tip"),
        anchor: FlyoutAnchor::InspectorLeft,
        inner_width: 252.0,
        font_size_px: state.prefs.font_size_px,
        lang,
        just_opened,
    };
    show_picker_flyout(ui, &btn_resp, &flyout_spec, |ui, scroll_max_h| {
        let content_spec = FishFlyoutSpec {
            slot,
            tier,
            water_kind,
            empty_lbl,
            row_h,
            icon_side,
            scroll_max_h,
            lang,
        };
        changed |= draw_aquarium_fish_flyout_contents(ui, &content_spec, fish_item_id, state, data);
    });
    changed
}

struct FishFlyoutSpec<'a> {
    slot: usize,
    tier: u8,
    water_kind: u8,
    empty_lbl: &'a str,
    row_h: f32,
    icon_side: f32,
    scroll_max_h: f32,
    lang: UiLanguage,
}

fn draw_aquarium_fish_flyout_contents(
    ui: &mut egui::Ui,
    spec: &FishFlyoutSpec<'_>,
    fish_item_id: &mut u32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let mut changed = false;
    let search = &mut state.inspector.fish_search;
    draw_flyout_search_box(
        ui,
        search,
        spec.lang.t("inspector.fish_search_hint"),
        spec.lang.t("dye.clear_search"),
    );
    if theme::icon_text_full_width_button(
        ui,
        *fish_item_id == 0,
        IconKind::NoDye,
        spec.empty_lbl,
        theme::GLASS_MUTED,
        spec.empty_lbl,
    )
    .clicked()
        && *fish_item_id != 0
    {
        *fish_item_id = 0;
        changed = true;
    }
    theme::hairline(ui);
    let Some(cat) = data.catalog else {
        return changed;
    };
    let q = fold_text(search);
    let list: Vec<&AquariumFishCatalogEntry> = cat
        .aquarium_fish
        .iter()
        .filter(|f| f.size <= spec.tier.max(1))
        .filter(|f| spec.water_kind == 0 || f.water_kind == spec.water_kind)
        .filter(|f| {
            matches_item_id_query(&f.name_folded, &f.alias_folded, &f.chosung, f.item_id, &q)
        })
        .collect();

    if list.is_empty() && !q.is_empty() {
        ui.colored_label(theme::GLASS_MUTED, spec.lang.t("common.no_search_results"));
        return changed;
    }

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
        theme::VScroll::new(("mp_aq_fish_scroll", spec.slot))
            .max_height(spec.scroll_max_h)
            .auto_shrink([false, true])
            .show_rows(ui, spec.row_h, list.len(), |ui, range| {
                ui.set_min_width(ui.available_width());
                for fish in &list[range] {
                    let label = format!("{} (S{})", fish.name, fish.size);
                    let is_selected =
                        *fish_item_id == fish.item_id || *fish_item_id == fish.fish_id;
                    if draw_picker_list_row(
                        ui,
                        data,
                        PickerListRow {
                            row_h: spec.row_h,
                            icon_side: spec.icon_side,
                            icon_id: fish.icon_id,
                            label: &label,
                            tooltip: &label,
                            selected: is_selected,
                        },
                    ) && !is_selected
                    {
                        *fish_item_id = fish.item_id;
                        changed = true;
                    }
                }
            });
    });
    changed
}
