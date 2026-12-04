use std::collections::HashMap;

use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Vec2};

use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, WardPlotMeta,
};
use crate::i18n::UiLanguage;

use super::super::fixtures_shared::{compute_fixture_label_width, draw_labeled_combo_row};
use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, ButtonTone};
use super::super::{
    ALL_DISTRICTS, AppearanceCmd, DEFAULT_FONT_SIZE_PX, EditorUiState, GLASS_MUTED, GLASS_TEXT,
    district_label, exterior_entrance_label, exterior_entrance_ward_hint, house_size_label,
    house_size_short,
};
use super::ExteriorEditBag;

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

pub(super) fn draw_plot_and_surroundings_contents(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
) -> bool {
    let lang = state.prefs.ui_lang;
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
    let measured_lbl_w = theme::measure_max_label_width(ui, &[size_lbl, gate_lbl]) + 4.0;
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
        state.modals.pending_size_change = Some((next_size, bag.shell.district));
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
        bag.commands.push(
            AppearanceCmd::SetExteriorEntrance {
                entrance: next_entrance,
            }
            .into(),
        );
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
        Some(m) => format!("{base} ({})", house_size_short(lang, m.size)),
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
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let len = items.len();
    let r = theme::radius::CTRL;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (idx, &(val, label, tip)) in items.iter().enumerate() {
            let selected = *current == val;
            let measure = ui
                .painter()
                .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT);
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
                (theme::GLASS_FILL_HOVER, GLASS_TEXT)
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
    let lang = state.prefs.ui_lang;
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
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let full_text_w: f32 = [meadow_lbl, flat_full, ward_full]
        .iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap((*s).to_owned(), font.clone(), GLASS_TEXT)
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
            .push(AppearanceCmd::SetExteriorSurroundings(next).into());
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
    let lang = state.prefs.ui_lang;
    let dist_lbl = lang.t("exterior.district_label");
    let plot_lbl = lang.t("exterior.plot_label");
    let avail_w = ui.available_width();
    let measured_lbl_w = theme::measure_max_label_width(ui, &[dist_lbl, plot_lbl]) + 4.0;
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
        bag.commands.push(
            AppearanceCmd::SetExteriorSurroundings(ExteriorSurroundings::Ward {
                district: next_district,
                plot_number: next_plot,
            })
            .into(),
        );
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
        bag.commands.push(
            AppearanceCmd::SetExteriorSurroundings(ExteriorSurroundings::Ward {
                district,
                plot_number: next_plot,
            })
            .into(),
        );
    }
}
