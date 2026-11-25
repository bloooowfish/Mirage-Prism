use std::collections::HashMap;

use egui::{PopupCloseBehavior, RichText, Vec2};

use crate::catalog::search::fold_text;
use crate::catalog::types::{FixtureEntry, FixtureSlotKind};
use crate::db::StoredHouseExterior;
use crate::editor::document::EstateShellConfig;
use crate::i18n::UiLanguage;
use crate::scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, HouseSize, HousingDistrict,
    WardPlotMeta,
};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::fixtures_drawer::{
    FixturePickerSpec, InlineDyeSlot, THREE_COL_FIXTURES_THRESHOLD, TWO_COL_FIXTURES_THRESHOLD,
    draw_column_slot, draw_fixture_picker_filtered, draw_labeled_combo_row, fixture_card_frame,
    measure_max_label_width,
};
use super::icons::{IconKind, dropdown_box_button, paint_icon};
use super::{
    ALL_DISTRICTS, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER,
    GLASS_MUTED, card_frame, district_label, draw_icon_tile, exterior_entrance_label,
    exterior_entrance_ward_hint, house_size_label, house_size_short, matches_folded_query,
};

const EXTERIOR_COL_GAP: f32 = 8.0;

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
    fixture_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(lang.pick(
                    "적용 중인 일체형 외벽",
                    "Equipped United Exterior",
                    "適用中の一体型外装",
                ))
                .strong(),
            );
            draw_united_lock_badge(ui, lang);
        });
        ui.add_space(4.0);

        card_frame(true).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                draw_icon_tile(
                    ui,
                    data.icon_atlas,
                    data.icon_atlas_texture_id,
                    data.frame_index,
                    united_icon,
                    Vec2::splat(22.0),
                );
                ui.add(
                    egui::Label::new(RichText::new(united_name).strong().color(GLASS_ACCENT))
                        .truncate(),
                );
            });
            ui.add_space(3.0);
            ui.label(
                RichText::new(lang.pick(
                    "일체형 외벽 염색 (전체 적용)",
                    "United Exterior Dye (All Parts)",
                    "一体型外装の染色 (全体適用)",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            let current_stain = bag.fixtures.walls_stain;
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
            };
            if let Some(next_stain) = draw_stain_swatch_popover(
                ui,
                "mp_ext_united_stain",
                current_stain,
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
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button(lang.pick(
                        "해제 / 개별 외장 사용",
                        "Unequip United Exterior",
                        "解除 / 個別外装を使用",
                    ))
                    .clicked()
                {
                    *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
                    *bag.changed = true;
                }
            });
        });

        ui.add_space(3.0);
        ui.label(
            RichText::new(united_lock_tooltip(lang))
                .small()
                .color(GLASS_MUTED),
        );
    });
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
    fixture_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        draw_plot_and_surroundings_contents(ui, bag, state);

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);
        ui.label(
            RichText::new(lang.pick("일체형 외벽 프리셋", "United Exterior Wall", "一体型外装"))
                .small()
                .color(GLASS_MUTED),
        );
        if let Some(action) = draw_united_exterior_picker(ui, size, active_united, state, data) {
            match action {
                UnitedPickerAction::Apply(part_ids) => bag.fixtures.apply_united_parts(part_ids),
                UnitedPickerAction::Unequip => {
                    *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
                }
            }
            *bag.changed = true;
        }
        ui.add_space(4.0);
        if ui
            .small_button(lang.pick(
                "기본 외장 초기화",
                "Reset All Exterior Parts",
                "外装を初期設定にリセット",
            ))
            .clicked()
        {
            *bag.fixtures = default_exterior_for_bag(bag, data.catalog);
            *bag.changed = true;
        }
    });
}

fn draw_plot_and_surroundings_contents(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
) {
    let lang = state.ui_lang;
    let size = bag.shell.size;
    ui.label(
        RichText::new(lang.pick(
            "부지 · 입구 · 주변 환경",
            "Plot, Entrance & Surroundings",
            "土地・入り口・周辺環境",
        ))
        .strong(),
    );
    ui.add_space(3.0);

    let size_lbl = lang.pick("크기", "Size", "サイズ");
    let gate_lbl = lang.pick("입구 위치", "Entrance", "入り口位置");
    let avail_w = ui.available_width();
    let measured_lbl_w = measure_max_label_width(ui, &[size_lbl, gate_lbl]) + 4.0;
    let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
    let label_w = measured_lbl_w.min(avail_w * 0.44);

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
    ui.add_space(3.0);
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

    if is_ward {
        ui.label(
            RichText::new(lang.pick(
                "실제 주거 구역 모드에서는 선택 번지의 고유 입구가 적용됩니다.",
                "In Residential Ward mode, the chosen plot's native entrance is used.",
                "ハウジングエリアでは選択した番地固有の入り口が適用されます。",
            ))
            .small()
            .color(GLASS_MUTED),
        );
    } else {
        let ward_hint = exterior_entrance_ward_hint(lang, size, bag.entrance);
        if !ward_hint.is_empty() {
            ui.label(RichText::new(ward_hint).small().color(GLASS_MUTED));
        }
    }

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(2.0);
    draw_surroundings_section(ui, bag, state);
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
    let base = match lang {
        UiLanguage::Ko => format!("{plot_number}번지"),
        UiLanguage::En => format!("Plot #{plot_number}"),
        UiLanguage::Ja => format!("{plot_number}番地"),
    };
    match meta {
        Some(m) => format!("{base} ({})", house_size_short(m.size)),
        None => base,
    }
}

fn draw_surroundings_section(
    ui: &mut egui::Ui,
    bag: &mut ExteriorEditBag<'_>,
    state: &mut EditorUiState,
) {
    let lang = state.ui_lang;
    ui.label(
        RichText::new(lang.pick("주변 환경", "Surroundings", "周辺環境"))
            .small()
            .color(GLASS_MUTED),
    );
    let is_meadow = matches!(bag.surroundings, ExteriorSurroundings::MeadowStudio);
    let is_flat = matches!(bag.surroundings, ExteriorSurroundings::FlatStudio);
    let is_ward = matches!(bag.surroundings, ExteriorSurroundings::Ward { .. });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        if ui
            .selectable_label(
                is_meadow,
                lang.pick(
                    "초원 스튜디오 (기본)",
                    "Meadow Studio (Default)",
                    "草原スタジオ (標準)",
                ),
            )
            .clicked()
            && !is_meadow
        {
            bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
                ExteriorSurroundings::MeadowStudio,
            ));
        }
        if ui
            .selectable_label(
                is_flat,
                lang.pick("평지 스튜디오", "Flat Studio", "フラットスタジオ"),
            )
            .clicked()
            && !is_flat
        {
            bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
                ExteriorSurroundings::FlatStudio,
            ));
        }
        if ui
            .selectable_label(
                is_ward,
                lang.pick("실제 주거 구역", "Residential Ward", "ハウジングエリア"),
            )
            .clicked()
            && !is_ward
        {
            let district = bag.shell.district;
            let plot_number =
                default_ward_plot_for_size(&state.ward_plots_cache, district, bag.shell.size);
            bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
                ExteriorSurroundings::Ward {
                    district,
                    plot_number,
                },
            ));
        }
    });

    if let ExteriorSurroundings::Ward {
        district,
        plot_number,
    } = bag.surroundings
    {
        ui.add_space(3.0);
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
    let dist_lbl = lang.pick("구역", "District", "エリア");
    let plot_lbl = lang.pick("번지", "Plot", "番地");
    let avail_w = ui.available_width();
    let measured_lbl_w = measure_max_label_width(ui, &[dist_lbl, plot_lbl]) + 4.0;
    let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
    let label_w = measured_lbl_w.min(avail_w * 0.44);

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
    let mut next_plot = display_plot;
    draw_labeled_combo_row(ui, plot_lbl, label_w, stacked, |ui, combo_w| {
        egui::ComboBox::from_id_salt("mp_ext_ward_plot")
            .width(combo_w)
            .truncate()
            .selected_text(selected_plot_text)
            .show_ui(ui, |ui| {
                if !size_matching_plots.is_empty() {
                    for meta in &size_matching_plots {
                        let text = ward_plot_option_label(lang, meta.plot_number, Some(*meta));
                        ui.selectable_value(&mut next_plot, meta.plot_number, text);
                    }
                } else {
                    for num in 1..=60u8 {
                        let meta = cached_plots
                            .and_then(|plots| plots.iter().find(|p| p.plot_number == num))
                            .copied();
                        let text = ward_plot_option_label(lang, num, meta);
                        ui.selectable_value(&mut next_plot, num, text);
                    }
                }
            });
    });
    if next_plot != plot_number {
        bag.commands.push(EditorUiCommand::SetExteriorSurroundings(
            ExteriorSurroundings::Ward {
                district,
                plot_number: next_plot,
            },
        ));
    }
}

fn united_lock_tooltip(lang: UiLanguage) -> &'static str {
    lang.pick(
        "일체형 외벽이 적용 중일 때는 개별 외장 부품과 염색을 편집할 수 없습니다. '해제 / 개별 외장 사용'으로 해제하세요.",
        "Individual exterior parts and dyes are locked while a United Exterior is equipped. Click 'Unequip United Exterior' to edit parts separately.",
        "一体型外装の適用中は個別の外装パーツおよび染色を編集できません。「解除 / 個別外装を使用」で解除してください。",
    )
}

fn draw_united_lock_badge(ui: &mut egui::Ui, lang: UiLanguage) {
    let tip = united_lock_tooltip(lang);
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), egui::Sense::hover());
            paint_icon(ui.painter(), icon_rect, IconKind::Lock, GLASS_AMBER);
            ui.label(
                RichText::new(lang.pick("일체형 외벽 잠금", "United Locked", "一体型ロック"))
                    .small()
                    .color(GLASS_AMBER),
            );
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
    fixture_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick("건물 본체 외장", "Main Structure", "建物本体の外装")).strong(),
        );
        ui.add_space(3.0);

        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Roof,
                slot_kind: FixtureSlotKind::Roof,
                plot_size_filter: plot_size,
                label: lang.pick("지붕 (Roof)", "Roof", "屋根"),
                id_salt: "mp_ext_roof",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Wall,
                slot_kind: FixtureSlotKind::ExteriorWall,
                plot_size_filter: plot_size,
                label: lang.pick("외벽 (Walls)", "Exterior Walls", "外壁"),
                id_salt: "mp_ext_wall",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Window,
                slot_kind: FixtureSlotKind::ExteriorWindow,
                plot_size_filter: None,
                label: lang.pick("창문 (Windows)", "Windows", "窓"),
                id_salt: "mp_ext_window",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Door,
                slot_kind: FixtureSlotKind::ExteriorDoor,
                plot_size_filter: None,
                label: lang.pick("출입문 (Door)", "Door", "扉"),
                id_salt: "mp_ext_door",
            },
        ];

        for spec in parts {
            draw_exterior_part_row(ui, spec, fixtures, changed, state, data);
            ui.add_space(3.0);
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
    fixture_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick("장식 · 담장 외장", "Decor & Fence", "装飾・塀")).strong(),
        );
        ui.add_space(3.0);

        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::RoofDecor,
                slot_kind: FixtureSlotKind::RoofDeco,
                plot_size_filter: None,
                label: lang.pick("지붕 장식 (Roof Decor)", "Roof Decor", "屋根装飾"),
                id_salt: "mp_ext_roof_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::WallDecor,
                slot_kind: FixtureSlotKind::WallDeco,
                plot_size_filter: None,
                label: lang.pick("외벽 장식 (Wall Decor)", "Wall Decor", "外壁装飾"),
                id_salt: "mp_ext_wall_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Signboard,
                slot_kind: FixtureSlotKind::Placard,
                plot_size_filter: None,
                label: lang.pick("명패 / 간판 (Signboard)", "Signboard / Placard", "看板"),
                id_salt: "mp_ext_signboard",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Fence,
                slot_kind: FixtureSlotKind::Fence,
                plot_size_filter: None,
                label: lang.pick("담장 (Fence)", "Fence", "塀"),
                id_salt: "mp_ext_fence",
            },
        ];

        for spec in parts {
            draw_exterior_part_row(ui, spec, fixtures, changed, state, data);
            ui.add_space(3.0);
        }
    });
}

struct ExteriorPartRowSpec<'a> {
    ext_kind: ExteriorFixtureKind,
    slot_kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    label: &'a str,
    id_salt: &'a str,
}

fn draw_exterior_part_row(
    ui: &mut egui::Ui,
    spec: ExteriorPartRowSpec<'_>,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    ui.label(RichText::new(spec.label).small().color(GLASS_MUTED));
    let mut part_id = fixtures.part_id(spec.ext_kind);
    let mut part_stain = fixtures.part_stain(spec.ext_kind);
    let stain_salt = format!("{}_stain", spec.id_salt);
    if draw_fixture_picker_filtered(
        ui,
        FixturePickerSpec {
            id_salt: spec.id_salt,
            kind: spec.slot_kind,
            plot_size_filter: spec.plot_size_filter,
            lang,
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
    let lang = state.ui_lang;
    let popup_id = ui.make_persistent_id("mp_ext_united_picker");
    let plot_size = ExteriorEntrance::plot_size_index(size);
    let prompt_text = lang.pick(
        "일체형 외벽 선택 적용...",
        "Apply united exterior set...",
        "一体型外装を選択適用...",
    );

    let font_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0);
    let btn_h = (font_sz + 8.0).round().max(20.0);
    let row_h = (font_sz + 10.0).round().max(22.0);
    let icon_side = (row_h - 4.0).clamp(18.0, 24.0);

    let resp = if let Some((active_name, active_icon)) = active_united {
        ui.horizontal(|ui| {
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                active_icon,
                Vec2::splat(btn_h),
            );
            let btn_w = ui.available_width().max(48.0);
            dropdown_box_button(ui, active_name, Vec2::new(btn_w, btn_h), prompt_text)
        })
        .inner
    } else {
        let btn_w = ui.available_width().max(64.0);
        dropdown_box_button(ui, prompt_text, Vec2::new(btn_w, btn_h), prompt_text)
    };
    if resp.clicked() {
        state.fixtures.picker_search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut action: Option<UnitedPickerAction> = None;
    let popup_spec = UnitedPopupSpec {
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
        plot_size,
        has_active_united,
        row_h,
        icon_side,
    } = spec;
    ui.set_min_width(240.0);
    ui.add(
        egui::TextEdit::singleline(search)
            .desired_width(230.0)
            .hint_text(lang.pick(
                "일체형 외벽 검색...",
                "Search united exteriors...",
                "一体型外装を検索...",
            )),
    );
    ui.add_space(4.0);
    if ui
        .selectable_label(
            !has_active_united,
            lang.pick(
                "사용 안 함 (개별 외장)",
                "None (Individual Parts)",
                "解除 (個別外装)",
            ),
        )
        .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        return has_active_united.then_some(UnitedPickerAction::Unequip);
    }

    let Some(cat) = data.catalog else {
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "카탈로그 로딩 중...",
                "Loading catalog...",
                "カタログ読込中...",
            ),
        );
        return None;
    };
    let q = fold_text(search);
    let filtered: Vec<&FixtureEntry> = cat
        .fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .filter(|f| plot_size.is_none() || f.plot_size.is_none() || f.plot_size == plot_size)
        .filter(|f| {
            let id_str = f.fixture_id.to_string();
            matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
        })
        .collect();

    let mut picked: Option<UnitedPickerAction> = None;
    egui::ScrollArea::vertical()
        .id_salt("mp_ext_united_scroll")
        .max_height(240.0)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, filtered.len(), |ui, range| {
            for entry in &filtered[range] {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), row_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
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
