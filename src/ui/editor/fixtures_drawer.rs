use std::sync::Arc;

use egui::{PopupCloseBehavior, RichText, Vec2};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{FixtureSlotKind, renovation_row_size};
use crate::db::StoredHouseInterior;
use crate::editor::document::EstateShellConfig;
use crate::i18n::UiLanguage;
use crate::scene::ids::{HouseSize, ZoneScope};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_square_popover};
use super::icons::dropdown_box_button;
use super::theme::{self, Thumb};
use super::{
    ALL_DISTRICTS, EditorUiCommand, EditorUiContext, EditorUiState, FixtureFloorTab, GLASS_MUTED,
    district_label, draw_icon_tile, house_size_label, matches_folded_query,
};

pub(crate) const THREE_COL_FIXTURES_THRESHOLD: f32 = 960.0;
pub(crate) const TWO_COL_FIXTURES_THRESHOLD: f32 = 580.0;
const FIXTURES_COL_GAP: f32 = theme::sp::L;
pub(super) const FIXTURE_LABEL_MAX_RATIO: f32 = 0.42;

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
    let lang = state.ui_lang;
    let is_exterior = data.session.active_scope() == ZoneScope::Exterior;
    if ui.available_width() < TWO_COL_FIXTURES_THRESHOLD {
        let heading = if is_exterior {
            lang.pick("외장재 · 마당 입구", "Exterior & Entrance", "外装・入り口")
        } else {
            lang.pick(
                "내장재 · 내장 스타일",
                "Fixtures & Interior Design",
                "内装・内装のリフォーム",
            )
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
        commands.push(EditorUiCommand::SetInteriorFixtures {
            fixtures: Box::new(fixtures),
        });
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

pub(super) fn draw_column_slot(
    ui: &mut egui::Ui,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            add_contents(ui);
        },
    );
}

pub(super) fn measure_max_label_width(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let font_id = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(14.0));
    labels
        .iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap((*s).to_owned(), font_id.clone(), super::GLASS_TEXT)
                .size()
                .x
                .ceil()
        })
        .fold(0.0f32, f32::max)
}

pub(super) fn compute_fixture_label_width(ui: &egui::Ui, labels: &[&str], avail_w: f32) -> f32 {
    let measured = measure_max_label_width(ui, labels) + theme::sp::S;
    measured.min((avail_w * FIXTURE_LABEL_MAX_RATIO).max(24.0))
}

pub(super) fn draw_labeled_combo_row(
    ui: &mut egui::Ui,
    label: &str,
    label_w: f32,
    stacked: bool,
    draw_combo: impl FnOnce(&mut egui::Ui, f32),
) {
    let avail_w = ui.available_width();
    let gap = theme::sp::M;
    if stacked {
        ui.label(RichText::new(label).small().color(GLASS_MUTED));
        draw_combo(ui, avail_w.max(80.0));
    } else {
        let combo_w = (avail_w - label_w - gap).max(80.0);
        let row_h = theme::control_h(ui);
        ui.allocate_ui_with_layout(
            Vec2::new(avail_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(label_w, row_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(label).color(theme::GLASS_TEXT_DIM))
                                .truncate(),
                        );
                    },
                );
                draw_combo(ui, combo_w);
            },
        );
    }
}

fn draw_shell_and_renovation_section(
    ui: &mut egui::Ui,
    shell: &EstateShellConfig,
    catalog: Option<&HousingCatalog>,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "하우징 구조 · 내장 스타일",
                "House Shell & Interior Design",
                "ハウス構造・内装のリフォーム",
            ),
            |_| {},
        );
        ui.add_space(theme::sp::XS + 1.0);

        let size_lbl = lang.pick("크기", "Size", "サイズ");
        let dist_lbl = lang.pick("구역", "District", "エリア");
        let reno_lbl = lang.pick("내장 스타일", "Interior Design", "内装のリフォーム");
        let avail_w = ui.available_width();
        let measured_lbl_w = measure_max_label_width(ui, &[size_lbl, dist_lbl, reno_lbl]) + 4.0;
        let stacked = avail_w < measured_lbl_w + 8.0 + 120.0;
        let label_w = compute_fixture_label_width(ui, &[size_lbl, dist_lbl, reno_lbl], avail_w);

        let mut next_size = shell.size;
        let mut next_district = shell.district;

        draw_labeled_combo_row(ui, size_lbl, label_w, stacked, |ui, combo_w| {
            egui::ComboBox::from_id_salt("mp_fix_size")
                .width(combo_w)
                .truncate()
                .selected_text(house_size_label(lang, next_size))
                .show_ui(ui, |ui| {
                    for size in HouseSize::ALL {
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

        if next_size != shell.size {
            state.pending_size_change = Some((next_size, shell.district));
        } else if next_district != shell.district {
            commands.push(EditorUiCommand::SetShellSizeDistrict {
                size: shell.size,
                district: next_district,
            });
        }

        ui.add_space(theme::sp::XS + 1.0);
        if shell.size.is_single_room() {
            ui.colored_label(
                GLASS_MUTED,
                lang.pick(
                    "아파트 / 개인실은 단일 실내 구조를 사용합니다 (내장 스타일 변경 미적용).",
                    "Apartments and FC rooms use a single-room interior (no interior design change).",
                    "アパルトメント・個室は単一室構造のため内装のリフォーム非対応です。",
                ),
            );
            return;
        }

        let mut reno_id = shell.renovation_row_id;
        let selected_label = renovation_label(reno_id, catalog, lang);
        let default_label = lang.pick(
            "0: 구역 기본 구조",
            "0: District Default",
            "0: エリア標準構造",
        );
        let fallback_prefix = lang.pick("내장 스타일", "Interior Design", "内装スタイル");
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
                            if ui
                                .selectable_value(
                                    &mut reno_id,
                                    id,
                                    format!("{fallback_prefix} #{id}"),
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
            commands.push(EditorUiCommand::SetRenovation {
                renovation_row_id: reno_id,
            });
        }
    });
}

fn renovation_label(row_id: u16, catalog: Option<&HousingCatalog>, lang: UiLanguage) -> String {
    if row_id == 0 {
        return lang
            .pick(
                "0: 구역 기본 구조",
                "0: District Default",
                "0: エリア標準構造",
            )
            .to_owned();
    }
    let fallback_prefix = lang.pick("내장 스타일", "Interior Design", "内装スタイル");
    catalog
        .and_then(|c| c.renovations.iter().find(|r| r.row_id == row_id))
        .map(|r| format!("{}: {}", r.row_id, r.name))
        .unwrap_or_else(|| format!("{fallback_prefix} #{row_id}"))
}

fn draw_window_door_section(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseInterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("창문 · 출입문", "Windows & Doors", "窓・ドア"),
            |_| {},
        );
        if size.is_single_room() {
            ui.colored_label(
                GLASS_MUTED,
                lang.pick(
                    "아파트 / 개인실은 창문·출입문 스타일 변경을 지원하지 않습니다.",
                    "Apartments and FC rooms do not support window or door style changes.",
                    "アパルトメント・個室は窓・ドアのスタイル変更非対応です。",
                ),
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
                match lang {
                    UiLanguage::Ko => format!(
                        "일체형 외장재({united_name}) 적용 중에는 창문·출입문 스타일과 염색이 외장재에 고정됩니다."
                    ),
                    UiLanguage::En => format!(
                        "Window and door styles and dye are locked to the equipped united exterior ({united_name})."
                    ),
                    UiLanguage::Ja => format!(
                        "一体型外装（{united_name}）適用中は窓・ドアのスタイルと染色が外装に固定されます。"
                    ),
                },
            );
            return;
        }
        ui.add_space(theme::sp::XS + 1.0);

        let win_lbl = lang.pick("창문", "Window", "窓");
        let door_lbl = lang.pick("문", "Door", "扉");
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
                tooltip: lang.pick("창문", "Window", "窓"),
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
                tooltip: lang.pick("문", "Door", "扉"),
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
    let lang = state.ui_lang;
    let available_floors = floors_for_size(size);
    if !available_floors.contains(&state.fixtures.floor_tab) {
        state.fixtures.floor_tab = FixtureFloorTab::Ground;
    }

    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "층별 벽지 · 바닥 · 조명",
                "Floor Walls, Flooring & Lighting",
                "階別の壁紙・床・照明",
            ),
            |_| {},
        );
        ui.add_space(theme::sp::XS + 1.0);
        let floor_items: Vec<(FixtureFloorTab, &str, &str)> = available_floors
            .iter()
            .map(|&floor| {
                let lbl = floor_tab_label(floor);
                (floor, lbl, "")
            })
            .collect();
        theme::segmented(ui, &mut state.fixtures.floor_tab, &floor_items);
        ui.add_space(theme::sp::XS + 1.0);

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

        let wall_lbl = lang.pick("내벽", "Interior Wall", "内壁");
        let floor_lbl = lang.pick("바닥", "Flooring", "床");
        let chand_lbl = lang.pick("천장 조명", "Ceiling Light", "天井照明");
        let grand_lbl = lang.pick("대형 샹들리에", "Grand Light", "大広間照明");
        let avail_w = ui.available_width();
        let label_w = if size == HouseSize::Large {
            compute_fixture_label_width(ui, &[wall_lbl, floor_lbl, chand_lbl, grand_lbl], avail_w)
        } else {
            compute_fixture_label_width(ui, &[wall_lbl, floor_lbl, chand_lbl], avail_w)
        };

        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt: "mp_fix_wall",
                    kind: FixtureSlotKind::InteriorWall,
                    plot_size_filter: None,
                    lang,
                },
                label: wall_lbl,
                tooltip: lang.pick("내벽", "Interior Wall", "内壁"),
                label_w,
            },
            wall,
            None,
            state,
            data,
        ) {
            *changed = true;
        }

        ui.add_space(theme::sp::XS + 1.0);
        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt: "mp_fix_floor",
                    kind: FixtureSlotKind::InteriorFloor,
                    plot_size_filter: None,
                    lang,
                },
                label: floor_lbl,
                tooltip: lang.pick("바닥", "Flooring", "床"),
                label_w,
            },
            floor_id,
            None,
            state,
            data,
        ) {
            *changed = true;
        }

        ui.add_space(theme::sp::XS + 1.0);
        if draw_fixture_slot_row(
            ui,
            FixtureSlotRowSpec {
                picker: FixturePickerSpec {
                    id_salt: "mp_fix_chandelier",
                    kind: FixtureSlotKind::Chandelier,
                    plot_size_filter: None,
                    lang,
                },
                label: chand_lbl,
                tooltip: lang.pick("천장 조명", "Ceiling Light", "天井照明"),
                label_w,
            },
            chandelier,
            None,
            state,
            data,
        ) {
            *changed = true;
        }

        if size == HouseSize::Large {
            theme::hairline(ui);
            if draw_fixture_slot_row(
                ui,
                FixtureSlotRowSpec {
                    picker: FixturePickerSpec {
                        id_salt: "mp_fix_grand_chandelier",
                        kind: FixtureSlotKind::Chandelier,
                        plot_size_filter: None,
                        lang,
                    },
                    label: grand_lbl,
                    tooltip: lang.pick(
                        "중앙 홀 대형 샹들리에 (Large 전용)",
                        "Grand Hall Chandelier (Large only)",
                        "大広間シャンデリア (Lサイズ専用)",
                    ),
                    label_w,
                },
                &mut fixtures.grand_chandelier,
                None,
                state,
                data,
            ) {
                *changed = true;
            }
        }
    });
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

pub(super) struct FixturePickerSpec<'a> {
    pub id_salt: &'a str,
    pub kind: FixtureSlotKind,
    pub plot_size_filter: Option<u8>,
    pub lang: UiLanguage,
}

pub(super) struct InlineDyeSlot<'a> {
    pub stain_salt: &'a str,
    pub stain: &'a mut u8,
    pub search_slot: DyeSearchSlot,
}

pub(super) struct FixtureSlotRowSpec<'a> {
    pub picker: FixturePickerSpec<'a>,
    pub label: &'a str,
    pub tooltip: &'a str,
    pub label_w: f32,
}

#[derive(Clone, PartialEq, Eq)]
struct FixturePickerCacheKey {
    kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    catalog_len: usize,
    lang: ExhLang,
    query: String,
}

#[derive(Clone)]
struct FixturePickerCache {
    key: FixturePickerCacheKey,
    indices: Arc<Vec<usize>>,
}

pub(super) fn cached_filtered_fixture_indices(
    ui: &egui::Ui,
    cache_id: egui::Id,
    catalog: &HousingCatalog,
    kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    search: &str,
) -> Arc<Vec<usize>> {
    let key = FixturePickerCacheKey {
        kind,
        plot_size_filter,
        catalog_len: catalog.fixtures.len(),
        lang: catalog.active_lang,
        query: search.to_owned(),
    };
    if let Some(hit) = ui.data(|d| {
        d.get_temp::<FixturePickerCache>(cache_id)
            .filter(|c| c.key == key)
            .map(|c| c.indices)
    }) {
        return hit;
    }
    let q = fold_text(search);
    let indices = Arc::new(
        catalog
            .fixtures
            .iter()
            .enumerate()
            .filter(|(_, f)| f.kind == kind)
            .filter(|(_, f)| {
                plot_size_filter.is_none()
                    || f.plot_size.is_none()
                    || f.plot_size == plot_size_filter
            })
            .filter(|(_, f)| {
                if q.is_empty() {
                    true
                } else {
                    let id_str = f.fixture_id.to_string();
                    matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
                }
            })
            .map(|(idx, _)| idx)
            .collect(),
    );
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            FixturePickerCache {
                key,
                indices: Arc::clone(&indices),
            },
        );
    });
    indices
}

pub(super) fn draw_fixture_slot_row(
    ui: &mut egui::Ui,
    spec: FixtureSlotRowSpec<'_>,
    current_id: &mut u32,
    inline_dye: Option<InlineDyeSlot<'_>>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let FixtureSlotRowSpec {
        picker,
        label,
        tooltip,
        label_w,
    } = spec;
    let FixturePickerSpec {
        id_salt,
        kind,
        plot_size_filter,
        lang,
    } = picker;
    let popup_id = ui.make_persistent_id(id_salt);
    let default_lbl = lang.pick("기본값 (0)", "Default (0)", "初期設定 (0)");
    let current_entry = data.catalog.and_then(|c| {
        c.fixtures_by_kind(kind)
            .find(|f| f.fixture_id == *current_id)
    });
    let current_name = current_entry.map(|f| f.name.clone()).unwrap_or_else(|| {
        if *current_id == 0 {
            default_lbl.to_owned()
        } else {
            format!(
                "{} #{}",
                lang.pick("부품", "Fixture", "パーツ"),
                *current_id
            )
        }
    });
    let current_icon = current_entry.map(|f| f.icon_id).unwrap_or(0);

    let ctrl_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);
    let gap = theme::sp::S;
    let avail_w = ui.available_width();
    let icon_reserve = ctrl_h + gap;
    let dye_reserve = if inline_dye.is_some() {
        ctrl_h + gap
    } else {
        0.0
    };
    let max_lbl_w = (avail_w - icon_reserve - dye_reserve - gap - 56.0)
        .max(24.0)
        .min((avail_w * FIXTURE_LABEL_MAX_RATIO).max(24.0));
    let eff_lbl_w = label_w.min(max_lbl_w).max(24.0);
    let dropdown_w = (avail_w - icon_reserve - eff_lbl_w - gap - dye_reserve).max(48.0);
    let pick_tip = lang.pick("부품 선택", "Select fixture", "パーツを選択");

    let mut dye_changed = false;
    let mut trigger_clicked = false;
    let trigger_resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                current_icon,
                Vec2::splat(ctrl_h),
            );
            ui.allocate_ui_with_layout(
                Vec2::new(eff_lbl_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let lbl = ui.add(
                        egui::Label::new(RichText::new(label).color(theme::GLASS_TEXT_DIM))
                            .truncate(),
                    );
                    if !tooltip.is_empty() {
                        lbl.on_hover_text(tooltip);
                    }
                },
            );
            let resp =
                dropdown_box_button(ui, &current_name, Vec2::new(dropdown_w, ctrl_h), pick_tip);
            if resp.clicked() {
                trigger_clicked = true;
            }
            if let Some(dye) = inline_dye {
                let dye_env = DyePickerEnv {
                    catalog: data.catalog,
                };
                if let Some(next_stain) = draw_stain_swatch_square_popover(
                    ui,
                    dye.stain_salt,
                    *dye.stain,
                    ctrl_h,
                    dye.search_slot,
                    state,
                    &dye_env,
                ) && next_stain != *dye.stain
                {
                    *dye.stain = next_stain;
                    dye_changed = true;
                }
            }
            resp
        })
        .inner;

    if trigger_clicked {
        state.fixtures.picker_search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut changed = false;
    let popup_ctx = FixturePopupCtx {
        id_salt,
        popup_id,
        kind,
        plot_size_filter,
        lang,
        default_lbl,
        row_h,
        icon_side,
    };
    egui::popup_below_widget(
        ui,
        popup_id,
        &trigger_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            changed = draw_fixture_picker_popup_contents(
                ui,
                popup_ctx,
                current_id,
                &mut state.fixtures.picker_search,
                data,
            );
        },
    );
    changed || dye_changed
}

struct FixturePopupCtx<'a> {
    id_salt: &'a str,
    popup_id: egui::Id,
    kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    lang: UiLanguage,
    default_lbl: &'a str,
    row_h: f32,
    icon_side: f32,
}

fn draw_fixture_picker_popup_contents(
    ui: &mut egui::Ui,
    ctx: FixturePopupCtx<'_>,
    current_id: &mut u32,
    search: &mut String,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let FixturePopupCtx {
        id_salt,
        popup_id,
        kind,
        plot_size_filter,
        lang,
        default_lbl,
        row_h,
        icon_side,
    } = ctx;
    ui.set_min_width(250.0);
    ui.add(
        egui::TextEdit::singleline(search)
            .desired_width(240.0)
            .hint_text(lang.pick("검색...", "Search...", "検索...")),
    );
    ui.add_space(theme::sp::S);
    if ui.selectable_label(*current_id == 0, default_lbl).clicked() {
        *current_id = 0;
        ui.memory_mut(|m| m.close_popup());
        return true;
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
        return false;
    };
    let filtered = cached_filtered_fixture_indices(
        ui,
        popup_id.with("cache"),
        cat,
        kind,
        plot_size_filter,
        search,
    );

    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme::sp::XS + 1.0;
        theme::VScroll::new((id_salt, "scroll"))
            .max_height(260.0)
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
                            if ui
                                .selectable_label(
                                    *current_id == entry.fixture_id,
                                    format!("{} (#{})", entry.name, entry.fixture_id),
                                )
                                .clicked()
                            {
                                *current_id = entry.fixture_id;
                                changed = true;
                                ui.memory_mut(|m| m.close_popup());
                            }
                        },
                    );
                }
            });
    });
    changed
}
