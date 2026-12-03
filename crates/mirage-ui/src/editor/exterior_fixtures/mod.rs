mod parts;
mod surroundings;
mod united_picker;

use egui::Vec2;

use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, HousingDistrict,
};
use crate::model::StoredHouseExterior;
use mirage_housing::editor::document::EstateShellConfig;

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_square_popover};
use super::fixtures_shared::{
    THREE_COL_FIXTURES_THRESHOLD, TWO_COL_FIXTURES_THRESHOLD, draw_column_slot,
};
use super::theme::{self, ButtonTone};
use super::{
    AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_MUTED,
    draw_icon_tile,
};

use parts::{draw_decor_and_fence_card, draw_main_structure_card};
use surroundings::draw_plot_and_surroundings_contents;
use united_picker::{
    UnitedPickerAction, draw_united_exterior_picker, draw_united_exterior_picker_sized,
    draw_united_lock_badge,
};

const EXTERIOR_COL_GAP: f32 = theme::sp::L;

pub(super) struct ExteriorEditBag<'a> {
    pub shell: &'a EstateShellConfig,
    pub entrance: ExteriorEntrance,
    pub surroundings: ExteriorSurroundings,
    pub fixtures: &'a mut StoredHouseExterior,
    pub changed: &'a mut bool,
    pub commands: &'a mut Vec<EditorUiCommand>,
}

fn effective_exterior_district(
    shell: &EstateShellConfig,
    surroundings: ExteriorSurroundings,
) -> HousingDistrict {
    match surroundings {
        ExteriorSurroundings::Ward { district, .. } => district,
        ExteriorSurroundings::MeadowStudio | ExteriorSurroundings::FlatStudio => shell.district,
    }
}

fn default_exterior_for_bag(
    bag: &ExteriorEditBag<'_>,
    catalog: Option<&crate::catalog::HousingCatalog>,
) -> StoredHouseExterior {
    let district = effective_exterior_district(bag.shell, bag.surroundings);
    catalog
        .map(|c| c.default_exterior_for(district, bag.shell.size))
        .unwrap_or_default()
}

pub(super) fn draw_exterior_fixtures_contents(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let shell = data.session.document.shell.clone();
    let mut fixtures = data
        .session
        .document
        .exterior
        .as_ref()
        .map(|e| e.fixtures.clone())
        .unwrap_or_default();
    let entrance = data
        .session
        .document
        .exterior
        .as_ref()
        .map_or(ExteriorEntrance::FrontCenter, |e| e.entrance)
        .clamp_for_size(shell.size);
    let surroundings = data
        .session
        .document
        .exterior
        .as_ref()
        .map_or(ExteriorSurroundings::MeadowStudio, |e| e.surroundings);
    let mut fixtures_changed = false;

    let active_united = data
        .catalog
        .and_then(|c| c.active_united_exterior(&fixtures, shell.size))
        .map(|entry| (entry.name.clone(), entry.icon_id));

    let avail_w = ui.available_width();
    ui.spacing_mut().item_spacing.y = 3.0;
    let mut bag = ExteriorEditBag {
        shell: &shell,
        entrance,
        surroundings,
        fixtures: &mut fixtures,
        changed: &mut fixtures_changed,
        commands,
    };

    if let Some((united_name, united_icon)) = active_united {
        draw_united_active_layout(
            ui,
            avail_w,
            &mut bag,
            &united_name,
            united_icon,
            state,
            data,
        );
    } else if avail_w >= THREE_COL_FIXTURES_THRESHOLD {
        draw_exterior_three_col(ui, avail_w, &mut bag, state, data);
    } else if avail_w >= TWO_COL_FIXTURES_THRESHOLD {
        draw_exterior_two_col(ui, avail_w, &mut bag, state, data);
    } else {
        draw_exterior_one_col(ui, &mut bag, state, data);
    }

    if fixtures_changed {
        commands.push(
            AppearanceCmd::SetExteriorFixtures {
                fixtures: Box::new(fixtures),
            }
            .into(),
        );
    }
}

fn draw_united_active_layout(
    ui: &mut egui::Ui,
    avail_w: f32,
    bag: &mut ExteriorEditBag<'_>,
    united_name: &str,
    united_icon: u32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let active_united = Some((united_name, united_icon));
    if avail_w >= TWO_COL_FIXTURES_THRESHOLD {
        let col1_w = if avail_w >= THREE_COL_FIXTURES_THRESHOLD {
            ((avail_w - EXTERIOR_COL_GAP * 2.0) / 3.0).floor().max(80.0)
        } else {
            ((avail_w - EXTERIOR_COL_GAP) / 2.0).floor().max(80.0)
        };
        let col2_w = (avail_w - EXTERIOR_COL_GAP - col1_w).max(80.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = EXTERIOR_COL_GAP;
            draw_column_slot(ui, col1_w, |ui| {
                draw_plot_and_united_card(ui, bag, active_united, state, data);
            });
            draw_column_slot(ui, col2_w, |ui| {
                draw_united_active_card(ui, bag, united_name, united_icon, state, data);
            });
        });
    } else {
        draw_plot_and_united_card(ui, bag, active_united, state, data);
        ui.add_space(4.0);
        draw_united_active_card(ui, bag, united_name, united_icon, state, data);
    }
}

fn draw_united_active_card(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    united_name: &str,
    united_icon: u32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    let card_resp = theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("exterior.united_active_title"), |ui| {
            draw_united_lock_badge(ui, lang)
        });
        ui.add_space(theme::sp::S);

        let ctrl_h = theme::control_h(ui);
        let gap = theme::sp::S;
        let type_lbl = lang.t("exterior.united_label");
        let unequip_lbl = lang.t("exterior.united_unequip");
        let avail_w = ui.available_width();
        let type_w = theme::measure_max_label_width(ui, &[type_lbl]) + theme::sp::XS;
        let unequip_w = theme::measure_max_label_width(ui, &[unequip_lbl]) + theme::sp::L * 2.0;
        let fixed_inline_w = ctrl_h + gap + type_w + gap + gap + ctrl_h + gap + unequip_w;
        let inline_unequip = avail_w >= fixed_inline_w + 64.0;
        let picker_w = if inline_unequip {
            (avail_w - fixed_inline_w).max(64.0)
        } else {
            (avail_w - ctrl_h - gap - type_w - gap - gap - ctrl_h).max(64.0)
        };

        let mut unequip_clicked = false;
        let mut picker_action = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                united_icon,
                Vec2::splat(ctrl_h),
            );
            ui.label(egui::RichText::new(type_lbl).color(theme::GLASS_TEXT_DIM));
            picker_action = draw_united_exterior_picker_sized(
                ui,
                "mp_ext_united_active_picker",
                bag.shell.size,
                Some((united_name, united_icon)),
                picker_w,
                state,
                data,
            );
            let current_stain = bag.fixtures.walls_stain;
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
            };
            if let Some(next_stain) = draw_stain_swatch_square_popover(
                ui,
                "mp_ext_united_stain",
                current_stain,
                ctrl_h,
                DyeSearchSlot::FixtureExterior(ExteriorFixtureKind::Wall),
                state,
                &dye_env,
            ) {
                let any_diff = ExteriorFixtureKind::ALL
                    .iter()
                    .any(|&kind| bag.fixtures.part_stain(kind) != next_stain);
                if any_diff {
                    for kind in ExteriorFixtureKind::ALL {
                        bag.fixtures.set_part_stain(kind, next_stain);
                    }
                    *bag.changed = true;
                }
            }
            if inline_unequip
                && theme::toned_button(ui, unequip_lbl, ButtonTone::Secondary, false, true)
                    .clicked()
            {
                unequip_clicked = true;
            }
        });
        if !inline_unequip {
            ui.add_space(theme::sp::S);
            if theme::toned_button(ui, unequip_lbl, ButtonTone::Secondary, false, true).clicked() {
                unequip_clicked = true;
            }
        }
        if let Some(action) = picker_action {
            match action {
                UnitedPickerAction::Apply(part_ids) => bag.fixtures.apply_united_parts(part_ids),
                UnitedPickerAction::Unequip => {
                    *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
                }
            }
            *bag.changed = true;
        } else if unequip_clicked {
            *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
            *bag.changed = true;
        }
    });
    theme::paint_left_accent_bar(ui.painter(), card_resp.response.rect, GLASS_ACCENT);
}

fn draw_exterior_three_col(
    ui: &mut egui::Ui,
    avail_w: f32,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let col_w = ((avail_w - EXTERIOR_COL_GAP * 2.0) / 3.0).floor().max(80.0);
    let col3_w = (avail_w - EXTERIOR_COL_GAP * 2.0 - col_w * 2.0).max(80.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = EXTERIOR_COL_GAP;
        draw_column_slot(ui, col_w, |ui| {
            draw_plot_and_united_card(ui, bag, None, state, data);
        });
        draw_column_slot(ui, col_w, |ui| {
            draw_main_structure_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
        draw_column_slot(ui, col3_w, |ui| {
            draw_decor_and_fence_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
    });
}

fn draw_exterior_two_col(
    ui: &mut egui::Ui,
    avail_w: f32,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let col_w = ((avail_w - EXTERIOR_COL_GAP) / 2.0).floor().max(80.0);
    let col2_w = (avail_w - EXTERIOR_COL_GAP - col_w).max(80.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = EXTERIOR_COL_GAP;
        draw_column_slot(ui, col_w, |ui| {
            draw_plot_and_united_card(ui, bag, None, state, data);
            ui.add_space(4.0);
            draw_decor_and_fence_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
        draw_column_slot(ui, col2_w, |ui| {
            draw_main_structure_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
    });
}

fn draw_exterior_one_col(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    draw_plot_and_united_card(ui, bag, None, state, data);
    ui.add_space(4.0);
    draw_main_structure_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
    ui.add_space(4.0);
    draw_decor_and_fence_card(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
}

fn draw_plot_and_united_card(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    active_united: Option<(&str, u32)>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    let size = bag.shell.size;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if draw_plot_and_surroundings_contents(ui, bag, state) {
            *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
            *bag.changed = true;
        }

        theme::hairline(ui);
        ui.label(
            egui::RichText::new(lang.t("exterior.united_preset_label"))
                .small()
                .color(GLASS_MUTED),
        );
        ui.add_space(theme::sp::XS);
        if let Some(action) = draw_united_exterior_picker(ui, size, active_united, state, data) {
            match action {
                UnitedPickerAction::Apply(part_ids) => bag.fixtures.apply_united_parts(part_ids),
                UnitedPickerAction::Unequip => {
                    *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
                }
            }
            *bag.changed = true;
        }
    });
}
