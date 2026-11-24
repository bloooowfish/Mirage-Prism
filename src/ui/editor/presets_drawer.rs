use egui::{Align2, Color32, RichText, Vec2};

use crate::catalog::search::fold_text;
use crate::db::EstateSummaryRow;
use crate::editor::document::PresetId;
use crate::editor::repo::{PresetQuery, PresetSort, PresetSummary, TrashEntry};
use crate::scene::ids::{HouseSize, HousingDistrict};

use super::icons::{IconKind, icon_button};
use super::{
    ALL_DISTRICTS, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER,
    GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, PendingUnsavedAction, card_frame, district_label,
    house_size_label, house_size_short, modal_frame,
};

const WIDE_PRESETS_THRESHOLD: f32 = 640.0;

pub fn draw_presets_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let wide = ui.available_width() >= WIDE_PRESETS_THRESHOLD;
    if wide {
        draw_wide_presets_toolbar(ui, state, data, commands);
    } else {
        ui.strong("프리셋 관리");
        ui.add_space(3.0);
        draw_preset_action_buttons(ui, state, data, commands);
    }

    draw_recovery_card_if_any(ui, state, wide, commands);

    if !wide {
        ui.add_space(4.0);
        draw_preset_filters(ui, state);
    }
    ui.separator();

    let query = PresetQuery {
        text: state.presets.search.clone(),
        size: state.presets.size_filter,
        district: None,
        tag: None,
        scope: None,
        sort: state.presets.sort,
    };
    let summaries: Vec<PresetSummary> = data.repo.list(&query).into_iter().cloned().collect();

    let trash_reserve = if state.presets.trash_open {
        (116.0 + state.font_size_px).round()
    } else {
        (22.0 + state.font_size_px).round()
    };
    let list_max_h = (ui.available_height() - trash_reserve).max(68.0);

    if summaries.is_empty() {
        let avail_w = ui.available_width();
        ui.allocate_ui(Vec2::new(avail_w, list_max_h), |ui| {
            ui.set_max_width(avail_w);
            ui.add_space(12.0);
            ui.colored_label(GLASS_MUTED, "저장된 프리셋이 없습니다.");
            ui.small("상단 '+ 새 프리셋' 또는 'world.db' 버튼으로 시작하세요.");
        });
    } else {
        egui::ScrollArea::vertical()
            .id_salt("mp_presets_list_scroll")
            .max_height(list_max_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if wide {
                    draw_preset_cards_grid(ui, state, data, &summaries, commands);
                } else {
                    for summary in &summaries {
                        draw_preset_card(ui, state, data, summary, commands);
                        ui.add_space(4.0);
                    }
                }
            });
    }

    ui.separator();
    draw_trash_section(ui, state, data, commands);
}

fn draw_preset_action_buttons(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        draw_preset_action_buttons_inline(ui, state, data, commands);
    });
}

fn draw_preset_action_buttons_inline(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if ui
        .small_button(RichText::new("+ 새 프리셋").color(GLASS_ACCENT))
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::NewPreset, commands);
    }
    if ui
        .small_button("world.db")
        .on_hover_text("world.db에서 하우징 불러오기")
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportWorldDb, commands);
    }
    if ui
        .small_button("JSON")
        .on_hover_text("JSON 프리셋 가져오기")
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportJson, commands);
    }
}

fn draw_wide_presets_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let avail_w = ui.available_width();
    let row_h = (state.font_size_px + 8.0).round().clamp(22.0, 28.0);
    let single_line = avail_w >= 820.0;

    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 5.0;
            draw_preset_action_buttons_inline(ui, state, data, commands);
            ui.separator();

            let sort_w = 82.0;
            let search_w = if single_line {
                (avail_w - 500.0).clamp(130.0, 220.0)
            } else {
                (ui.available_width() - sort_w - 14.0).clamp(110.0, 220.0)
            };
            ui.add(
                egui::TextEdit::singleline(&mut state.presets.search)
                    .desired_width(search_w)
                    .hint_text("프리셋 검색..."),
            );
            draw_preset_sort_combo(ui, state, sort_w);

            if single_line {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_size_filter_chips_reversed(ui, state);
                });
            }
        },
    );

    if !single_line {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
            draw_size_filter_chips(ui, state);
        });
    }
}

fn draw_recovery_card_if_any(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    wide: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some(rec) = state.recovery_prompt.clone() else {
        return;
    };
    ui.add_space(4.0);
    card_frame(false).show(ui, |ui| {
        if wide {
            ui.horizontal(|ui| {
                ui.colored_label(
                    GLASS_AMBER,
                    format!("복구본 있음: {} ({}개)", rec.preset_name, rec.object_count),
                );
                if ui.small_button("복구").clicked() {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if ui.small_button("무시").clicked() {
                    commands.push(EditorUiCommand::DiscardRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
            });
        } else {
            ui.colored_label(
                GLASS_AMBER,
                format!("복구본 있음: {} ({}개)", rec.preset_name, rec.object_count),
            );
            ui.horizontal(|ui| {
                if ui.small_button("복구").clicked() {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if ui.small_button("무시").clicked() {
                    commands.push(EditorUiCommand::DiscardRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
            });
        }
    });
}

fn draw_preset_cards_grid(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summaries: &[PresetSummary],
    commands: &mut Vec<EditorUiCommand>,
) {
    let inner_w = ui.available_width();
    let cols = if inner_w >= 940.0 { 3 } else { 2 };
    let gap = 6.0;
    let card_w = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(180.0);

    for chunk in summaries.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for summary in chunk {
                ui.allocate_ui_with_layout(
                    Vec2::new(card_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(card_w);
                        ui.set_max_width(card_w);
                        draw_preset_card(ui, state, data, summary, commands);
                    },
                );
            }
        });
        ui.add_space(4.0);
    }
}

fn draw_preset_filters(ui: &mut egui::Ui, state: &mut EditorUiState) {
    ui.horizontal(|ui| {
        let avail = ui.available_width();
        let sort_w = (avail * 0.32).clamp(64.0, 96.0);
        let search_w = (avail - sort_w - 10.0).max(56.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.presets.search)
                .desired_width(search_w)
                .hint_text("프리셋 검색..."),
        );
        draw_preset_sort_combo(ui, state, sort_w);
    });

    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
        draw_size_filter_chips(ui, state);
    });
}

fn draw_preset_sort_combo(ui: &mut egui::Ui, state: &mut EditorUiState, sort_w: f32) {
    egui::ComboBox::from_id_salt("mp_preset_sort")
        .width(sort_w)
        .selected_text(preset_sort_label(state.presets.sort))
        .show_ui(ui, |ui| {
            for sort in [
                PresetSort::UpdatedDesc,
                PresetSort::NameAsc,
                PresetSort::SizeAsc,
                PresetSort::ObjectCountDesc,
            ] {
                ui.selectable_value(&mut state.presets.sort, sort, preset_sort_label(sort));
            }
        });
}

fn draw_size_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState) {
    if ui
        .selectable_label(state.presets.size_filter.is_none(), "전체")
        .clicked()
    {
        state.presets.size_filter = None;
    }
    for size in HouseSize::ALL {
        let selected = state.presets.size_filter == Some(size);
        if ui
            .selectable_label(selected, house_size_short(size))
            .on_hover_text(house_size_label(size))
            .clicked()
        {
            state.presets.size_filter = Some(size);
        }
    }
}

fn draw_size_filter_chips_reversed(ui: &mut egui::Ui, state: &mut EditorUiState) {
    for &size in HouseSize::ALL.iter().rev() {
        let selected = state.presets.size_filter == Some(size);
        if ui
            .selectable_label(selected, house_size_short(size))
            .on_hover_text(house_size_label(size))
            .clicked()
        {
            state.presets.size_filter = Some(size);
        }
    }
    if ui
        .selectable_label(state.presets.size_filter.is_none(), "전체")
        .clicked()
    {
        state.presets.size_filter = None;
    }
}

fn preset_sort_label(sort: PresetSort) -> &'static str {
    match sort {
        PresetSort::UpdatedDesc => "최신순",
        PresetSort::NameAsc => "이름순",
        PresetSort::SizeAsc => "크기순",
        PresetSort::ObjectCountDesc => "가구수",
    }
}

fn draw_preset_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summary: &PresetSummary,
    commands: &mut Vec<EditorUiCommand>,
) {
    let is_active = data.session.document.meta.id == summary.id;
    let is_dirty = is_active && data.session.is_dirty();
    let is_renaming = state.presets.renaming_id.as_ref() == Some(&summary.id);
    let is_confirming_delete = state.presets.confirm_delete_id.as_ref() == Some(&summary.id);

    card_frame(is_active).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if is_renaming {
            draw_inline_rename_row(ui, state, &summary.id, commands);
        } else {
            draw_preset_title_row(ui, state, data, summary, is_active, is_dirty, commands);
        }

        ui.label(
            RichText::new(format!(
                "{} · {} · {}개",
                house_size_short(summary.size),
                district_label(summary.district),
                summary.interior_count
            ))
            .small()
            .color(GLASS_MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
            if is_confirming_delete {
                if ui
                    .small_button(RichText::new("삭제 확인").color(GLASS_DANGER))
                    .clicked()
                {
                    commands.push(EditorUiCommand::SoftDeletePreset(summary.id.clone()));
                    state.presets.confirm_delete_id = None;
                    state.presets.trash_needs_refresh = true;
                }
                if ui.small_button("취소").clicked() {
                    state.presets.confirm_delete_id = None;
                }
            } else {
                if ui.small_button("이름").clicked() {
                    state.presets.renaming_id = Some(summary.id.clone());
                    state.presets.rename_buffer = summary.name.clone();
                }
                if ui.small_button("복제").clicked() {
                    commands.push(EditorUiCommand::DuplicatePreset(summary.id.clone()));
                }
                if ui.small_button("내보내기").clicked() {
                    commands.push(EditorUiCommand::ExportJsonFile {
                        preset_id: Some(summary.id.clone()),
                    });
                }
                if ui.small_button("삭제").clicked() {
                    state.presets.confirm_delete_id = Some(summary.id.clone());
                }
            }
        });
    });
}

fn draw_preset_title_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summary: &PresetSummary,
    is_active: bool,
    is_dirty: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal(|ui| {
        let title = if is_dirty {
            format!("{} *", summary.name)
        } else {
            summary.name.clone()
        };
        let color = if is_dirty {
            GLASS_AMBER
        } else if is_active {
            GLASS_ACCENT
        } else {
            GLASS_TEXT
        };
        let btn = ui.add(
            egui::Button::new(RichText::new(title).strong().color(color))
                .frame(false)
                .truncate(),
        );
        if btn.clicked() && !is_active {
            request_or_prompt_unsaved(
                state,
                data,
                PendingUnsavedAction::OpenPreset(summary.id.clone()),
                commands,
            );
        }
    });
}

fn draw_inline_rename_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    id: &PresetId,
    commands: &mut Vec<EditorUiCommand>,
) {
    let btn_side = (state.font_size_px + 8.0).round().clamp(20.0, 28.0);
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.presets.rename_buffer)
                .desired_width((ui.available_width() - btn_side * 2.0 - 16.0).max(80.0)),
        );
        let commit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || icon_button(
                ui,
                IconKind::Check,
                Vec2::splat(btn_side),
                GLASS_ACCENT,
                true,
                "이름 변경 적용",
            )
            .clicked();
        if commit {
            let trimmed = state.presets.rename_buffer.trim().to_owned();
            if !trimmed.is_empty() {
                commands.push(EditorUiCommand::RenamePreset {
                    id: id.clone(),
                    new_name: trimmed,
                });
            }
            state.presets.renaming_id = None;
        }
        if icon_button(
            ui,
            IconKind::Close,
            Vec2::splat(btn_side),
            GLASS_MUTED,
            true,
            "취소",
        )
        .clicked()
        {
            state.presets.renaming_id = None;
        }
    });
}

fn draw_trash_section(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let was_open = state.presets.trash_open;
    let header_label = if state.presets.trash_cache.is_empty() {
        "휴지통".to_owned()
    } else {
        format!("휴지통 ({})", state.presets.trash_cache.len())
    };
    let resp = egui::CollapsingHeader::new(header_label)
        .id_salt("mp_presets_trash")
        .open(Some(state.presets.trash_open))
        .show(ui, |ui| {
            draw_trash_body(ui, state, commands);
        });
    let is_open = resp.body_returned.is_some();
    state.presets.trash_open = is_open;
    if is_open && (!was_open || state.presets.trash_needs_refresh) {
        state.presets.trash_cache = data.repo.list_trash().unwrap_or_default();
        state.presets.trash_needs_refresh = false;
    }
}

fn draw_trash_body(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal(|ui| {
        if ui.small_button("새로고침").clicked() {
            state.presets.trash_needs_refresh = true;
        }
        if !state.presets.trash_cache.is_empty() {
            if state.presets.confirm_empty_trash {
                if ui
                    .small_button(RichText::new("비우기 확인").color(GLASS_DANGER))
                    .clicked()
                {
                    commands.push(EditorUiCommand::EmptyTrash);
                    state.presets.confirm_empty_trash = false;
                    state.presets.trash_needs_refresh = true;
                }
                if ui.small_button("취소").clicked() {
                    state.presets.confirm_empty_trash = false;
                }
            } else if ui.small_button("비우기").clicked() {
                state.presets.confirm_empty_trash = true;
            }
        }
    });

    if state.presets.trash_cache.is_empty() {
        ui.colored_label(GLASS_MUTED, "휴지통이 비어 있습니다.");
        return;
    }

    let entries: Vec<TrashEntry> = state.presets.trash_cache.clone();
    egui::ScrollArea::vertical()
        .id_salt("mp_trash_scroll")
        .max_height(120.0)
        .show(ui, |ui| {
            for entry in entries {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("[{}] {}", house_size_short(entry.size), entry.name))
                            .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(RichText::new("삭제").color(GLASS_DANGER))
                            .clicked()
                        {
                            commands.push(EditorUiCommand::PurgeTrashEntry {
                                size: entry.size,
                                file_name: entry.file_name.clone(),
                            });
                            state.presets.trash_needs_refresh = true;
                        }
                        if ui.small_button("복원").clicked() {
                            commands.push(EditorUiCommand::RestoreTrashEntry {
                                size: entry.size,
                                file_name: entry.file_name.clone(),
                            });
                            state.presets.trash_needs_refresh = true;
                        }
                    });
                });
            }
        });
}

fn request_or_prompt_unsaved(
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    action: PendingUnsavedAction,
    commands: &mut Vec<EditorUiCommand>,
) {
    if data.session.is_dirty() {
        state.prompt_unsaved(action);
        return;
    }
    match action {
        PendingUnsavedAction::NewPreset => {
            let shell = &data.session.document.shell;
            state.open_new_preset_modal(shell.size, shell.district);
        }
        PendingUnsavedAction::OpenPreset(id) => {
            commands.push(EditorUiCommand::OpenPreset(id));
        }
        PendingUnsavedAction::ImportJson => {
            commands.push(EditorUiCommand::ImportJsonFile);
        }
        PendingUnsavedAction::ImportWorldDb => {
            commands.push(EditorUiCommand::BrowseWorldDbFile);
        }
        PendingUnsavedAction::CloseApp => {
            commands.push(EditorUiCommand::ResolveUnsaved {
                action: PendingUnsavedAction::CloseApp,
                save_first: false,
            });
        }
    }
}

pub fn draw_modals(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if state.new_preset_modal.open {
        draw_new_preset_modal(ctx, state, data, commands);
    }
    if state.save_as_modal.open {
        draw_save_as_modal(ctx, state, commands);
    }
    if state.world_db_browser.open {
        draw_world_db_browser_modal(ctx, state, commands);
    }
    if state.unsaved_prompt.is_some() {
        draw_unsaved_modal(ctx, state, data, commands);
    }
    if state.quit_confirm_open {
        draw_quit_confirm_modal(ctx, state, commands);
    }
}

fn draw_new_preset_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    egui::Window::new("새 프리셋 만들기")
        .id(egui::Id::new("mp_modal_new_preset"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_min_width(340.0);
            egui::Grid::new("mp_new_preset_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label("프리셋 이름");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.new_preset_modal.name)
                            .desired_width(210.0),
                    );
                    ui.end_row();

                    ui.label("하우징 크기");
                    egui::ComboBox::from_id_salt("mp_new_size")
                        .width(210.0)
                        .selected_text(house_size_label(state.new_preset_modal.size))
                        .show_ui(ui, |ui| {
                            for size in HouseSize::ALL {
                                ui.selectable_value(
                                    &mut state.new_preset_modal.size,
                                    size,
                                    house_size_label(size),
                                );
                            }
                        });
                    ui.end_row();

                    ui.label("거주 구역");
                    egui::ComboBox::from_id_salt("mp_new_district")
                        .width(210.0)
                        .selected_text(district_label(state.new_preset_modal.district))
                        .show_ui(ui, |ui| {
                            for dist in ALL_DISTRICTS {
                                ui.selectable_value(
                                    &mut state.new_preset_modal.district,
                                    dist,
                                    district_label(dist),
                                );
                            }
                        });
                    ui.end_row();

                    ui.label("리노베이션");
                    if state.new_preset_modal.size.is_single_room() {
                        state.new_preset_modal.renovation_row_id = 0;
                        ui.colored_label(GLASS_MUTED, "단일 실내 (기본값 고정)");
                    } else {
                        draw_renovation_combo(
                            ui,
                            "mp_new_reno",
                            &mut state.new_preset_modal.renovation_row_id,
                            data.catalog,
                        );
                    }
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !state.new_preset_modal.name.trim().is_empty();
                    if ui.add_enabled(valid, egui::Button::new("생성")).clicked() {
                        commands.push(EditorUiCommand::CreateBlankPreset {
                            name: state.new_preset_modal.name.trim().to_owned(),
                            size: state.new_preset_modal.size,
                            district: state.new_preset_modal.district,
                            renovation_row_id: state.new_preset_modal.renovation_row_id,
                        });
                        state.new_preset_modal.open = false;
                    }
                    if ui.button("취소").clicked() {
                        state.new_preset_modal.open = false;
                    }
                });
            });
        });
}

fn draw_renovation_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    row_id: &mut u16,
    catalog: Option<&crate::catalog::HousingCatalog>,
) {
    let selected_text = if *row_id == 0 {
        "구역 기본 구조 (0)".to_owned()
    } else {
        catalog
            .and_then(|c| c.renovations.iter().find(|r| r.row_id == *row_id))
            .map(|r| format!("#{}: {}", r.row_id, r.name))
            .unwrap_or_else(|| format!("리노베이션 #{row_id}"))
    };
    egui::ComboBox::from_id_salt(id_salt)
        .width(210.0)
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            ui.selectable_value(row_id, 0, "구역 기본 구조 (0)");
            if let Some(cat) = catalog {
                for r in &cat.renovations {
                    ui.selectable_value(row_id, r.row_id, format!("#{}: {}", r.row_id, r.name));
                }
            } else {
                for id in 1..=21u16 {
                    ui.selectable_value(row_id, id, format!("리노베이션 #{id}"));
                }
            }
        });
}

fn draw_save_as_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    egui::Window::new("다른 이름으로 저장")
        .id(egui::Id::new("mp_modal_save_as"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_min_width(300.0);
            ui.label("새 프리셋 이름:");
            ui.add(egui::TextEdit::singleline(&mut state.save_as_modal.name).desired_width(280.0));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !state.save_as_modal.name.trim().is_empty();
                    if ui.add_enabled(valid, egui::Button::new("저장")).clicked() {
                        commands.push(EditorUiCommand::SavePresetAs {
                            new_name: state.save_as_modal.name.trim().to_owned(),
                        });
                        state.save_as_modal.open = false;
                    }
                    if ui.button("취소").clicked() {
                        state.save_as_modal.open = false;
                    }
                });
            });
        });
}

fn draw_world_db_browser_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    egui::Window::new("world.db 하우징 불러오기 (읽기 전용)")
        .id(egui::Id::new("mp_modal_world_db"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(true)
        .default_size(Vec2::new(620.0, 420.0))
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if state.world_db_browser.db_path_label.is_empty() {
                        "파일을 선택하세요"
                    } else {
                        &state.world_db_browser.db_path_label
                    })
                    .small()
                    .color(GLASS_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("다른 world.db 열기...").clicked() {
                        commands.push(EditorUiCommand::BrowseWorldDbFile);
                    }
                });
            });

            if let Some(err) = &state.world_db_browser.error {
                ui.colored_label(GLASS_DANGER, err);
            }

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.world_db_browser.search)
                        .desired_width(220.0)
                        .hint_text("이름 · 소유자 · Land ID 검색..."),
                );
                ui.label("프리셋 이름(선택):");
                ui.add(
                    egui::TextEdit::singleline(&mut state.world_db_browser.custom_name)
                        .desired_width(170.0)
                        .hint_text("비워두면 자동 이름"),
                );
            });
            ui.separator();

            let q = fold_text(&state.world_db_browser.search);
            let rows: Vec<EstateSummaryRow> = state
                .world_db_browser
                .estates
                .iter()
                .filter(|r| matches_estate_query(r, &q))
                .cloned()
                .collect();

            if rows.is_empty() {
                ui.colored_label(GLASS_MUTED, "표시할 하우징 데이터가 없습니다.");
            } else {
                draw_estate_table(ui, state, &rows, commands);
            }

            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("총 {}개 하우징 (world.db는 읽기 전용)", rows.len()))
                        .small()
                        .color(GLASS_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("닫기").clicked() {
                        state.world_db_browser.open = false;
                    }
                });
            });
        });
}

fn matches_estate_query(row: &EstateSummaryRow, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let land = row.land_ident.to_string();
    let name = fold_text(&row.estate_name);
    let owner = fold_text(&row.owner_name);
    q.split_whitespace()
        .all(|t| land.contains(t) || name.contains(t) || owner.contains(t))
}

fn draw_estate_table(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    rows: &[EstateSummaryRow],
    commands: &mut Vec<EditorUiCommand>,
) {
    let custom_name = state.world_db_browser.custom_name.trim().to_owned();
    let name_override = (!custom_name.is_empty()).then_some(custom_name);

    egui::ScrollArea::vertical()
        .id_salt("mp_world_db_rows")
        .max_height(280.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for row in rows {
                let selected = state.world_db_browser.selected_land_ident == Some(row.land_ident);
                card_frame(selected).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let size_badge = estate_size_badge(row);
                        let title = if row.estate_name.trim().is_empty() {
                            format!("Estate #{}", row.land_ident)
                        } else {
                            row.estate_name.clone()
                        };
                        let loc = format_estate_location(row);
                        if ui
                            .selectable_label(selected, format!("[{size_badge}] {title}"))
                            .clicked()
                        {
                            state.world_db_browser.selected_land_ident = Some(row.land_ident);
                        }
                        ui.small(
                            RichText::new(format!(
                                "{loc} · 실내 {} / 실외 {}",
                                row.indoor_count, row.outdoor_count
                            ))
                            .color(GLASS_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button(RichText::new("불러오기").color(GLASS_ACCENT))
                                .clicked()
                            {
                                commands.push(EditorUiCommand::ImportWorldDbEstate {
                                    land_ident: row.land_ident,
                                    name_override: name_override.clone(),
                                });
                                state.world_db_browser.open = false;
                            }
                        });
                    });
                });
            }
        });
}

fn estate_size_badge(row: &EstateSummaryRow) -> &'static str {
    if row.is_apartment {
        "Apt"
    } else if row.is_fc_room {
        "FC"
    } else {
        match row.plot_size {
            0 => "S",
            1 => "M",
            _ => "L",
        }
    }
}

fn format_estate_location(row: &EstateSummaryRow) -> String {
    let dist = HousingDistrict::from_ward_territory(row.territory_type_id)
        .map(district_label)
        .unwrap_or("구역");
    match (row.ward_index, row.plot_index, row.room_number) {
        (Some(w), Some(p), Some(r)) if r > 0 => format!("{dist} {w}구 {p}번지 {r}호"),
        (Some(w), Some(p), _) => format!("{dist} {w}구 {p}번지"),
        _ => format!("{dist} (ID {})", row.land_ident),
    }
}

fn draw_unsaved_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some(pending) = state.unsaved_prompt.clone() else {
        return;
    };
    let action_desc = match &pending {
        PendingUnsavedAction::CloseApp => "프로그램을 종료하기 전에",
        PendingUnsavedAction::NewPreset => "새 프리셋을 만들기 전에",
        PendingUnsavedAction::OpenPreset(_) => "다른 프리셋을 열기 전에",
        PendingUnsavedAction::ImportJson => "JSON을 가져오기 전에",
        PendingUnsavedAction::ImportWorldDb => "world.db를 불러오기 전에",
    };

    egui::Window::new("저장하지 않은 변경 사항")
        .id(egui::Id::new("mp_modal_unsaved"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_min_width(340.0);
            ui.colored_label(
                GLASS_AMBER,
                format!(
                    "'{}' 프리셋에 저장되지 않은 편집 내용이 있습니다.",
                    data.session.document.meta.name
                ),
            );
            ui.label(format!("{action_desc} 변경 사항을 저장하시겠습니까?"));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(RichText::new("저장 후 계속").color(GLASS_ACCENT))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: true,
                        });
                        state.unsaved_prompt = None;
                    }
                    if ui
                        .button(RichText::new("저장 안 함").color(Color32::from_rgb(240, 150, 110)))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: false,
                        });
                        state.unsaved_prompt = None;
                    }
                    if ui.button("취소").clicked() {
                        state.unsaved_prompt = None;
                    }
                });
            });
        });
}

fn draw_quit_confirm_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    egui::Window::new("Mirage Prism 종료")
        .id(egui::Id::new("mp_modal_quit_confirm"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_min_width(300.0);
            ui.label("프로그램을 종료하시겠습니까?");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(RichText::new("종료").strong().color(GLASS_DANGER))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ConfirmQuitApp);
                        state.quit_confirm_open = false;
                    }
                    if ui.button("취소").clicked() {
                        state.quit_confirm_open = false;
                    }
                });
            });
        });
}
