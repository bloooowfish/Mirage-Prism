use std::collections::HashMap;

use egui::{Color32, CornerRadius, PopupCloseBehavior, Pos2, RichText, Sense, Vec2};

use crate::catalog::types::FixtureSlotKind;
use crate::db::StoredHouseExterior;
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, HouseSize, HousingDistrict,
    WardPlotMeta,
};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::EstateShellConfig;

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_square_popover};
use super::fixtures_drawer::{
    FixturePickerSpec, FixtureSlotRowSpec, InlineDyeSlot, THREE_COL_FIXTURES_THRESHOLD,
    TWO_COL_FIXTURES_THRESHOLD, cached_filtered_fixture_indices, compute_fixture_label_width,
    draw_column_slot, draw_fixture_slot_row, draw_labeled_combo_row, measure_max_label_width,
};
use super::icons::{IconKind, dropdown_box_button, paint_icon};
use super::theme::{self, ButtonTone, Thumb};
use super::{
    ALL_DISTRICTS, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_MUTED,
    district_label, draw_icon_tile, exterior_entrance_label, exterior_entrance_ward_hint,
    house_size_label, house_size_short,
};

const EXTERIOR_COL_GAP: f32 = theme::sp::L;

struct ExteriorEditBag<'a> {
    shell: &'a EstateShellConfig,
    entrance: ExteriorEntrance,
    surroundings: ExteriorSurroundings,
    fixtures: &'a mut StoredHouseExterior,
    changed: &'a mut bool,
    commands: &'a mut Vec<EditorUiCommand>,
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
        commands.push(EditorUiCommand::SetExteriorFixtures {
            fixtures: Box::new(fixtures),
        });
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
    let lang = state.ui_lang;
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
        let type_w = measure_max_label_width(ui, &[type_lbl]) + theme::sp::XS;
        let unequip_w = measure_max_label_width(ui, &[unequip_lbl]) + theme::sp::L * 2.0;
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
            ui.label(RichText::new(type_lbl).color(theme::GLASS_TEXT_DIM));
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
    let lang = state.ui_lang;
    let size = bag.shell.size;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if draw_plot_and_surroundings_contents(ui, bag, state) {
            *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
            *bag.changed = true;
        }

        theme::hairline(ui);
        ui.label(
            RichText::new(lang.t("exterior.united_preset_label"))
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

fn draw_single_line_info_hint(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        return;
    }
    let info_side: f32 = 12.0;
    let gap = theme::sp::S;
    let row_h = info_side.max(ui.text_style_height(&egui::TextStyle::Small));
    let text_w = (ui.available_width() - info_side - gap).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(egui::Label::new(RichText::new(text).small().color(GLASS_MUTED)).truncate())
                    .on_hover_text(text);
            },
        );
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(info_side), Sense::hover());
        paint_icon(ui.painter(), rect, IconKind::Info, GLASS_MUTED);
        resp.on_hover_text(text);
    });
}

fn draw_plot_and_surroundings_contents(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
) -> bool {
    let lang = state.ui_lang;
    let size = bag.shell.size;
    let mut reset_clicked = false;
    let reset_tip = lang.t("exterior.reset_all_tip");
    theme::section_header(ui, None, lang.t("exterior.plot_section_title"), |ui| {
        if theme::icon_btn(ui, IconKind::Reset, ButtonTone::Ghost, true, reset_tip).clicked() {
            reset_clicked = true;
        }
    });
    ui.add_space(theme::sp::XS + 1.0);

    let size_lbl = lang.t("exterior.size_label");
    let gate_lbl = lang.t("exterior.entrance_label");
    let avail_w = ui.available_width();
    let measured_lbl_w = measure_max_label_width(ui, &[size_lbl, gate_lbl]) + 4.0;
    let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
    let label_w = compute_fixture_label_width(ui, &[size_lbl, gate_lbl], avail_w);

    let mut next_size = size;
    draw_labeled_combo_row(ui, size_lbl, label_w, stacked, |ui, combo_w| {
        egui::ComboBox::from_id_salt("mp_ext_size")
            .width(combo_w)
            .truncate()
            .selected_text(house_size_label(lang, next_size))
            .show_ui(ui, |ui| {
                for s in [HouseSize::Small, HouseSize::Medium, HouseSize::Large] {
                    ui.selectable_value(&mut next_size, s, house_size_label(lang, s));
                }
            });
    });
    if next_size != size {
        state.pending_size_change = Some((next_size, bag.shell.district));
    }

    let is_ward = matches!(bag.surroundings, ExteriorSurroundings::Ward { .. });
    ui.add_space(theme::sp::XS + 1.0);
    let variants = ExteriorEntrance::variants_for_size(size);
    let mut next_entrance = bag.entrance;
    ui.add_enabled_ui(!is_ward, |ui| {
        draw_labeled_combo_row(ui, gate_lbl, label_w, stacked, |ui, combo_w| {
            egui::ComboBox::from_id_salt("mp_ext_entrance")
                .width(combo_w)
                .truncate()
                .selected_text(exterior_entrance_label(lang, next_entrance))
                .show_ui(ui, |ui| {
                    for &ent in variants {
                        ui.selectable_value(
                            &mut next_entrance,
                            ent,
                            exterior_entrance_label(lang, ent),
                        );
                    }
                });
        });
    });
    if !is_ward && next_entrance != bag.entrance {
        bag.commands.push(EditorUiCommand::SetExteriorEntrance {
            entrance: next_entrance,
        });
    }

    ui.add_space(theme::sp::XS);
    if is_ward {
        draw_single_line_info_hint(ui, lang.t("exterior.ward_entrance_hint"));
    } else {
        draw_single_line_info_hint(ui, exterior_entrance_ward_hint(lang, size, bag.entrance));
    }

    theme::hairline(ui);
    draw_surroundings_section(ui, bag, state);
    reset_clicked
}

fn default_ward_plot_for_size(
    cache: &HashMap<HousingDistrict, Vec<WardPlotMeta>>,
    district: HousingDistrict,
    size: HouseSize,
) -> u8 {
    cache
        .get(&district)
        .and_then(|plots| plots.iter().find(|p| p.size == size).map(|p| p.plot_number))
        .unwrap_or(1)
}

fn ward_plot_option_label(lang: UiLanguage, plot_number: u8, meta: Option<WardPlotMeta>) -> String {
    let plot_str = plot_number.to_string();
    let base = lang.tf("exterior.ward_plot_number", &[("plot", &plot_str)]);
    match meta {
        Some(m) => format!("{base} ({})", house_size_short(m.size)),
        None => base,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurroundingsMode {
    MeadowStudio,
    FlatStudio,
    Ward,
}

fn draw_compact_segmented_row(
    ui: &mut egui::Ui,
    current: &mut SurroundingsMode,
    items: &[(SurroundingsMode, &str, &str)],
    pad_x: f32,
) -> bool {
    let mut changed = false;
    let h = theme::control_h(ui);
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(super::DEFAULT_FONT_SIZE_PX));
    let len = items.len();
    let r = theme::radius::CTRL;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (idx, &(val, label, tip)) in items.iter().enumerate() {
            let selected = *current == val;
            let measure =
                ui.painter()
                    .layout_no_wrap(label.to_owned(), font.clone(), super::GLASS_TEXT);
            let w = (measure.size().x + pad_x * 2.0).ceil().max(h);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
            let (bg, fg) = if selected {
                let bg = if resp.hovered() {
                    theme::GLASS_ACCENT_TINT_HOVER
                } else {
                    theme::GLASS_ACCENT_TINT
                };
                (bg, theme::GLASS_ACCENT_TEXT)
            } else if resp.is_pointer_button_down_on() {
                (theme::GLASS_FILL_PRESSED, Color32::WHITE)
            } else if resp.hovered() {
                (theme::GLASS_FILL_HOVER, super::GLASS_TEXT)
            } else {
                (theme::GLASS_FILL_SUBTLE, theme::GLASS_TEXT_DIM)
            };
            let cr = CornerRadius {
                nw: if idx == 0 { r } else { 0 },
                sw: if idx == 0 { r } else { 0 },
                ne: if idx + 1 == len { r } else { 0 },
                se: if idx + 1 == len { r } else { 0 },
            };
            let painter = ui.painter();
            painter.rect_filled(rect, cr, bg);
            let galley = painter.layout_no_wrap(label.to_owned(), font.clone(), fg);
            let pos = Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            );
            painter
                .with_clip_rect(rect.shrink2(Vec2::new(theme::sp::XS, 1.0)))
                .galley(pos, galley, fg);
            let resp = if tip.is_empty() {
                resp
            } else {
                resp.on_hover_text(tip)
            };
            if resp.clicked() && !selected {
                *current = val;
                changed = true;
            }
        }
    });
    changed
}

fn draw_surroundings_section(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
) {
    let lang = state.ui_lang;
    ui.label(
        RichText::new(lang.t("exterior.surroundings_label"))
            .small()
            .color(GLASS_MUTED),
    );
    ui.add_space(theme::sp::XS);
    let meadow_lbl = lang.t("exterior.surroundings_meadow");
    let meadow_full = lang.t("exterior.surroundings_meadow_default");
    let flat_full = lang.t("exterior.surroundings_flat");
    let ward_full = lang.t("exterior.surroundings_ward");

    let mut mode = match bag.surroundings {
        ExteriorSurroundings::MeadowStudio => SurroundingsMode::MeadowStudio,
        ExteriorSurroundings::FlatStudio => SurroundingsMode::FlatStudio,
        ExteriorSurroundings::Ward { .. } => SurroundingsMode::Ward,
    };
    let h = theme::control_h(ui);
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(super::DEFAULT_FONT_SIZE_PX));
    let full_text_w: f32 = [meadow_lbl, flat_full, ward_full]
        .iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap((*s).to_owned(), font.clone(), super::GLASS_TEXT)
                .size()
                .x
                .ceil()
        })
        .sum();
    let avail_w = ui.available_width();
    let std_total_w = full_text_w + theme::sp::L * 6.0;
    let tight_pad = ((avail_w - full_text_w - 1.0) / 6.0).floor();

    let changed = if std_total_w <= avail_w && std_total_w >= h * 3.0 {
        let items = [
            (SurroundingsMode::MeadowStudio, meadow_lbl, meadow_full),
            (SurroundingsMode::FlatStudio, flat_full, flat_full),
            (SurroundingsMode::Ward, ward_full, ward_full),
        ];
        theme::segmented(ui, &mut mode, &items)
    } else if tight_pad >= 2.0 {
        let items = [
            (SurroundingsMode::MeadowStudio, meadow_lbl, meadow_full),
            (SurroundingsMode::FlatStudio, flat_full, flat_full),
            (SurroundingsMode::Ward, ward_full, ward_full),
        ];
        draw_compact_segmented_row(ui, &mut mode, &items, tight_pad.min(theme::sp::M))
    } else {
        let short_items = [
            (
                SurroundingsMode::MeadowStudio,
                lang.t("exterior.surroundings_meadow_short"),
                meadow_full,
            ),
            (
                SurroundingsMode::FlatStudio,
                lang.t("exterior.surroundings_flat_short"),
                flat_full,
            ),
            (
                SurroundingsMode::Ward,
                lang.t("exterior.surroundings_ward_short"),
                ward_full,
            ),
        ];
        draw_compact_segmented_row(ui, &mut mode, &short_items, theme::sp::S)
    };

    if changed {
        let next = match mode {
            SurroundingsMode::MeadowStudio => ExteriorSurroundings::MeadowStudio,
            SurroundingsMode::FlatStudio => ExteriorSurroundings::FlatStudio,
            SurroundingsMode::Ward => {
                let district = bag.shell.district;
                let plot_number =
                    default_ward_plot_for_size(&state.ward_plots_cache, district, bag.shell.size);
                ExteriorSurroundings::Ward {
                    district,
                    plot_number,
                }
            }
        };
        bag.commands
            .push(EditorUiCommand::SetExteriorSurroundings(next));
    }

    if let ExteriorSurroundings::Ward {
        district,
        plot_number,
    } = bag.surroundings
    {
        ui.add_space(theme::sp::XS + 1.0);
        draw_ward_plot_controls(ui, bag, state, district, plot_number);
    }
}

fn draw_ward_plot_controls(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &EditorUiState,
    district: HousingDistrict,
    plot_number: u8,
) {
    let lang = state.ui_lang;
    let dist_lbl = lang.t("exterior.district_label");
    let plot_lbl = lang.t("exterior.plot_label");
    let avail_w = ui.available_width();
    let measured_lbl_w = measure_max_label_width(ui, &[dist_lbl, plot_lbl]) + 4.0;
    let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
    let label_w = compute_fixture_label_width(ui, &[dist_lbl, plot_lbl], avail_w);

    let mut next_district = district;
    draw_labeled_combo_row(ui, dist_lbl, label_w, stacked, |ui, combo_w| {
        egui::ComboBox::from_id_salt("mp_ext_ward_district")
            .width(combo_w)
            .truncate()
            .selected_text(district_label(lang, next_district))
            .show_ui(ui, |ui| {
                for dist in ALL_DISTRICTS {
                    ui.selectable_value(&mut next_district, dist, district_label(lang, dist));
                }
            });
    });
    if next_district != district {
        let next_plot = state
            .ward_plots_cache
            .get(&next_district)
            .and_then(|plots| {
                plots
                    .iter()
                    .find(|p| p.plot_number == plot_number && p.size == bag.shell.size)
                    .or_else(|| plots.iter().find(|p| p.size == bag.shell.size))
                    .map(|p| p.plot_number)
            })
            .unwrap_or(plot_number);
        bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
            ExteriorSurroundings::Ward {
                district: next_district,
                plot_number: next_plot,
            },
        ));
        return;
    }

    ui.add_space(3.0);
    let cached_plots = state.ward_plots_cache.get(&district);
    let size_matching_plots: Vec<WardPlotMeta> = cached_plots
        .map(|plots| {
            plots
                .iter()
                .copied()
                .filter(|p| p.size == bag.shell.size)
                .collect()
        })
        .unwrap_or_default();
    let display_plot = if !size_matching_plots.is_empty()
        && !size_matching_plots
            .iter()
            .any(|p| p.plot_number == plot_number)
    {
        size_matching_plots[0].plot_number
    } else {
        plot_number
    };
    let current_meta = cached_plots
        .and_then(|plots| plots.iter().find(|p| p.plot_number == display_plot))
        .copied();
    let selected_plot_text = ward_plot_option_label(lang, display_plot, current_meta);
    let mut chosen_plot = None;
    draw_labeled_combo_row(ui, plot_lbl, label_w, stacked, |ui, combo_w| {
        egui::ComboBox::from_id_salt("mp_ext_ward_plot")
            .width(combo_w)
            .truncate()
            .selected_text(selected_plot_text)
            .show_ui(ui, |ui| {
                if !size_matching_plots.is_empty() {
                    for meta in &size_matching_plots {
                        let text = ward_plot_option_label(lang, meta.plot_number, Some(*meta));
                        if ui
                            .selectable_label(meta.plot_number == display_plot, text)
                            .clicked()
                        {
                            chosen_plot = Some(meta.plot_number);
                        }
                    }
                } else {
                    for num in 1..=60u8 {
                        let meta = cached_plots
                            .and_then(|plots| plots.iter().find(|p| p.plot_number == num))
                            .copied();
                        let text = ward_plot_option_label(lang, num, meta);
                        if ui.selectable_label(num == display_plot, text).clicked() {
                            chosen_plot = Some(num);
                        }
                    }
                }
            });
    });
    if let Some(next_plot) = chosen_plot.filter(|&number| number != plot_number) {
        bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
            ExteriorSurroundings::Ward {
                district,
                plot_number: next_plot,
            },
        ));
    }
}

fn united_lock_tooltip(lang: UiLanguage) -> &'static str {
    lang.t("exterior.united_lock_tip")
}

fn draw_united_lock_badge(ui: &mut egui::Ui, lang: UiLanguage) {
    let tip = united_lock_tooltip(lang);
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            paint_icon(
                ui.painter(),
                icon_rect,
                IconKind::Lock,
                theme::GLASS_TEXT_DIM,
            );
            ui.label(
                RichText::new(lang.t("exterior.united_locked_badge"))
                    .small()
                    .color(theme::GLASS_TEXT_DIM),
            );
            let (info_rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
            paint_icon(ui.painter(), info_rect, IconKind::Info, GLASS_MUTED);
        })
        .response;
    resp.on_hover_text(tip);
}

fn draw_main_structure_card(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    let plot_size = ExteriorEntrance::plot_size_index(size);
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("exterior.basic_fixtures_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);

        let roof_lbl = lang.t("exterior.part_roof");
        let wall_lbl = lang.t("exterior.part_wall");
        let win_lbl = lang.t("exterior.part_window");
        let door_lbl = lang.t("exterior.part_door");
        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Roof,
                slot_kind: FixtureSlotKind::Roof,
                plot_size_filter: plot_size,
                label: roof_lbl,
                tooltip: roof_lbl,
                id_salt: "mp_ext_roof",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Wall,
                slot_kind: FixtureSlotKind::ExteriorWall,
                plot_size_filter: plot_size,
                label: wall_lbl,
                tooltip: wall_lbl,
                id_salt: "mp_ext_wall",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Window,
                slot_kind: FixtureSlotKind::ExteriorWindow,
                plot_size_filter: None,
                label: win_lbl,
                tooltip: win_lbl,
                id_salt: "mp_ext_window",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Door,
                slot_kind: FixtureSlotKind::ExteriorDoor,
                plot_size_filter: None,
                label: door_lbl,
                tooltip: door_lbl,
                id_salt: "mp_ext_door",
            },
        ];
        let labels: [&str; 4] = [
            parts[0].label,
            parts[1].label,
            parts[2].label,
            parts[3].label,
        ];
        let label_w = compute_fixture_label_width(ui, &labels, ui.available_width());

        for spec in parts {
            draw_exterior_part_row(ui, spec, label_w, fixtures, changed, state, data);
            ui.add_space(theme::sp::XS + 1.0);
        }
    });
}

fn draw_decor_and_fence_card(
    ui: &mut egui::Ui,
    _size: HouseSize,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("exterior.optional_fixtures_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);

        let roof_deco_lbl = lang.t("exterior.part_roof_decor");
        let placard_lbl = lang.t("exterior.part_placard");
        let fence_lbl = lang.t("exterior.part_fence");
        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::RoofDecor,
                slot_kind: FixtureSlotKind::RoofDeco,
                plot_size_filter: None,
                label: roof_deco_lbl,
                tooltip: roof_deco_lbl,
                id_salt: "mp_ext_roof_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::WallDecor,
                slot_kind: FixtureSlotKind::WallDeco,
                plot_size_filter: None,
                label: lang.t("exterior.part_wall_decor"),
                tooltip: lang.t("exterior.part_wall_decor_tip"),
                id_salt: "mp_ext_wall_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Signboard,
                slot_kind: FixtureSlotKind::Placard,
                plot_size_filter: None,
                label: placard_lbl,
                tooltip: placard_lbl,
                id_salt: "mp_ext_signboard",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Fence,
                slot_kind: FixtureSlotKind::Fence,
                plot_size_filter: None,
                label: fence_lbl,
                tooltip: fence_lbl,
                id_salt: "mp_ext_fence",
            },
        ];
        let labels: [&str; 4] = [
            parts[0].label,
            parts[1].label,
            parts[2].label,
            parts[3].label,
        ];
        let label_w = compute_fixture_label_width(ui, &labels, ui.available_width());

        for spec in parts {
            draw_exterior_part_row(ui, spec, label_w, fixtures, changed, state, data);
            ui.add_space(theme::sp::XS + 1.0);
        }
    });
}

struct ExteriorPartRowSpec<'a> {
    ext_kind: ExteriorFixtureKind,
    slot_kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    label: &'a str,
    tooltip: &'a str,
    id_salt: &'a str,
}

fn draw_exterior_part_row(
    ui: &mut egui::Ui,
    spec: ExteriorPartRowSpec<'_>,
    label_w: f32,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    let mut part_id = fixtures.part_id(spec.ext_kind);
    let mut part_stain = fixtures.part_stain(spec.ext_kind);
    let stain_salt = format!("{}_stain", spec.id_salt);
    if draw_fixture_slot_row(
        ui,
        FixtureSlotRowSpec {
            picker: FixturePickerSpec {
                id_salt: spec.id_salt,
                kind: spec.slot_kind,
                plot_size_filter: spec.plot_size_filter,
                lang,
            },
            label: spec.label,
            tooltip: spec.tooltip,
            label_w,
        },
        &mut part_id,
        Some(InlineDyeSlot {
            stain_salt: &stain_salt,
            stain: &mut part_stain,
            search_slot: DyeSearchSlot::FixtureExterior(spec.ext_kind),
        }),
        state,
        data,
    ) {
        fixtures.set_part_id(spec.ext_kind, part_id);
        fixtures.set_part_stain(spec.ext_kind, part_stain);
        *changed = true;
    }
}

enum UnitedPickerAction {
    Apply([u32; 8]),
    Unequip,
}

fn draw_united_exterior_picker(
    ui: &mut egui::Ui,
    size: HouseSize,
    active_united: Option<(&str, u32)>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let ctrl_h = theme::control_h(ui);
    let gap = theme::sp::S;
    if let Some((active_name, active_icon)) = active_united {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                active_icon,
                Vec2::splat(ctrl_h),
            );
            let btn_w = ui.available_width().max(48.0);
            draw_united_exterior_picker_sized(
                ui,
                "mp_ext_united_picker",
                size,
                Some((active_name, active_icon)),
                btn_w,
                state,
                data,
            )
        })
        .inner
    } else {
        let btn_w = ui.available_width().max(64.0);
        draw_united_exterior_picker_sized(
            ui,
            "mp_ext_united_picker",
            size,
            None,
            btn_w,
            state,
            data,
        )
    }
}

fn draw_united_exterior_picker_sized(
    ui: &mut egui::Ui,
    id_salt: &str,
    size: HouseSize,
    active_united: Option<(&str, u32)>,
    btn_w: f32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let lang = state.ui_lang;
    let popup_id = ui.make_persistent_id(id_salt);
    let plot_size = ExteriorEntrance::plot_size_index(size);
    let prompt_text = lang.t("exterior.united_picker_prompt");

    let ctrl_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);
    let display = active_united.map_or(prompt_text, |(name, _)| name);
    let resp = dropdown_box_button(ui, display, Vec2::new(btn_w, ctrl_h), prompt_text);
    if resp.clicked() {
        state.fixtures.picker_search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut action: Option<UnitedPickerAction> = None;
    let popup_spec = UnitedPopupSpec {
        popup_id,
        plot_size,
        has_active_united: active_united.is_some(),
        row_h,
        icon_side,
    };
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            action = show_united_popup_contents(
                ui,
                popup_spec,
                &mut state.fixtures.picker_search,
                lang,
                data,
            );
        },
    );
    action
}

struct UnitedPopupSpec {
    popup_id: egui::Id,
    plot_size: Option<u8>,
    has_active_united: bool,
    row_h: f32,
    icon_side: f32,
}

fn show_united_popup_contents(
    ui: &mut egui::Ui,
    spec: UnitedPopupSpec,
    search: &mut String,
    lang: UiLanguage,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let UnitedPopupSpec {
        popup_id,
        plot_size,
        has_active_united,
        row_h,
        icon_side,
    } = spec;
    ui.set_min_width(240.0);
    ui.add(
        egui::TextEdit::singleline(search)
            .desired_width(230.0)
            .hint_text(lang.t("exterior.united_search_hint")),
    );
    ui.add_space(theme::sp::S);
    if ui
        .selectable_label(!has_active_united, lang.t("exterior.united_none_option"))
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        return has_active_united.then_some(UnitedPickerAction::Unequip);
    }

    let Some(cat) = data.catalog else {
        ui.colored_label(GLASS_MUTED, lang.t("exterior.loading_catalog"));
        return None;
    };
    let filtered = cached_filtered_fixture_indices(
        ui,
        popup_id.with("cache"),
        cat,
        FixtureSlotKind::UnitedExterior,
        plot_size,
        search,
    );

    let mut picked: Option<UnitedPickerAction> = None;
    theme::VScroll::new((popup_id, "scroll"))
        .max_height(240.0)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, filtered.len(), |ui, range| {
            for &idx in &filtered[range] {
                let entry = &cat.fixtures[idx];
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), row_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().interact_size.y = theme::control_h(ui);
                        draw_icon_tile(
                            ui,
                            data.icon_atlas,
                            data.icon_atlas_texture_id,
                            data.frame_index,
                            entry.icon_id,
                            Vec2::splat(icon_side),
                        );
                        if ui.selectable_label(false, &entry.name).clicked()
                            && let Some(parts) = entry.united_part_ids
                        {
                            picked = Some(UnitedPickerAction::Apply(parts));
                            ui.memory_mut(|m| m.close_popup());
                        }
                    },
                );
            }
        });
    picked
}
