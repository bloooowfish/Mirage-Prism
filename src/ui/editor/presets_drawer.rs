use egui::{Align2, Color32, RichText, Vec2};

use crate::catalog::search::fold_text;
use crate::catalog::types::renovation_row_size;
use crate::db::EstateSummaryRow;
use crate::editor::document::PresetId;
use crate::editor::repo::{PresetQuery, PresetSort, PresetSummary, TrashEntry};
use crate::i18n::UiLanguage;
use crate::scene::ids::{HouseSize, HousingDistrict};

use super::icons::{IconKind, icon_button};
use super::{
    ALL_DISTRICTS, DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState,
    GLASS_ACCENT, GLASS_AMBER, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, PendingUnsavedAction,
    card_frame, district_label, house_size_label, house_size_short, modal_frame,
};

const WIDE_PRESETS_THRESHOLD: f32 = 640.0;

pub fn draw_presets_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let wide = ui.available_width() >= WIDE_PRESETS_THRESHOLD;
    if wide {
        draw_wide_presets_toolbar(ui, state, data, commands);
    } else {
        ui.strong(lang.pick("프리셋 관리", "Presets", "プリセット管理"));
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

    let panel_px = super::panel_font_size_px(state.font_size_px);
    let trash_cache_id = egui::Id::new("mp_presets_trash_measured_h");
    let cached_trash_h = ui.data(|d| d.get_temp::<(bool, f32)>(trash_cache_id));
    let trash_reserve = match cached_trash_h {
        Some((was_open, h)) if was_open == state.presets.trash_open && h.is_finite() => {
            h.clamp(20.0, 260.0)
        }
        _ if state.presets.trash_open => (160.0 + panel_px).round(),
        _ => (22.0 + panel_px).round(),
    };
    let list_max_h = (ui.available_height() - trash_reserve).max(68.0);

    if summaries.is_empty() {
        let avail_w = ui.available_width();
        ui.allocate_ui(Vec2::new(avail_w, list_max_h), |ui| {
            ui.set_max_width(avail_w);
            ui.add_space(12.0);
            ui.colored_label(
                GLASS_MUTED,
                lang.pick(
                    "저장된 프리셋이 없습니다.",
                    "No saved presets.",
                    "保存されたプリセットがありません。",
                ),
            );
            ui.small(lang.pick(
                "상단 '+ 새 프리셋' 또는 'JSON' 버튼으로 시작하세요.",
                "Use '+ New' or 'JSON' above to get started.",
                "上部の「+ 新規」または「JSON」ボタンから始めてください。",
            ));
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

    let y_before = ui.cursor().top();
    ui.separator();
    draw_trash_section(ui, state, data, commands);
    let measured_h = (ui.cursor().top() - y_before).max(0.0);
    ui.data_mut(|d| d.insert_temp(trash_cache_id, (state.presets.trash_open, measured_h)));
    if (measured_h - trash_reserve).abs() > 1.0 {
        ui.ctx().request_repaint();
    }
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
    let lang = state.ui_lang;
    if ui
        .small_button(
            RichText::new(lang.pick("+ 새 프리셋", "+ New", "+ 新規")).color(GLASS_ACCENT),
        )
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::NewPreset, commands);
    }
    if ui
        .small_button("JSON")
        .on_hover_text(lang.pick(
            "MakePlace / ReMakePlace / 프리셋 JSON 가져오기",
            "Import MakePlace / ReMakePlace / Preset JSON file",
            "MakePlace / ReMakePlace / プリセット JSON をインポート",
        ))
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportJson, commands);
    }
    if ui
        .small_button("world.db")
        .on_hover_text(lang.pick(
            "사설 서버 world.db(SQLite)에서 하우징 읽기 전용 가져오기",
            "Read-only import from Kawari/Foundation world.db (SQLite)",
            "私設サーバー world.db (SQLite) から読取専用インポート",
        ))
        .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportWorldDb, commands);
    }
}

fn draw_wide_presets_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let avail_w = ui.available_width();
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let row_h = (panel_px + 7.0).round().clamp(19.0, 26.0);
    let scale = (panel_px / super::panel_font_size_px(DEFAULT_FONT_SIZE_PX)).max(1.0);
    let single_line = avail_w >= (800.0 * scale);

    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = 5.0;
            draw_preset_action_buttons_inline(ui, state, data, commands);
            ui.separator();

            let sort_w = (84.0 * scale).round().clamp(78.0, 118.0);
            let chips_reserve = if single_line {
                (230.0 * scale).ceil()
            } else {
                0.0
            };
            let rem_w = ui.available_width();
            let search_w = (rem_w - sort_w - chips_reserve - 14.0).clamp(80.0, 220.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.presets.search)
                    .desired_width(search_w)
                    .hint_text(lang.pick(
                        "프리셋 검색...",
                        "Search presets...",
                        "プリセット検索...",
                    )),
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
    let lang = state.ui_lang;
    let msg = match lang {
        UiLanguage::Ko => format!("복구본 있음: {} ({}개)", rec.preset_name, rec.object_count),
        UiLanguage::En => format!("Recovery: {} ({} items)", rec.preset_name, rec.object_count),
        UiLanguage::Ja => format!("復旧データ: {} ({}個)", rec.preset_name, rec.object_count),
    };
    let restore_lbl = lang.pick("복구", "Restore", "復元");
    let discard_lbl = lang.pick("무시", "Discard", "破棄");
    ui.add_space(4.0);
    card_frame(false).show(ui, |ui| {
        if wide {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GLASS_AMBER, &msg);
                if ui.small_button(restore_lbl).clicked() {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if ui.small_button(discard_lbl).clicked() {
                    commands.push(EditorUiCommand::DiscardRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
            });
        } else {
            ui.colored_label(GLASS_AMBER, &msg);
            ui.horizontal(|ui| {
                if ui.small_button(restore_lbl).clicked() {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if ui.small_button(discard_lbl).clicked() {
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
        .max(80.0);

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
    let lang = state.ui_lang;
    ui.horizontal(|ui| {
        let avail = ui.available_width();
        let sort_w = (avail * 0.34).clamp(64.0, 108.0);
        let search_w = (avail - sort_w - 10.0).max(56.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.presets.search)
                .desired_width(search_w)
                .hint_text(lang.pick("프리셋 검색...", "Search presets...", "プリセット検索...")),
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
    let lang = state.ui_lang;
    egui::ComboBox::from_id_salt("mp_preset_sort")
        .width(sort_w)
        .truncate()
        .selected_text(preset_sort_label(lang, state.presets.sort))
        .show_ui(ui, |ui| {
            for sort in [
                PresetSort::UpdatedDesc,
                PresetSort::NameAsc,
                PresetSort::SizeAsc,
                PresetSort::ObjectCountDesc,
            ] {
                ui.selectable_value(&mut state.presets.sort, sort, preset_sort_label(lang, sort));
            }
        });
}

fn draw_size_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    if ui
        .selectable_label(
            state.presets.size_filter.is_none(),
            lang.pick("전체", "All", "全て"),
        )
        .clicked()
    {
        state.presets.size_filter = None;
    }
    for size in HouseSize::ALL {
        let selected = state.presets.size_filter == Some(size);
        if ui
            .selectable_label(selected, house_size_short(size))
            .on_hover_text(house_size_label(lang, size))
            .clicked()
        {
            state.presets.size_filter = Some(size);
        }
    }
}

fn draw_size_filter_chips_reversed(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    for &size in HouseSize::ALL.iter().rev() {
        let selected = state.presets.size_filter == Some(size);
        if ui
            .selectable_label(selected, house_size_short(size))
            .on_hover_text(house_size_label(lang, size))
            .clicked()
        {
            state.presets.size_filter = Some(size);
        }
    }
    if ui
        .selectable_label(
            state.presets.size_filter.is_none(),
            lang.pick("전체", "All", "全て"),
        )
        .clicked()
    {
        state.presets.size_filter = None;
    }
}

fn preset_sort_label(lang: UiLanguage, sort: PresetSort) -> &'static str {
    match sort {
        PresetSort::UpdatedDesc => lang.pick("최신순", "Recent", "更新順"),
        PresetSort::NameAsc => lang.pick("이름순", "Name", "名前順"),
        PresetSort::SizeAsc => lang.pick("크기순", "Size", "サイズ順"),
        PresetSort::ObjectCountDesc => lang.pick("가구수", "Items", "家具数"),
    }
}

fn draw_preset_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summary: &PresetSummary,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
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

        let meta_line = match lang {
            UiLanguage::Ko => format!(
                "{} · {} · {}개",
                house_size_short(summary.size),
                district_label(lang, summary.district),
                summary.interior_count
            ),
            UiLanguage::En => format!(
                "{} · {} · {} items",
                house_size_short(summary.size),
                district_label(lang, summary.district),
                summary.interior_count
            ),
            UiLanguage::Ja => format!(
                "{} · {} · {}個",
                house_size_short(summary.size),
                district_label(lang, summary.district),
                summary.interior_count
            ),
        };
        ui.label(RichText::new(meta_line).small().color(GLASS_MUTED));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
            if is_confirming_delete {
                if ui
                    .small_button(
                        RichText::new(lang.pick("삭제 확인", "Confirm Delete", "削除確認"))
                            .color(GLASS_DANGER),
                    )
                    .clicked()
                {
                    commands.push(EditorUiCommand::SoftDeletePreset(summary.id.clone()));
                    state.presets.confirm_delete_id = None;
                    state.presets.trash_needs_refresh = true;
                }
                if ui
                    .small_button(lang.pick("취소", "Cancel", "キャンセル"))
                    .clicked()
                {
                    state.presets.confirm_delete_id = None;
                }
            } else {
                if ui
                    .small_button(lang.pick("이름", "Rename", "改名"))
                    .clicked()
                {
                    state.presets.renaming_id = Some(summary.id.clone());
                    state.presets.rename_buffer = summary.name.clone();
                }
                if ui
                    .small_button(lang.pick("복제", "Duplicate", "複製"))
                    .clicked()
                {
                    commands.push(EditorUiCommand::DuplicatePreset(summary.id.clone()));
                }
                if ui
                    .small_button(lang.pick("내보내기", "Export", "出力"))
                    .clicked()
                {
                    commands.push(EditorUiCommand::ExportJsonFile {
                        preset_id: Some(summary.id.clone()),
                    });
                }
                if ui
                    .small_button(lang.pick("삭제", "Delete", "削除"))
                    .clicked()
                {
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
    let lang = state.ui_lang;
    let btn_side = (super::panel_font_size_px(state.font_size_px) + 7.0)
        .round()
        .clamp(19.0, 26.0);
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.presets.rename_buffer)
                .desired_width((ui.available_width() - btn_side * 2.0 - 16.0).max(64.0)),
        );
        let commit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || icon_button(
                ui,
                IconKind::Check,
                Vec2::splat(btn_side),
                GLASS_ACCENT,
                true,
                lang.pick("이름 변경 적용", "Apply rename", "名前変更を適用"),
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
            lang.pick("취소", "Cancel", "キャンセル"),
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
    let lang = state.ui_lang;
    let was_open = state.presets.trash_open;
    let trash_lbl = lang.pick("휴지통", "Trash", "ゴミ箱");
    let header_label = if state.presets.trash_cache.is_empty() {
        trash_lbl.to_owned()
    } else {
        format!("{trash_lbl} ({})", state.presets.trash_cache.len())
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
    let lang = state.ui_lang;
    ui.horizontal(|ui| {
        if ui
            .small_button(lang.pick("새로고침", "Refresh", "更新"))
            .clicked()
        {
            state.presets.trash_needs_refresh = true;
        }
        if !state.presets.trash_cache.is_empty() {
            if state.presets.confirm_empty_trash {
                if ui
                    .small_button(
                        RichText::new(lang.pick("비우기 확인", "Confirm Empty", "空にする"))
                            .color(GLASS_DANGER),
                    )
                    .clicked()
                {
                    commands.push(EditorUiCommand::EmptyTrash);
                    state.presets.confirm_empty_trash = false;
                    state.presets.trash_needs_refresh = true;
                }
                if ui
                    .small_button(lang.pick("취소", "Cancel", "キャンセル"))
                    .clicked()
                {
                    state.presets.confirm_empty_trash = false;
                }
            } else if ui
                .small_button(lang.pick("비우기", "Empty Trash", "ゴミ箱を空にする"))
                .clicked()
            {
                state.presets.confirm_empty_trash = true;
            }
        }
    });

    if state.presets.trash_cache.is_empty() {
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "휴지통이 비어 있습니다.",
                "Trash is empty.",
                "ゴミ箱は空です。",
            ),
        );
        return;
    }

    let entries: Vec<TrashEntry> = state.presets.trash_cache.clone();
    egui::ScrollArea::vertical()
        .id_salt("mp_trash_scroll")
        .max_height(120.0)
        .show(ui, |ui| {
            for entry in entries {
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 110.0).max(60.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "[{}] {}",
                                        house_size_short(entry.size),
                                        entry.name
                                    ))
                                    .small(),
                                )
                                .truncate(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(
                                RichText::new(lang.pick("삭제", "Purge", "完全削除"))
                                    .color(GLASS_DANGER),
                            )
                            .clicked()
                        {
                            commands.push(EditorUiCommand::PurgeTrashEntry {
                                size: entry.size,
                                file_name: entry.file_name.clone(),
                            });
                            state.presets.trash_needs_refresh = true;
                        }
                        if ui
                            .small_button(lang.pick("복원", "Restore", "復元"))
                            .clicked()
                        {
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
    if state.pending_size_change.is_some() {
        draw_size_change_confirm_modal(ctx, state, data, commands);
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
    let lang = state.ui_lang;
    egui::Window::new(lang.pick(
        "새 프리셋 만들기",
        "Create New Preset",
        "新規プリセット作成",
    ))
    .id(egui::Id::new("mp_modal_new_preset"))
    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
    .collapsible(false)
    .resizable(false)
    .frame(modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.set_min_width(340.0);
        egui::Grid::new("mp_new_preset_grid")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                ui.label(lang.pick("프리셋 이름", "Preset Name", "プリセット名"));
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_preset_modal.name)
                        .desired_width(210.0),
                );
                ui.end_row();

                ui.label(lang.pick("하우징 크기", "House Size", "ハウスサイズ"));
                egui::ComboBox::from_id_salt("mp_new_size")
                    .width(210.0)
                    .truncate()
                    .selected_text(house_size_label(lang, state.new_preset_modal.size))
                    .show_ui(ui, |ui| {
                        for size in HouseSize::ALL {
                            ui.selectable_value(
                                &mut state.new_preset_modal.size,
                                size,
                                house_size_label(lang, size),
                            );
                        }
                    });
                let modal_size = state.new_preset_modal.size;
                let reno_id = state.new_preset_modal.renovation_row_id;
                if reno_id != 0 {
                    let valid = data
                        .catalog
                        .and_then(|c| c.renovations.iter().find(|r| r.row_id == reno_id))
                        .map_or_else(
                            || renovation_row_size(reno_id) == Some(modal_size),
                            |r| r.matches_size(modal_size),
                        );
                    if !valid {
                        state.new_preset_modal.renovation_row_id = 0;
                    }
                }
                ui.end_row();

                ui.label(lang.pick("거주 구역", "District", "ハウジングエリア"));
                egui::ComboBox::from_id_salt("mp_new_district")
                    .width(210.0)
                    .truncate()
                    .selected_text(district_label(lang, state.new_preset_modal.district))
                    .show_ui(ui, |ui| {
                        for dist in ALL_DISTRICTS {
                            ui.selectable_value(
                                &mut state.new_preset_modal.district,
                                dist,
                                district_label(lang, dist),
                            );
                        }
                    });
                ui.end_row();

                ui.label(lang.pick("리노베이션", "Renovation", "リフォーム"));
                if state.new_preset_modal.size.is_single_room() {
                    state.new_preset_modal.renovation_row_id = 0;
                    ui.colored_label(
                        GLASS_MUTED,
                        lang.pick(
                            "단일 실내 (기본값 고정)",
                            "Single room (Default fixed)",
                            "単一室 (標準固定)",
                        ),
                    );
                } else {
                    draw_renovation_combo(
                        ui,
                        "mp_new_reno",
                        state.new_preset_modal.size,
                        &mut state.new_preset_modal.renovation_row_id,
                        data.catalog,
                        lang,
                    );
                }
                ui.end_row();
            });

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let valid = !state.new_preset_modal.name.trim().is_empty();
                if ui
                    .add_enabled(
                        valid,
                        egui::Button::new(lang.pick("생성", "Create", "作成")),
                    )
                    .clicked()
                {
                    commands.push(EditorUiCommand::CreateBlankPreset {
                        name: state.new_preset_modal.name.trim().to_owned(),
                        size: state.new_preset_modal.size,
                        district: state.new_preset_modal.district,
                        renovation_row_id: state.new_preset_modal.renovation_row_id,
                    });
                    state.new_preset_modal.open = false;
                }
                if ui
                    .button(lang.pick("취소", "Cancel", "キャンセル"))
                    .clicked()
                {
                    state.new_preset_modal.open = false;
                }
            });
        });
    });
}

fn draw_renovation_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    size: HouseSize,
    row_id: &mut u16,
    catalog: Option<&crate::catalog::HousingCatalog>,
    lang: UiLanguage,
) {
    let default_lbl = lang.pick(
        "구역 기본 구조 (0)",
        "District Default (0)",
        "エリア標準構造 (0)",
    );
    let fallback_prefix = lang.pick("리노베이션", "Renovation", "リフォーム");
    let selected_text = if *row_id == 0 {
        default_lbl.to_owned()
    } else {
        catalog
            .and_then(|c| c.renovations.iter().find(|r| r.row_id == *row_id))
            .map(|r| format!("#{}: {}", r.row_id, r.name))
            .unwrap_or_else(|| format!("{fallback_prefix} #{row_id}"))
    };
    egui::ComboBox::from_id_salt(id_salt)
        .width(210.0)
        .truncate()
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            ui.selectable_value(row_id, 0, default_lbl);
            if let Some(cat) = catalog {
                for r in cat.renovations_for_size(size) {
                    ui.selectable_value(row_id, r.row_id, format!("#{}: {}", r.row_id, r.name));
                }
            } else {
                for id in (1..=21u16).filter(|&id| renovation_row_size(id) == Some(size)) {
                    ui.selectable_value(row_id, id, format!("{fallback_prefix} #{id}"));
                }
            }
        });
}

fn draw_save_as_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    egui::Window::new(lang.pick("다른 이름으로 저장", "Save Preset As", "名前を付けて保存"))
        .id(egui::Id::new("mp_modal_save_as"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            ui.set_min_width(300.0);
            ui.label(lang.pick("새 프리셋 이름:", "New preset name:", "新しいプリセット名:"));
            ui.add(egui::TextEdit::singleline(&mut state.save_as_modal.name).desired_width(280.0));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !state.save_as_modal.name.trim().is_empty();
                    if ui
                        .add_enabled(valid, egui::Button::new(lang.pick("저장", "Save", "保存")))
                        .clicked()
                    {
                        commands.push(EditorUiCommand::SavePresetAs {
                            new_name: state.save_as_modal.name.trim().to_owned(),
                        });
                        state.save_as_modal.open = false;
                    }
                    if ui
                        .button(lang.pick("취소", "Cancel", "キャンセル"))
                        .clicked()
                    {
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
    let lang = state.ui_lang;
    egui::Window::new(lang.pick(
        "world.db 하우징 불러오기 (읽기 전용)",
        "Import from world.db (Read-only)",
        "world.db ハウジング読込 (読取専用)",
    ))
    .id(egui::Id::new("mp_modal_world_db"))
    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
    .collapsible(false)
    .resizable(true)
    .default_size(Vec2::new(620.0, 420.0))
    .frame(modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if state.world_db_browser.db_path_label.is_empty() {
                    lang.pick("파일을 선택하세요", "Select a file", "ファイルを選択")
                } else {
                    &state.world_db_browser.db_path_label
                })
                .small()
                .color(GLASS_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(lang.pick(
                        "다른 world.db 열기...",
                        "Open another world.db...",
                        "別の world.db を開く...",
                    ))
                    .clicked()
                {
                    commands.push(EditorUiCommand::BrowseWorldDbFile);
                }
            });
        });

        if let Some(err) = &state.world_db_browser.error {
            ui.colored_label(GLASS_DANGER, err);
        }

        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.world_db_browser.search)
                    .desired_width(220.0)
                    .hint_text(lang.pick(
                        "이름 · 소유자 · Land ID 검색...",
                        "Search name, owner, Land ID...",
                        "名前・所有者・Land ID 検索...",
                    )),
            );
            ui.label(lang.pick(
                "프리셋 이름(선택):",
                "Preset name (opt):",
                "プリセット名(任意):",
            ));
            ui.add(
                egui::TextEdit::singleline(&mut state.world_db_browser.custom_name)
                    .desired_width(170.0)
                    .hint_text(lang.pick(
                        "비워두면 자동 이름",
                        "Blank for auto name",
                        "空欄で自動命名",
                    )),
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
            ui.colored_label(
                GLASS_MUTED,
                lang.pick(
                    "표시할 하우징 데이터가 없습니다.",
                    "No housing estates to display.",
                    "表示するハウジングデータがありません。",
                ),
            );
        } else {
            draw_estate_table(ui, state, &rows, commands);
        }

        ui.separator();
        ui.horizontal(|ui| {
            let footer_text = match lang {
                UiLanguage::Ko => format!("총 {}개 하우징 (world.db는 읽기 전용)", rows.len()),
                UiLanguage::En => format!("{} estates (world.db is read-only)", rows.len()),
                UiLanguage::Ja => format!("全 {}件 (world.db は読取専用)", rows.len()),
            };
            ui.label(RichText::new(footer_text).small().color(GLASS_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(lang.pick("닫기", "Close", "閉じる")).clicked() {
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
    let lang = state.ui_lang;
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
                        let loc = format_estate_location(lang, row);
                        if ui
                            .selectable_label(selected, format!("[{size_badge}] {title}"))
                            .clicked()
                        {
                            state.world_db_browser.selected_land_ident = Some(row.land_ident);
                        }
                        let counts = match lang {
                            UiLanguage::Ko => {
                                format!(
                                    "{loc} · 실내 {} / 실외 {}",
                                    row.indoor_count, row.outdoor_count
                                )
                            }
                            UiLanguage::En => {
                                format!(
                                    "{loc} · In {} / Out {}",
                                    row.indoor_count, row.outdoor_count
                                )
                            }
                            UiLanguage::Ja => {
                                format!(
                                    "{loc} · 室内 {} / 庭 {}",
                                    row.indoor_count, row.outdoor_count
                                )
                            }
                        };
                        ui.small(RichText::new(counts).color(GLASS_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button(
                                    RichText::new(lang.pick("불러오기", "Import", "読込"))
                                        .color(GLASS_ACCENT),
                                )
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

fn format_estate_location(lang: UiLanguage, row: &EstateSummaryRow) -> String {
    let dist = HousingDistrict::from_ward_territory(row.territory_type_id)
        .map(|d| district_label(lang, d))
        .unwrap_or_else(|| lang.pick("구역", "District", "エリア"));
    match (row.ward_index, row.plot_index, row.room_number) {
        (Some(w), Some(p), Some(r)) if r > 0 => match lang {
            UiLanguage::Ko => format!("{dist} {w}구 {p}번지 {r}호"),
            UiLanguage::En => format!("{dist} W{w} P{p} #{r}"),
            UiLanguage::Ja => format!("{dist} {w}区 {p}番地 {r}号室"),
        },
        (Some(w), Some(p), _) => match lang {
            UiLanguage::Ko => format!("{dist} {w}구 {p}번지"),
            UiLanguage::En => format!("{dist} W{w} P{p}"),
            UiLanguage::Ja => format!("{dist} {w}区 {p}番地"),
        },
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
    let lang = state.ui_lang;
    let prompt_line = match lang {
        UiLanguage::Ko => {
            let action_desc = match &pending {
                PendingUnsavedAction::CloseApp => "프로그램을 종료하기 전에",
                PendingUnsavedAction::NewPreset => "새 프리셋을 만들기 전에",
                PendingUnsavedAction::OpenPreset(_) => "다른 프리셋을 열기 전에",
                PendingUnsavedAction::ImportJson => "JSON을 가져오기 전에",
                PendingUnsavedAction::ImportWorldDb => "world.db를 불러오기 전에",
            };
            format!("{action_desc} 변경 사항을 저장하시겠습니까?")
        }
        UiLanguage::En => {
            let action_desc = match &pending {
                PendingUnsavedAction::CloseApp => "exiting",
                PendingUnsavedAction::NewPreset => "creating a new preset",
                PendingUnsavedAction::OpenPreset(_) => "opening another preset",
                PendingUnsavedAction::ImportJson => "importing JSON",
                PendingUnsavedAction::ImportWorldDb => "importing from world.db",
            };
            format!("Save changes before {action_desc}?")
        }
        UiLanguage::Ja => {
            let action_desc = match &pending {
                PendingUnsavedAction::CloseApp => "終了する前に",
                PendingUnsavedAction::NewPreset => "新規プリセット作成前に",
                PendingUnsavedAction::OpenPreset(_) => "別のプリセットを開く前に",
                PendingUnsavedAction::ImportJson => "JSON インポート前に",
                PendingUnsavedAction::ImportWorldDb => "world.db 読込前に",
            };
            format!("{action_desc}変更を保存しますか？")
        }
    };
    let dirty_msg = match lang {
        UiLanguage::Ko => format!(
            "'{}' 프리셋에 저장되지 않은 편집 내용이 있습니다.",
            data.session.document.meta.name
        ),
        UiLanguage::En => format!(
            "Preset '{}' has unsaved changes.",
            data.session.document.meta.name
        ),
        UiLanguage::Ja => format!(
            "プリセット「{}」に未保存の変更があります。",
            data.session.document.meta.name
        ),
    };

    egui::Window::new(lang.pick("저장하지 않은 변경 사항", "Unsaved Changes", "未保存の変更"))
        .id(egui::Id::new("mp_modal_unsaved"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            ui.set_min_width(340.0);
            ui.colored_label(GLASS_AMBER, dirty_msg);
            ui.label(prompt_line);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(
                            RichText::new(lang.pick(
                                "저장 후 계속",
                                "Save & Continue",
                                "保存して続行",
                            ))
                            .color(GLASS_ACCENT),
                        )
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: true,
                        });
                        state.unsaved_prompt = None;
                    }
                    if ui
                        .button(
                            RichText::new(lang.pick("저장 안 함", "Don't Save", "保存しない"))
                                .color(Color32::from_rgb(240, 150, 110)),
                        )
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: false,
                        });
                        state.unsaved_prompt = None;
                    }
                    if ui
                        .button(lang.pick("취소", "Cancel", "キャンセル"))
                        .clicked()
                    {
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
    let lang = state.ui_lang;
    egui::Window::new(lang.pick(
        "Mirage Prism 종료",
        "Exit Mirage Prism",
        "Mirage Prism を終了",
    ))
    .id(egui::Id::new("mp_modal_quit_confirm"))
    .order(egui::Order::Foreground)
    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
    .collapsible(false)
    .resizable(false)
    .frame(modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.set_min_width(300.0);
        ui.label(lang.pick(
            "프로그램을 종료하시겠습니까?",
            "Are you sure you want to exit?",
            "アプリケーションを終了しますか？",
        ));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(
                        RichText::new(lang.pick("종료", "Exit", "終了"))
                            .strong()
                            .color(GLASS_DANGER),
                    )
                    .clicked()
                {
                    commands.push(EditorUiCommand::ConfirmQuitApp);
                    state.quit_confirm_open = false;
                }
                if ui
                    .button(lang.pick("취소", "Cancel", "キャンセル"))
                    .clicked()
                {
                    state.quit_confirm_open = false;
                }
            });
        });
    });
}

fn draw_size_change_confirm_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some((next_size, district)) = state.pending_size_change else {
        return;
    };
    let lang = state.ui_lang;
    let cur_size = data.session.document.shell.size;
    let transition = format!(
        "{} -> {}",
        house_size_label(lang, cur_size),
        house_size_label(lang, next_size)
    );
    let warn_body = lang.pick(
        "하우징 크기를 변경하면 실내와 실외에 배치된 모든 가구, 그룹, 내·외장재가 초기화됩니다.\n(변경 후 Ctrl+Z 실행 취소로 복구할 수 있습니다.)",
        "Changing house size will wipe all placed interior and exterior furniture, groups, and fixtures.\n(You can restore everything with Ctrl+Z Undo.)",
        "ハウスサイズを変更すると、室内・庭に配置された全ての家具・グループ・内装・外装が初期化されます。\n(変更後 Ctrl+Z で元に戻せます。)",
    );

    egui::Window::new(lang.pick(
        "하우징 크기 변경 확인",
        "Confirm House Size Change",
        "ハウスサイズ変更の確認",
    ))
    .id(egui::Id::new("mp_modal_size_change_confirm"))
    .order(egui::Order::Foreground)
    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
    .collapsible(false)
    .resizable(false)
    .frame(modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.set_min_width(340.0);
        ui.set_max_width(420.0);
        ui.label(RichText::new(transition).strong().color(GLASS_ACCENT));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(warn_body).color(GLASS_AMBER)).wrap());
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(
                        RichText::new(lang.pick(
                            "크기 변경 및 초기화",
                            "Change Size & Reset",
                            "サイズ変更して初期化",
                        ))
                        .strong()
                        .color(GLASS_DANGER),
                    )
                    .clicked()
                {
                    commands.push(EditorUiCommand::ConfirmHouseSizeReset {
                        size: next_size,
                        district,
                    });
                    state.pending_size_change = None;
                }
                if ui
                    .button(lang.pick("취소", "Cancel", "キャンセル"))
                    .clicked()
                {
                    state.pending_size_change = None;
                }
            });
        });
    });
}
