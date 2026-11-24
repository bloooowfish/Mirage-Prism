use egui::{PopupCloseBehavior, RichText, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{FixtureEntry, FixtureSlotKind};
use crate::db::StoredHouseInterior;
use crate::scene::ids::{HouseSize, ZoneScope};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::icons::dropdown_box_button;
use super::{
    ALL_DISTRICTS, EditorUiCommand, EditorUiContext, EditorUiState, FixtureFloorTab, GLASS_ACCENT,
    GLASS_AMBER, GLASS_MUTED, card_frame, district_label, draw_icon_tile, house_size_label,
    matches_folded_query,
};

const WIDE_FIXTURES_THRESHOLD: f32 = 760.0;

pub fn draw_fixtures_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let wide = ui.available_width() >= WIDE_FIXTURES_THRESHOLD;
    if !wide {
        ui.strong("내장재 · 리노베이션");
        ui.separator();
    }

    if data.session.active_scope() == ZoneScope::Exterior {
        ui.colored_label(GLASS_MUTED, "실외 외장재 편집은 추후 업데이트 예정입니다.");
        return;
    }

    let shell = data.session.document.shell.clone();
    let mut fixtures = data.session.document.interior.fixtures.clone();
    let mut fixtures_changed = false;

    egui::ScrollArea::vertical()
        .id_salt("mp_fixtures_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if wide {
                let gap = 8.0;
                let avail_w = ui.available_width();
                let col_w = ((avail_w - gap * 2.0) / 3.0).floor().max(220.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        Vec2::new(col_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(col_w);
                            ui.set_max_width(col_w);
                            draw_shell_and_renovation_section(ui, &shell, data.catalog, commands);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(col_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(col_w);
                            ui.set_max_width(col_w);
                            draw_window_door_section(
                                ui,
                                shell.size,
                                &mut fixtures,
                                &mut fixtures_changed,
                                state,
                                data,
                            );
                        },
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(col_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(col_w);
                            ui.set_max_width(col_w);
                            draw_floor_fixtures_section(
                                ui,
                                shell.size,
                                &mut fixtures,
                                &mut fixtures_changed,
                                state,
                                data,
                            );
                        },
                    );
                });
            } else {
                draw_shell_and_renovation_section(ui, &shell, data.catalog, commands);
                ui.add_space(6.0);
                draw_window_door_section(
                    ui,
                    shell.size,
                    &mut fixtures,
                    &mut fixtures_changed,
                    state,
                    data,
                );
                ui.add_space(6.0);
                draw_floor_fixtures_section(
                    ui,
                    shell.size,
                    &mut fixtures,
                    &mut fixtures_changed,
                    state,
                    data,
                );
            }
        });

    if fixtures_changed {
        commands.push(EditorUiCommand::SetInteriorFixtures {
            fixtures: Box::new(fixtures),
        });
    }
}

fn draw_shell_and_renovation_section(
    ui: &mut egui::Ui,
    shell: &crate::editor::document::EstateShellConfig,
    catalog: Option<&HousingCatalog>,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("하우징 구조 · 리노베이션").strong());
        ui.add_space(4.0);

        let mut next_size = shell.size;
        let mut next_district = shell.district;
        let combo_w = (ui.available_width() - 56.0).clamp(100.0, 260.0);
        egui::Grid::new("mp_shell_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("크기");
                egui::ComboBox::from_id_salt("mp_fix_size")
                    .width(combo_w)
                    .selected_text(house_size_label(next_size))
                    .show_ui(ui, |ui| {
                        for size in HouseSize::ALL {
                            ui.selectable_value(&mut next_size, size, house_size_label(size));
                        }
                    });
                ui.end_row();

                ui.label("구역");
                egui::ComboBox::from_id_salt("mp_fix_dist")
                    .width(combo_w)
                    .selected_text(district_label(next_district))
                    .show_ui(ui, |ui| {
                        for dist in ALL_DISTRICTS {
                            ui.selectable_value(&mut next_district, dist, district_label(dist));
                        }
                    });
                ui.end_row();
            });

        if next_size != shell.size || next_district != shell.district {
            commands.push(EditorUiCommand::SetShellSizeDistrict {
                size: next_size,
                district: next_district,
            });
        }

        ui.add_space(4.0);
        if shell.size.is_single_room() {
            ui.colored_label(
                GLASS_AMBER,
                "아파트 / 개인실은 단일 실내 구조를 사용합니다 (리노베이션 미적용).",
            );
            return;
        }

        let mut reno_id = shell.renovation_row_id;
        let selected_label = renovation_label(reno_id, catalog);
        let mut reno_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("리노베이션");
            let reno_w = (ui.available_width() - 8.0).clamp(110.0, 240.0);
            egui::ComboBox::from_id_salt("mp_fix_renovation")
                .width(reno_w)
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut reno_id, 0, "0: 구역 기본 구조")
                        .changed()
                    {
                        reno_changed = true;
                    }
                    if let Some(cat) = catalog {
                        for r in &cat.renovations {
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
                        for id in 1..=21u16 {
                            if ui
                                .selectable_value(&mut reno_id, id, format!("리노베이션 #{id}"))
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

fn renovation_label(row_id: u16, catalog: Option<&HousingCatalog>) -> String {
    if row_id == 0 {
        return "0: 구역 기본 구조".to_owned();
    }
    catalog
        .and_then(|c| c.renovations.iter().find(|r| r.row_id == row_id))
        .map(|r| format!("{}: {}", r.row_id, r.name))
        .unwrap_or_else(|| format!("리노베이션 #{row_id}"))
}

fn draw_window_door_section(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseInterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("창문 · 출입문").strong());
        if size.is_single_room() {
            ui.colored_label(
                GLASS_MUTED,
                "아파트 / 개인실은 창문·출입문 스타일 변경을 지원하지 않습니다.",
            );
            return;
        }
        ui.add_space(4.0);

        ui.label(
            RichText::new("창문 스타일 (34종)")
                .small()
                .color(GLASS_MUTED),
        );
        let mut win_id = u32::from(fixtures.window_style);
        if draw_fixture_picker(
            ui,
            "mp_fix_window",
            FixtureSlotKind::InteriorWindow,
            &mut win_id,
            &mut state.fixtures.picker_search,
            data,
        ) {
            fixtures.window_style = win_id as u16;
            *changed = true;
        }
        let dye_env = DyePickerEnv {
            catalog: data.catalog,
            presets_root: data.repo.root(),
        };
        if let Some(stain) = draw_stain_swatch_popover(
            ui,
            "mp_fix_window_stain",
            fixtures.window_stain,
            DyeSearchSlot::FixtureWindow,
            state,
            &dye_env,
        ) && stain != fixtures.window_stain
        {
            fixtures.window_stain = stain;
            *changed = true;
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("출입문 스타일 (34종)")
                .small()
                .color(GLASS_MUTED),
        );
        let mut door_id = u32::from(fixtures.door_style);
        if draw_fixture_picker(
            ui,
            "mp_fix_door",
            FixtureSlotKind::InteriorDoor,
            &mut door_id,
            &mut state.fixtures.picker_search,
            data,
        ) {
            fixtures.door_style = door_id as u16;
            *changed = true;
        }
        if let Some(stain) = draw_stain_swatch_popover(
            ui,
            "mp_fix_door_stain",
            fixtures.door_stain,
            DyeSearchSlot::FixtureDoor,
            state,
            &dye_env,
        ) && stain != fixtures.door_stain
        {
            fixtures.door_stain = stain;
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
    let available_floors = floors_for_size(size);
    if !available_floors.contains(&state.fixtures.floor_tab) {
        state.fixtures.floor_tab = FixtureFloorTab::Ground;
    }

    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("층별 벽지 · 바닥 · 조명").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for &floor in available_floors.iter().rev() {
                    let lbl = floor_tab_label(floor);
                    if ui
                        .selectable_label(state.fixtures.floor_tab == floor, lbl)
                        .clicked()
                    {
                        state.fixtures.floor_tab = floor;
                    }
                }
            });
        });
        ui.add_space(4.0);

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

        ui.label(RichText::new("벽지 (Walls)").small().color(GLASS_MUTED));
        if draw_fixture_picker(
            ui,
            "mp_fix_wall",
            FixtureSlotKind::InteriorWall,
            wall,
            &mut state.fixtures.picker_search,
            data,
        ) {
            *changed = true;
        }

        ui.add_space(4.0);
        ui.label(RichText::new("바닥재 (Floor)").small().color(GLASS_MUTED));
        if draw_fixture_picker(
            ui,
            "mp_fix_floor",
            FixtureSlotKind::InteriorFloor,
            floor_id,
            &mut state.fixtures.picker_search,
            data,
        ) {
            *changed = true;
        }

        ui.add_space(4.0);
        ui.label(
            RichText::new("천장 조명 (Chandelier)")
                .small()
                .color(GLASS_MUTED),
        );
        if draw_fixture_picker(
            ui,
            "mp_fix_chandelier",
            FixtureSlotKind::Chandelier,
            chandelier,
            &mut state.fixtures.picker_search,
            data,
        ) {
            *changed = true;
        }

        if size == HouseSize::Large {
            ui.add_space(6.0);
            ui.separator();
            ui.label(
                RichText::new("중앙 홀 대형 샹들리에 (Large 전용)")
                    .small()
                    .color(GLASS_ACCENT),
            );
            if draw_fixture_picker(
                ui,
                "mp_fix_grand_chandelier",
                FixtureSlotKind::Chandelier,
                &mut fixtures.grand_chandelier,
                &mut state.fixtures.picker_search,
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

fn draw_fixture_picker(
    ui: &mut egui::Ui,
    id_salt: &str,
    kind: FixtureSlotKind,
    current_id: &mut u32,
    search: &mut String,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let popup_id = ui.make_persistent_id(id_salt);
    let current_entry = data.catalog.and_then(|c| {
        c.fixtures_by_kind(kind)
            .find(|f| f.fixture_id == *current_id)
    });
    let current_name = current_entry.map(|f| f.name.clone()).unwrap_or_else(|| {
        if *current_id == 0 {
            "기본값 (0)".to_owned()
        } else {
            format!("Fixture #{}", *current_id)
        }
    });
    let current_icon = current_entry.map(|f| f.icon_id).unwrap_or(0);

    let font_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0);
    let btn_h = (font_sz + 10.0).round().max(24.0);
    let row_h = (font_sz + 14.0).round().max(28.0);
    let icon_side = (row_h - 6.0).clamp(20.0, 28.0);

    let mut trigger_clicked = false;
    let trigger_resp = ui
        .horizontal(|ui| {
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                current_icon,
                Vec2::splat(btn_h),
            );
            let resp = dropdown_box_button(
                ui,
                &current_name,
                Vec2::new((ui.available_width() - 4.0).max(120.0), btn_h),
                "내장재 선택",
            );
            if resp.clicked() {
                trigger_clicked = true;
            }
            resp
        })
        .inner;

    if trigger_clicked {
        search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut changed = false;
    egui::popup_below_widget(
        ui,
        popup_id,
        &trigger_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(250.0);
            ui.add(
                egui::TextEdit::singleline(search)
                    .desired_width(240.0)
                    .hint_text("내장재 검색..."),
            );
            ui.add_space(4.0);
            if ui
                .selectable_label(*current_id == 0, "기본값 (0)")
                .clicked()
            {
                *current_id = 0;
                changed = true;
                ui.memory_mut(|m| m.close_popup());
                return;
            }
            let Some(cat) = data.catalog else {
                ui.colored_label(GLASS_MUTED, "카탈로그 로딩 중...");
                return;
            };
            let q = fold_text(search);
            let filtered: Vec<&FixtureEntry> = cat
                .fixtures_by_kind(kind)
                .filter(|f| {
                    let id_str = f.fixture_id.to_string();
                    matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt((id_salt, "scroll"))
                    .max_height(260.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        for entry in &filtered[range] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().interact_size.y = (row_h - 4.0).max(18.0);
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
        },
    );
    changed
}
