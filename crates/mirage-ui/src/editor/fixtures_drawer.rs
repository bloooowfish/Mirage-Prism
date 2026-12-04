use crate::catalog::HousingCatalog;
use crate::catalog::types::{FixtureSlotKind, renovation_row_size};
use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::i18n::UiLanguage;
use crate::model::StoredHouseInterior;
use mirage_housing::editor::document::EstateShellConfig;

use super::dye_picker::DyeSearchSlot;
use super::fixtures_shared::{
    FixturePickerSpec, FixtureSlotRowSpec, InlineDyeSlot, compute_fixture_label_width,
    draw_column_slot, draw_fixture_slot_row, draw_labeled_combo_row,
};
pub(crate) use super::fixtures_shared::{THREE_COL_FIXTURES_THRESHOLD, TWO_COL_FIXTURES_THRESHOLD};
use super::theme;
use super::{
    ALL_DISTRICTS, AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, FixtureFloorTab,
    GLASS_MUTED, district_label, house_size_label,
};

const FIXTURES_COL_GAP: f32 = theme::sp::L;

struct FixturesEditBag<'a> {
    shell: &'a EstateShellConfig,
    fixtures: &'a mut StoredHouseInterior,
    changed: &'a mut bool,
    commands: &'a mut Vec<EditorUiCommand>,
}

pub fn draw_fixtures_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    theme::VScroll::new("mp_fixtures_scroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            draw_fixtures_contents(ui, state, data, commands);
        });
}

pub(crate) fn draw_fixtures_contents(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let is_exterior = data.session.active_scope() == ZoneScope::Exterior;
    if ui.available_width() < TWO_COL_FIXTURES_THRESHOLD {
        let heading = if is_exterior {
            lang.t("fixtures.heading_exterior")
        } else {
            lang.t("fixtures.heading_interior")
        };
        ui.strong(heading);
        theme::hairline(ui);
    }

    if is_exterior {
        super::exterior_fixtures::draw_exterior_fixtures_contents(ui, state, data, commands);
        return;
    }

    let shell = data.session.document.shell.clone();
    let mut fixtures = data.session.document.interior.fixtures.clone();
    let mut fixtures_changed = false;

    let avail_w = ui.available_width();
    ui.spacing_mut().item_spacing.y = 3.0;
    let mut bag = FixturesEditBag {
        shell: &shell,
        fixtures: &mut fixtures,
        changed: &mut fixtures_changed,
        commands,
    };
    if avail_w >= THREE_COL_FIXTURES_THRESHOLD {
        draw_fixtures_three_col(ui, avail_w, &mut bag, state, data);
    } else if avail_w >= TWO_COL_FIXTURES_THRESHOLD {
        draw_fixtures_two_col(ui, avail_w, &mut bag, state, data);
    } else {
        draw_fixtures_one_col(ui, &mut bag, state, data);
    }

    if fixtures_changed {
        commands.push(
            AppearanceCmd::SetInteriorFixtures {
                fixtures: Box::new(fixtures),
            }
            .into(),
        );
    }
}

fn draw_fixtures_three_col(
    ui: &mut egui::Ui,
    avail_w: f32,
    bag: &mut FixturesEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let col_w = ((avail_w - FIXTURES_COL_GAP * 2.0) / 3.0).floor().max(80.0);
    let col3_w = (avail_w - FIXTURES_COL_GAP * 2.0 - col_w * 2.0).max(80.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = FIXTURES_COL_GAP;
        draw_column_slot(ui, col_w, |ui| {
            draw_shell_and_renovation_section(ui, bag.shell, data.catalog, state, bag.commands);
        });
        draw_column_slot(ui, col_w, |ui| {
            draw_window_door_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
        draw_column_slot(ui, col3_w, |ui| {
            draw_floor_fixtures_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
    });
}

fn draw_fixtures_two_col(
    ui: &mut egui::Ui,
    avail_w: f32,
    bag: &mut FixturesEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let col_w = ((avail_w - FIXTURES_COL_GAP) / 2.0).floor().max(80.0);
    let col2_w = (avail_w - FIXTURES_COL_GAP - col_w).max(80.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = FIXTURES_COL_GAP;
        draw_column_slot(ui, col_w, |ui| {
            draw_shell_and_renovation_section(ui, bag.shell, data.catalog, state, bag.commands);
            ui.add_space(4.0);
            draw_window_door_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
        draw_column_slot(ui, col2_w, |ui| {
            draw_floor_fixtures_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
        });
    });
}

fn draw_fixtures_one_col(
    ui: &mut egui::Ui,
    bag: &mut FixturesEditBag<'_>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    draw_shell_and_renovation_section(ui, bag.shell, data.catalog, state, bag.commands);
    ui.add_space(4.0);
    draw_window_door_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
    ui.add_space(4.0);
    draw_floor_fixtures_section(ui, bag.shell.size, bag.fixtures, bag.changed, state, data);
}

fn draw_shell_and_renovation_section(
    ui: &mut egui::Ui,
    shell: &EstateShellConfig,
    catalog: Option<&HousingCatalog>,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("fixtures.shell_section_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);

        let size_lbl = lang.t("fixtures.size_label");
        let dist_lbl = lang.t("fixtures.district_label");
        let reno_lbl = lang.t("fixtures.renovation_label");
        let avail_w = ui.available_width();
        let measured_lbl_w =
            theme::measure_max_label_width(ui, &[size_lbl, dist_lbl, reno_lbl]) + 4.0;
        let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
        let label_w = compute_fixture_label_width(ui, &[size_lbl, dist_lbl, reno_lbl], avail_w);

        let current_ui_size = shell.size.canonical_ui();
        let mut next_size = current_ui_size;
        let mut next_district = shell.district;

        draw_labeled_combo_row(ui, size_lbl, label_w, stacked, |ui, combo_w| {
            egui::ComboBox::from_id_salt("mp_fix_size")
                .width(combo_w)
                .truncate()
                .selected_text(house_size_label(lang, next_size))
                .show_ui(ui, |ui| {
                    for size in HouseSize::UI_ALL {
                        ui.selectable_value(&mut next_size, size, house_size_label(lang, size));
                    }
                });
        });
        ui.add_space(theme::sp::XS + 1.0);

        draw_labeled_combo_row(ui, dist_lbl, label_w, stacked, |ui, combo_w| {
            egui::ComboBox::from_id_salt("mp_fix_dist")
                .width(combo_w)
                .truncate()
                .selected_text(district_label(lang, next_district))
                .show_ui(ui, |ui| {
                    for dist in ALL_DISTRICTS {
                        ui.selectable_value(&mut next_district, dist, district_label(lang, dist));
                    }
                });
        });

        if next_size != current_ui_size {
            state.modals.pending_size_change = Some((next_size, shell.district));
        } else if next_district != shell.district {
            commands.push(
                AppearanceCmd::SetShellSizeDistrict {
                    size: shell.size,
                    district: next_district,
                }
                .into(),
            );
        }

        ui.add_space(theme::sp::XS + 1.0);
        if shell.size.is_single_room() {
            ui.colored_label(
                GLASS_MUTED,
                lang.t("fixtures.single_room_renovation_notice"),
            );
            return;
        }

        let mut reno_id = shell.renovation_row_id;
        let selected_label = renovation_label(reno_id, catalog, lang);
        let default_label = lang.t("fixtures.renovation_default");
        let mut reno_changed = false;
        draw_labeled_combo_row(ui, reno_lbl, label_w, stacked, |ui, combo_w| {
            egui::ComboBox::from_id_salt("mp_fix_renovation")
                .width(combo_w)
                .truncate()
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut reno_id, 0, default_label)
                        .changed()
                    {
                        reno_changed = true;
                    }
                    if let Some(cat) = catalog {
                        for r in cat.renovations_for_size(shell.size) {
                            if ui
                                .selectable_value(
                                    &mut reno_id,
                                    r.row_id,
                                    format!("{}: {}", r.row_id, r.name),
                                )
                                .changed()
                            {
                                reno_changed = true;
                            }
                        }
                    } else {
                        for id in
                            (1..=21u16).filter(|&id| renovation_row_size(id) == Some(shell.size))
                        {
                            let id_str = id.to_string();
                            if ui
                                .selectable_value(
                                    &mut reno_id,
                                    id,
                                    lang.tf("fixtures.renovation_fallback", &[("id", &id_str)]),
                                )
                                .changed()
                            {
                                reno_changed = true;
                            }
                        }
                    }
                });
        });
        if reno_changed && reno_id != shell.renovation_row_id {
            commands.push(
                AppearanceCmd::SetRenovation {
                    renovation_row_id: reno_id,
                }
                .into(),
            );
        }
    });
}

fn renovation_label(row_id: u16, catalog: Option<&HousingCatalog>, lang: UiLanguage) -> String {
    if row_id == 0 {
        return lang.t("fixtures.renovation_default").to_owned();
    }
    catalog
        .and_then(|c| c.renovations.iter().find(|r| r.row_id == row_id))
        .map(|r| format!("{}: {}", r.row_id, r.name))
        .unwrap_or_else(|| {
            let id_str = row_id.to_string();
            lang.tf("fixtures.renovation_fallback", &[("id", &id_str)])
        })
}

fn draw_window_door_section(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseInterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("fixtures.window_door_title"), |_| {});
        if size.is_single_room() {
            ui.colored_label(
                GLASS_MUTED,
                lang.t("fixtures.single_room_window_door_notice"),
            );
            return;
        }
        let active_united = data
            .catalog
            .zip(data.session.document.exterior.as_ref())
            .and_then(|(cat, ext)| cat.active_united_exterior(&ext.fixtures, size))
            .map(|u| u.name.clone());
        if let Some(united_name) = active_united {
            ui.add_space(theme::sp::XS + 1.0);
            ui.colored_label(
                GLASS_MUTED,
                lang.tf("fixtures.united_locked_notice", &[("name", &united_name)]),
            );
            return;
        }
        ui.add_space(theme::sp::XS + 1.0);

        let win_lbl = lang.t("fixtures.slot_window");
        let door_lbl = lang.t("fixtures.slot_door");
        let label_w = compute_fixture_label_width(ui, &[win_lbl, door_lbl], ui.available_width());

        let mut win_id = u32::from(fixtures.window_style);
        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt: "mp_fix_window",
                    kind: FixtureSlotKind::InteriorWindow,
                    plot_size_filter: None,
                    lang,
                },
                label: win_lbl,
                tooltip: win_lbl,
                label_w,
            },
            &mut win_id,
            Some(InlineDyeSlot {
                stain_salt: "mp_fix_window_stain",
                stain: &mut fixtures.window_stain,
                search_slot: DyeSearchSlot::FixtureWindow,
            }),
            state,
            data,
        ) {
            fixtures.window_style = win_id as u16;
            *changed = true;
        }

        ui.add_space(theme::sp::XS + 1.0);
        let mut door_id = u32::from(fixtures.door_style);
        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt: "mp_fix_door",
                    kind: FixtureSlotKind::InteriorDoor,
                    plot_size_filter: None,
                    lang,
                },
                label: door_lbl,
                tooltip: door_lbl,
                label_w,
            },
            &mut door_id,
            Some(InlineDyeSlot {
                stain_salt: "mp_fix_door_stain",
                stain: &mut fixtures.door_stain,
                search_slot: DyeSearchSlot::FixtureDoor,
            }),
            state,
            data,
        ) {
            fixtures.door_style = door_id as u16;
            *changed = true;
        }
    });
}

fn draw_floor_fixtures_section(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseInterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    let available_floors = floors_for_size(size);
    if !available_floors.contains(&state.fixtures.floor_tab) {
        state.fixtures.floor_tab = FixtureFloorTab::Ground;
    }

    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("fixtures.floor_section_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);
        let floor_items: Vec<(FixtureFloorTab, &str, &str)> = available_floors
            .iter()
            .map(|&floor| (floor, floor_tab_label(floor), ""))
            .collect();
        theme::segmented(ui, &mut state.fixtures.floor_tab, &floor_items);
        ui.add_space(theme::sp::XS + 1.0);

        draw_floor_slot_rows(ui, size, fixtures, changed, state, data, lang);
    });
}

fn draw_floor_slot_rows(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseInterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    lang: UiLanguage,
) {
    let (wall, floor_id, chandelier) = match state.fixtures.floor_tab {
        FixtureFloorTab::Ground => (
            &mut fixtures.ground_walls,
            &mut fixtures.ground_floor,
            &mut fixtures.ground_chandelier,
        ),
        FixtureFloorTab::Top => (
            &mut fixtures.top_walls,
            &mut fixtures.top_floor,
            &mut fixtures.top_chandelier,
        ),
        FixtureFloorTab::Cellar => (
            &mut fixtures.cellar_walls,
            &mut fixtures.cellar_floor,
            &mut fixtures.cellar_chandelier,
        ),
    };

    let wall_lbl = lang.t("fixtures.slot_wall");
    let floor_lbl = lang.t("fixtures.slot_floor");
    let chand_lbl = lang.t("fixtures.slot_ceiling_light");
    let grand_lbl = lang.t("fixtures.slot_grand_light");
    let avail_w = ui.available_width();
    let label_w = if size == HouseSize::Large {
        compute_fixture_label_width(ui, &[wall_lbl, floor_lbl, chand_lbl, grand_lbl], avail_w)
    } else {
        compute_fixture_label_width(ui, &[wall_lbl, floor_lbl, chand_lbl], avail_w)
    };

    let mut draw_row = |ui: &mut egui::Ui, id_salt, kind, label, tooltip, target: &mut u32| {
        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt,
                    kind,
                    plot_size_filter: None,
                    lang,
                },
                label,
                tooltip,
                label_w,
            },
            target,
            None,
            state,
            data,
        ) {
            *changed = true;
        }
    };

    draw_row(
        ui,
        "mp_fix_wall",
        FixtureSlotKind::InteriorWall,
        wall_lbl,
        wall_lbl,
        wall,
    );
    ui.add_space(theme::sp::XS + 1.0);
    draw_row(
        ui,
        "mp_fix_floor",
        FixtureSlotKind::InteriorFloor,
        floor_lbl,
        floor_lbl,
        floor_id,
    );
    ui.add_space(theme::sp::XS + 1.0);
    draw_row(
        ui,
        "mp_fix_chandelier",
        FixtureSlotKind::Chandelier,
        chand_lbl,
        chand_lbl,
        chandelier,
    );

    if size == HouseSize::Large {
        theme::hairline(ui);
        draw_row(
            ui,
            "mp_fix_grand_chandelier",
            FixtureSlotKind::Chandelier,
            grand_lbl,
            lang.t("fixtures.slot_grand_light_tip"),
            &mut fixtures.grand_chandelier,
        );
    }
}

pub fn floors_for_size(size: HouseSize) -> &'static [FixtureFloorTab] {
    match size {
        HouseSize::Apartment | HouseSize::FcRoom => &[FixtureFloorTab::Ground],
        HouseSize::Small => &[FixtureFloorTab::Ground, FixtureFloorTab::Cellar],
        HouseSize::Medium | HouseSize::Large => &[
            FixtureFloorTab::Ground,
            FixtureFloorTab::Top,
            FixtureFloorTab::Cellar,
        ],
    }
}

fn floor_tab_label(floor: FixtureFloorTab) -> &'static str {
    match floor {
        FixtureFloorTab::Ground => "1F",
        FixtureFloorTab::Top => "2F",
        FixtureFloorTab::Cellar => "B1",
    }
}
