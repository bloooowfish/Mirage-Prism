use egui::{
    Align2, Color32, CornerRadius, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::catalog::search::fold_text;
use crate::catalog::types::renovation_row_size;
use crate::db::EstateSummaryRow;
use crate::editor::document::PresetId;
use crate::editor::repo::{PresetQuery, PresetSort, PresetSummary, TrashEntry};
use crate::i18n::UiLanguage;
use crate::scene::ids::{HouseSize, HousingDistrict};

use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone};
use super::{
    ALL_DISTRICTS, DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState,
    PendingUnsavedAction, district_label, house_size_label, house_size_short,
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
        ui.label(
            RichText::new(lang.pick("프리셋 관리", "Presets", "プリセット管理"))
                .strong()
                .color(theme::GLASS_TEXT),
        );
        ui.add_space(theme::sp::S);
        draw_preset_action_buttons(ui, state, data, commands);
    }

    draw_recovery_card_if_any(ui, state, wide, commands);

    if !wide {
        ui.add_space(theme::sp::S);
        draw_preset_filters(ui, state);
    }
    theme::hairline(ui);

    if state.presets.trash_needs_refresh {
        state.presets.trash_cache = data.repo.list_trash().unwrap_or_default();
        state.presets.trash_needs_refresh = false;
    }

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
        draw_presets_empty_state(ui, state, list_max_h, lang);
    } else {
        ui.scope(|ui| {
            ui.spacing_mut().scroll = theme::solid_scroll_style();
            let scroll_rect =
                Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), list_max_h));
            let hover_gate = theme::ScrollHoverGate::begin(
                ui,
                ui.make_persistent_id("mp_presets_list_scroll"),
                scroll_rect,
            );
            let output = egui::ScrollArea::vertical()
                .id_salt("mp_presets_list_scroll")
                .max_height(list_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if wide {
                        draw_preset_cards_grid(ui, state, data, &summaries, commands);
                    } else {
                        for summary in &summaries {
                            draw_preset_card(ui, state, data, summary, commands);
                            ui.add_space(theme::sp::S);
                        }
                    }
                });
            hover_gate.finish(ui, output.state.offset, output.state.velocity());
        });
    }

    let y_before = ui.cursor().top();
    theme::hairline(ui);
    draw_trash_section(ui, state, data, commands);
    let measured_h = (ui.cursor().top() - y_before).max(0.0);
    ui.data_mut(|d| d.insert_temp(trash_cache_id, (state.presets.trash_open, measured_h)));
    if (measured_h - trash_reserve).abs() > 1.0 {
        ui.ctx().request_repaint();
    }
}

fn draw_presets_empty_state(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    list_max_h: f32,
    lang: UiLanguage,
) {
    let has_filter = !state.presets.search.is_empty() || state.presets.size_filter.is_some();
    let (icon, msg, action) = if has_filter {
        (
            IconKind::Search,
            lang.pick(
                "조건에 일치하는 프리셋이 없습니다.",
                "No presets match your filter.",
                "条件に一致するプリセットがありません。",
            ),
            Some(lang.pick("필터 해제", "Clear Filter", "フィルター解除")),
        )
    } else {
        (
            IconKind::Presets,
            lang.pick(
                "저장된 프리셋이 없습니다.\n'+ 새 프리셋'으로 시작하세요.",
                "No saved presets.\nUse '+ New' above to start.",
                "プリセットがありません。\n「+ 新規」から始めてください。",
            ),
            None,
        )
    };
    let avail_w = ui.available_width();
    let mut clear_clicked = false;
    ui.allocate_ui(Vec2::new(avail_w, list_max_h), |ui| {
        ui.set_max_width(avail_w);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        clear_clicked = theme::empty_state(ui, icon, msg, action);
    });
    if clear_clicked && has_filter {
        state.presets.search.clear();
        state.presets.size_filter = None;
    }
}

fn draw_preset_action_buttons(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(theme::sp::S, theme::sp::S);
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
    if theme::toned_button(
        ui,
        lang.pick("+ 새 프리셋", "+ New", "+ 新規"),
        ButtonTone::Primary,
        false,
        true,
    )
    .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::NewPreset, commands);
    }

    draw_import_dropdown_button(ui, state, data, commands);
}

fn draw_import_dropdown_button(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let popup_id = egui::Id::new("mp_presets_import_popup");
    let is_open = ui.memory(|m| m.is_popup_open(popup_id));
    let label = lang.pick("가져오기", "Import", "インポート");
    let resp = draw_dropdown_toned_button(
        ui,
        Some(IconKind::Import),
        label,
        is_open,
        lang.pick(
            "JSON 또는 world.db에서 프리셋 가져오기",
            "Import preset from JSON or world.db",
            "JSON または world.db からインポート",
        ),
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(184.0);
            ui.spacing_mut().item_spacing.y = theme::sp::XS;
            let json_resp = draw_popup_menu_row(
                ui,
                IconKind::Import,
                lang.pick(
                    "MakePlace / Preset JSON",
                    "MakePlace / Preset JSON",
                    "MakePlace / Preset JSON",
                ),
            )
            .on_hover_text(lang.pick(
                "MakePlace / ReMakePlace / 프리셋 JSON 가져오기",
                "Import MakePlace / ReMakePlace / Preset JSON file",
                "MakePlace / ReMakePlace / プリセット JSON をインポート",
            ));
            if json_resp.clicked() {
                ui.memory_mut(|m| m.close_popup());
                request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportJson, commands);
            }

            let db_resp = draw_popup_menu_row(
                ui,
                IconKind::Import,
                lang.pick(
                    "world.db (SQLite)",
                    "world.db (SQLite)",
                    "world.db (SQLite)",
                ),
            )
            .on_hover_text(lang.pick(
                "사설 서버 world.db(SQLite)에서 하우징 읽기 전용 가져오기",
                "Read-only import from Kawari/Foundation world.db (SQLite)",
                "私設サーバー world.db (SQLite) から読取専用インポート",
            ));
            if db_resp.clicked() {
                ui.memory_mut(|m| m.close_popup());
                request_or_prompt_unsaved(
                    state,
                    data,
                    PendingUnsavedAction::ImportWorldDb,
                    commands,
                );
            }
        },
    );
}

fn draw_dropdown_toned_button(
    ui: &mut egui::Ui,
    icon: Option<IconKind>,
    label: &str,
    open: bool,
    tip: &str,
) -> egui::Response {
    let h = theme::control_h(ui);
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, theme::GLASS_TEXT);
    let icon_side = (h * 0.60).clamp(10.0, 15.0);
    let chevron_side = (h * 0.52).clamp(9.0, 13.0);
    let icon_w = if icon.is_some() {
        icon_side + theme::sp::S
    } else {
        0.0
    };
    let w = (theme::sp::L * 2.0 + icon_w + galley.size().x + theme::sp::S + chevron_side).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let (bg, fg) = if open {
        let bg = if resp.hovered() {
            theme::GLASS_ACCENT_TINT_HOVER
        } else {
            theme::GLASS_ACCENT_TINT
        };
        (bg, theme::GLASS_ACCENT_TEXT)
    } else if resp.is_pointer_button_down_on() {
        (theme::GLASS_FILL_PRESSED, Color32::WHITE)
    } else if resp.hovered() {
        (theme::GLASS_FILL_HOVER, Color32::WHITE)
    } else {
        (theme::GLASS_FILL_SUBTLE, theme::GLASS_TEXT)
    };
    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, theme::GLASS_ACCENT),
            StrokeKind::Outside,
        );
    }

    let mut cursor_x = rect.left() + theme::sp::L;
    if let Some(kind) = icon {
        let icon_rect = Rect::from_center_size(
            Pos2::new(cursor_x + icon_side * 0.5, rect.center().y),
            Vec2::splat(icon_side),
        );
        paint_icon(painter, icon_rect, kind, fg);
        cursor_x += icon_side + theme::sp::S;
    }
    painter.galley(
        Pos2::new(cursor_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    let chevron_rect = Rect::from_center_size(
        Pos2::new(
            rect.right() - theme::sp::L - chevron_side * 0.5,
            rect.center().y,
        ),
        Vec2::splat(chevron_side),
    );
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, fg);
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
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
    let ctrl_h = theme::control_h(ui);
    let scale = (panel_px / super::panel_font_size_px(DEFAULT_FONT_SIZE_PX)).max(1.0);
    let single_line = avail_w >= (800.0 * scale);

    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, ctrl_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = ctrl_h;
            ui.spacing_mut().item_spacing.x = theme::sp::M;
            draw_preset_action_buttons_inline(ui, state, data, commands);
            paint_vertical_hairline(ui, ctrl_h);

            let sort_w = (84.0 * scale).round().clamp(78.0, 118.0);
            let chips_reserve = if single_line {
                (236.0 * scale).ceil()
            } else {
                0.0
            };
            let rem_w = ui.available_width();
            let search_w = (rem_w - sort_w - chips_reserve - theme::sp::XL).clamp(80.0, 220.0);
            ui.scope(|ui| {
                theme::apply_recessed_input_visuals(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut state.presets.search)
                        .desired_width(search_w)
                        .hint_text(lang.pick(
                            "프리셋 검색...",
                            "Search presets...",
                            "プリセット検索...",
                        )),
                );
            });
            draw_preset_sort_combo(ui, state, sort_w);

            if single_line {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    draw_size_filter_chips(ui, state);
                });
            }
        },
    );

    if !single_line {
        ui.add_space(theme::sp::S);
        ui.horizontal_wrapped(|ui| {
            draw_size_filter_chips(ui, state);
        });
    }
}

fn paint_vertical_hairline(ui: &mut egui::Ui, h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, (h - 4.0).max(10.0)), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top()),
            Pos2::new(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0, theme::GLASS_HAIRLINE),
    );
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
    ui.add_space(theme::sp::S);
    let resp = theme::section_frame().show(ui, |ui| {
        if wide {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(theme::GLASS_AMBER, &msg);
                if theme::toned_button(ui, restore_lbl, ButtonTone::Primary, false, true).clicked()
                {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if theme::toned_button(ui, discard_lbl, ButtonTone::Secondary, false, true)
                    .clicked()
                {
                    commands.push(EditorUiCommand::DiscardRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
            });
        } else {
            ui.colored_label(theme::GLASS_AMBER, &msg);
            ui.add_space(theme::sp::XS);
            ui.horizontal(|ui| {
                if theme::toned_button(ui, restore_lbl, ButtonTone::Primary, false, true).clicked()
                {
                    commands.push(EditorUiCommand::RestoreRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
                if theme::toned_button(ui, discard_lbl, ButtonTone::Secondary, false, true)
                    .clicked()
                {
                    commands.push(EditorUiCommand::DiscardRecovery(rec.preset_id.clone()));
                    state.recovery_prompt = None;
                }
            });
        }
    });
    theme::paint_left_accent_bar(ui.painter(), resp.response.rect, theme::GLASS_AMBER);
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
    let gap = theme::sp::M;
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
        ui.add_space(theme::sp::S);
    }
}

fn draw_preset_filters(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    let ctrl_h = theme::control_h(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = ctrl_h;
        let avail = ui.available_width();
        let sort_w = (avail * 0.34).clamp(64.0, 108.0);
        let search_w = (avail - sort_w - theme::sp::XL).max(56.0);
        ui.scope(|ui| {
            theme::apply_recessed_input_visuals(ui);
            ui.add(
                egui::TextEdit::singleline(&mut state.presets.search)
                    .desired_width(search_w)
                    .hint_text(lang.pick(
                        "프리셋 검색...",
                        "Search presets...",
                        "プリセット検索...",
                    )),
            );
        });
        draw_preset_sort_combo(ui, state, sort_w);
    });

    ui.add_space(theme::sp::S);
    ui.horizontal_wrapped(|ui| {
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
    let all_lbl = lang.pick("전체", "All", "全て");
    let items: [(Option<HouseSize>, &str, &str); 6] = [
        (None, all_lbl, ""),
        (
            Some(HouseSize::Small),
            house_size_short(HouseSize::Small),
            house_size_label(lang, HouseSize::Small),
        ),
        (
            Some(HouseSize::Medium),
            house_size_short(HouseSize::Medium),
            house_size_label(lang, HouseSize::Medium),
        ),
        (
            Some(HouseSize::Large),
            house_size_short(HouseSize::Large),
            house_size_label(lang, HouseSize::Large),
        ),
        (
            Some(HouseSize::Apartment),
            house_size_short(HouseSize::Apartment),
            house_size_label(lang, HouseSize::Apartment),
        ),
        (
            Some(HouseSize::FcRoom),
            house_size_short(HouseSize::FcRoom),
            house_size_label(lang, HouseSize::FcRoom),
        ),
    ];
    theme::segmented(ui, &mut state.presets.size_filter, &items);
}

fn preset_sort_label(lang: UiLanguage, sort: PresetSort) -> &'static str {
    match sort {
        PresetSort::UpdatedDesc => lang.pick("최신순", "Recent", "更新順"),
        PresetSort::NameAsc => lang.pick("이름순", "Name", "名前順"),
        PresetSort::SizeAsc => lang.pick("크기순", "Size", "サイズ順"),
        PresetSort::ObjectCountDesc => lang.pick("가구수", "Items", "家具数"),
    }
}

#[derive(Clone, Copy)]
struct PresetCardFlags {
    is_active: bool,
    is_dirty: bool,
    show_actions: bool,
    more_menu_id: egui::Id,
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

    let rect_id = egui::Id::new(("mp_preset_card_rect", &summary.id));
    let more_menu_id = egui::Id::new(("mp_preset_more_menu", &summary.id));
    let prev_hovered = ui
        .data(|d| d.get_temp::<Rect>(rect_id))
        .is_some_and(|r| theme::row_hovered_in_scroll(ui, r));
    let more_open = ui.memory(|m| m.is_popup_open(more_menu_id));
    let show_actions = is_active || prev_hovered || more_open;

    let frame = if is_active {
        theme::selected_section_frame()
    } else {
        theme::section_frame()
    };

    let frame_resp = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = theme::sp::XS;

        if is_renaming {
            draw_inline_rename_row(ui, state, &summary.id, commands);
        } else {
            let flags = PresetCardFlags {
                is_active,
                is_dirty,
                show_actions: show_actions && !is_confirming_delete,
                more_menu_id,
            };
            draw_preset_title_and_actions(ui, state, data, summary, flags, commands);
        }

        if is_confirming_delete {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                if theme::toned_button(
                    ui,
                    lang.pick("삭제 확인", "Confirm Delete", "削除確認"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::SoftDeletePreset(summary.id.clone()));
                    state.presets.confirm_delete_id = None;
                    state.presets.trash_needs_refresh = true;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    state.presets.confirm_delete_id = None;
                }
            });
        } else {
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
            ui.add(
                egui::Label::new(RichText::new(meta_line).small().color(theme::GLASS_MUTED))
                    .truncate(),
            );
        }
    });

    let card_rect = frame_resp.response.rect;
    ui.data_mut(|d| d.insert_temp(rect_id, card_rect));
    if is_active {
        theme::paint_left_accent_bar(ui.painter(), card_rect, theme::GLASS_ACCENT);
    }
}

fn draw_preset_title_and_actions(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    summary: &PresetSummary,
    flags: PresetCardFlags,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let ctrl_h = theme::control_h(ui);
    let actions_w = if flags.show_actions {
        ctrl_h * 4.0 + theme::sp::XS * 3.0 + theme::sp::S
    } else {
        0.0
    };
    let dirty_w = if flags.is_dirty { 12.0 } else { 0.0 };

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ctrl_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::XS;
            let title_max_w = (ui.available_width() - actions_w - dirty_w).max(40.0);

            let open_clicked = ui
                .allocate_ui_with_layout(
                    Vec2::new(title_max_w, ctrl_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        draw_clickable_preset_title(
                            ui,
                            &summary.name,
                            flags.is_active,
                            flags.is_dirty,
                            lang,
                            ctrl_h,
                        )
                    },
                )
                .inner;

            if open_clicked && !flags.is_active {
                request_or_prompt_unsaved(
                    state,
                    data,
                    PendingUnsavedAction::OpenPreset(summary.id.clone()),
                    commands,
                );
            }

            if flags.show_actions {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::XS;
                    draw_preset_more_menu(ui, state, summary, flags.more_menu_id);

                    if theme::icon_btn(
                        ui,
                        IconKind::Trash,
                        ButtonTone::Danger,
                        true,
                        lang.pick("삭제", "Delete", "削除"),
                    )
                    .clicked()
                    {
                        state.presets.confirm_delete_id = Some(summary.id.clone());
                        state.presets.renaming_id = None;
                    }

                    if theme::icon_btn(
                        ui,
                        IconKind::Export,
                        ButtonTone::Ghost,
                        true,
                        lang.pick("JSON 내보내기", "Export JSON", "JSON エクスポート"),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::ExportJsonFile {
                            preset_id: Some(summary.id.clone()),
                        });
                    }

                    if theme::icon_btn(
                        ui,
                        IconKind::Duplicate,
                        ButtonTone::Ghost,
                        true,
                        lang.pick("복제", "Duplicate", "複製"),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::DuplicatePreset(summary.id.clone()));
                    }
                });
            }
        },
    );
}

fn draw_clickable_preset_title(
    ui: &mut egui::Ui,
    name: &str,
    is_active: bool,
    is_dirty: bool,
    lang: UiLanguage,
    ctrl_h: f32,
) -> bool {
    let row_hovered = theme::row_hovered_in_scroll(ui, ui.max_rect());
    if !is_active && row_hovered {
        let icon_side = (ctrl_h * 0.54).clamp(9.0, 12.0);
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(icon_side), Sense::hover());
        paint_icon(
            ui.painter(),
            icon_rect,
            IconKind::ChevronRight,
            theme::GLASS_ACCENT,
        );
    }

    let label = egui::Label::new(RichText::new(name).strong().color(theme::GLASS_TEXT))
        .truncate()
        .selectable(false)
        .sense(if is_active {
            Sense::hover()
        } else {
            Sense::click()
        });
    let resp = ui.add(label);

    if !is_active && (resp.hovered() || resp.has_focus()) {
        let y = resp.rect.bottom() - 1.0;
        ui.painter().line_segment(
            [
                Pos2::new(resp.rect.left(), y),
                Pos2::new(resp.rect.right(), y),
            ],
            Stroke::new(1.0, theme::GLASS_TEXT_DIM),
        );
    }

    if is_dirty {
        let (dot_rect, dot_resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_rect.center(), 3.0, theme::GLASS_AMBER);
        dot_resp.on_hover_text(lang.pick(
            "저장되지 않은 변경 사항",
            "Unsaved changes",
            "未保存の変更",
        ));
    }

    let clicked = resp.clicked();
    let _ = resp.on_hover_ui(|ui| {
        if is_active {
            ui.label(name);
        } else {
            ui.label(format!(
                "{name} — {}",
                lang.pick("클릭하여 열기", "Click to open", "クリックで開く")
            ));
        }
    });
    clicked
}

fn draw_preset_more_menu(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    summary: &PresetSummary,
    more_menu_id: egui::Id,
) {
    let lang = state.ui_lang;
    let more_resp = theme::icon_btn(
        ui,
        IconKind::MoreHoriz,
        ButtonTone::Ghost,
        true,
        lang.pick("더 보기", "More actions", "その他"),
    );
    if more_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(more_menu_id));
    }
    egui::popup_below_widget(
        ui,
        more_menu_id,
        &more_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(136.0);
            if draw_popup_menu_row(
                ui,
                IconKind::Presets,
                lang.pick("이름 변경", "Rename", "改名"),
            )
            .clicked()
            {
                state.presets.renaming_id = Some(summary.id.clone());
                state.presets.rename_buffer = summary.name.clone();
                state.presets.confirm_delete_id = None;
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}

fn draw_popup_menu_row(ui: &mut egui::Ui, icon: IconKind, label: &str) -> egui::Response {
    let h = theme::control_h(ui);
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let (bg, fg) = if resp.is_pointer_button_down_on() {
        (theme::GLASS_FILL_PRESSED, Color32::WHITE)
    } else if resp.hovered() {
        (theme::GLASS_FILL_HOVER, theme::GLASS_TEXT)
    } else {
        (Color32::TRANSPARENT, theme::GLASS_TEXT)
    };
    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    let icon_side = (h * 0.62).clamp(10.0, 16.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(
            rect.left() + theme::sp::M + icon_side * 0.5,
            rect.center().y,
        ),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, icon, fg);
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let galley = painter.layout_no_wrap(label.to_owned(), font, fg);
    let text_x = icon_rect.right() + theme::sp::M;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_x, rect.top() + 1.0),
        Pos2::new(
            (rect.right() - theme::sp::S).max(text_x),
            rect.bottom() - 1.0,
        ),
    );
    painter.with_clip_rect(text_clip).galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}

fn draw_inline_rename_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    id: &PresetId,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let btn_side = theme::control_h(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let resp = ui
            .scope(|ui| {
                theme::apply_recessed_input_visuals(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut state.presets.rename_buffer)
                        .desired_width((ui.available_width() - btn_side * 2.0 - 16.0).max(64.0)),
                )
            })
            .inner;
        let commit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || theme::icon_btn(
                ui,
                IconKind::Check,
                ButtonTone::Primary,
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
        if theme::icon_btn(
            ui,
            IconKind::Close,
            ButtonTone::Secondary,
            true,
            lang.pick("취소", "Cancel", "キャンセル"),
        )
        .clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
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

    let bar_h = theme::control_h(ui);
    let bar_w = ui.available_width().max(80.0);
    let (bar_rect, bar_resp) = ui.allocate_exact_size(Vec2::new(bar_w, bar_h), Sense::click());
    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bar_resp.hovered() {
        painter.rect_filled(bar_rect, cr, theme::GLASS_ROW_HOVER);
    }
    let icon_side = (bar_h * 0.62).clamp(10.0, 16.0);
    let fg = if bar_resp.hovered() || was_open {
        theme::GLASS_TEXT
    } else {
        theme::GLASS_TEXT_DIM
    };
    let trash_rect = Rect::from_center_size(
        Pos2::new(
            bar_rect.left() + theme::sp::S + icon_side * 0.5,
            bar_rect.center().y,
        ),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, trash_rect, IconKind::Trash, fg);

    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(DEFAULT_FONT_SIZE_PX));
    let galley = painter.layout_no_wrap(header_label, font, fg);
    let text_x = trash_rect.right() + theme::sp::M;
    painter.galley(
        Pos2::new(text_x, bar_rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );

    let chevron = if was_open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let chevron_side = (bar_h * 0.55).clamp(9.0, 14.0);
    let chevron_rect = Rect::from_center_size(
        Pos2::new(
            bar_rect.right() - theme::sp::S - chevron_side * 0.5,
            bar_rect.center().y,
        ),
        Vec2::splat(chevron_side),
    );
    paint_icon(painter, chevron_rect, chevron, theme::GLASS_MUTED);

    if bar_resp.clicked() {
        state.presets.trash_open = !was_open;
    }

    if state.presets.trash_open {
        if !was_open || state.presets.trash_needs_refresh {
            state.presets.trash_cache = data.repo.list_trash().unwrap_or_default();
            state.presets.trash_needs_refresh = false;
        }
        ui.add_space(theme::sp::S);
        draw_trash_body(ui, state, commands);
    }
}

fn draw_trash_body(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        if theme::toned_button(
            ui,
            lang.pick("새로고침", "Refresh", "更新"),
            ButtonTone::Secondary,
            false,
            true,
        )
        .clicked()
        {
            state.presets.trash_needs_refresh = true;
        }
        if !state.presets.trash_cache.is_empty() {
            if state.presets.confirm_empty_trash {
                if theme::toned_button(
                    ui,
                    lang.pick("비우기 확인", "Confirm Empty", "空にする"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::EmptyTrash);
                    state.presets.confirm_empty_trash = false;
                    state.presets.trash_needs_refresh = true;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    state.presets.confirm_empty_trash = false;
                }
            } else if theme::toned_button(
                ui,
                lang.pick("비우기", "Empty Trash", "ゴミ箱を空にする"),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                state.presets.confirm_empty_trash = true;
            }
        }
    });

    if state.presets.trash_cache.is_empty() {
        ui.add_space(theme::sp::S);
        ui.colored_label(
            theme::GLASS_MUTED,
            lang.pick(
                "휴지통이 비어 있습니다.",
                "Trash is empty.",
                "ゴミ箱は空です。",
            ),
        );
        return;
    }

    ui.add_space(theme::sp::S);
    let row_h = theme::row_h(ui);
    let entries: Vec<TrashEntry> = state.presets.trash_cache.clone();
    egui::ScrollArea::vertical()
        .id_salt("mp_trash_scroll")
        .max_height(120.0)
        .show(ui, |ui| {
            for entry in entries {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::S;
                    let text_w = (ui.available_width() - 120.0).max(60.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, row_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "[{}] {}",
                                        house_size_short(entry.size),
                                        entry.name
                                    ))
                                    .small()
                                    .color(theme::GLASS_TEXT),
                                )
                                .truncate(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::sp::S;
                        if theme::toned_button(
                            ui,
                            lang.pick("삭제", "Purge", "完全削除"),
                            ButtonTone::Danger,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            commands.push(EditorUiCommand::PurgeTrashEntry {
                                size: entry.size,
                                file_name: entry.file_name.clone(),
                            });
                            state.presets.trash_needs_refresh = true;
                        }
                        if theme::toned_button(
                            ui,
                            lang.pick("복원", "Restore", "復元"),
                            ButtonTone::Secondary,
                            false,
                            true,
                        )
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
    .frame(theme::modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        theme::apply_recessed_input_visuals(ui);
        ui.set_min_width(340.0);
        egui::Grid::new("mp_new_preset_grid")
            .num_columns(2)
            .spacing([theme::sp::L, theme::sp::L])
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
                        theme::GLASS_MUTED,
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

        ui.add_space(theme::sp::L);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::M;
                let valid = !state.new_preset_modal.name.trim().is_empty();
                if theme::toned_button(
                    ui,
                    lang.pick("생성", "Create", "作成"),
                    ButtonTone::Primary,
                    false,
                    valid,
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
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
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
        .frame(theme::modal_frame())
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            theme::apply_recessed_input_visuals(ui);
            ui.set_min_width(300.0);
            ui.label(lang.pick("새 프리셋 이름:", "New preset name:", "新しいプリセット名:"));
            ui.add(egui::TextEdit::singleline(&mut state.save_as_modal.name).desired_width(280.0));
            ui.add_space(theme::sp::L);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let valid = !state.save_as_modal.name.trim().is_empty();
                    if theme::toned_button(
                        ui,
                        lang.pick("저장", "Save", "保存"),
                        ButtonTone::Primary,
                        false,
                        valid,
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::SavePresetAs {
                            new_name: state.save_as_modal.name.trim().to_owned(),
                        });
                        state.save_as_modal.open = false;
                    }
                    if theme::toned_button(
                        ui,
                        lang.pick("취소", "Cancel", "キャンセル"),
                        ButtonTone::Secondary,
                        false,
                        true,
                    )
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
    .frame(theme::modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        theme::apply_recessed_input_visuals(ui);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if state.world_db_browser.db_path_label.is_empty() {
                    lang.pick("파일을 선택하세요", "Select a file", "ファイルを選択")
                } else {
                    &state.world_db_browser.db_path_label
                })
                .small()
                .color(theme::GLASS_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::toned_button(
                    ui,
                    lang.pick(
                        "다른 world.db 열기...",
                        "Open another world.db...",
                        "別の world.db を開く...",
                    ),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::BrowseWorldDbFile);
                }
            });
        });

        if let Some(err) = &state.world_db_browser.error {
            ui.colored_label(theme::GLASS_DANGER, err);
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
        theme::hairline(ui);

        let q = fold_text(&state.world_db_browser.search);
        let rows: Vec<EstateSummaryRow> = state
            .world_db_browser
            .estates
            .iter()
            .filter(|r| matches_estate_query(r, &q))
            .cloned()
            .collect();

        if rows.is_empty() {
            ui.scope(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                theme::empty_state(
                    ui,
                    IconKind::Search,
                    lang.pick(
                        "표시할 하우징 데이터가 없습니다.",
                        "No housing estates to display.",
                        "表示するハウジングデータがありません。",
                    ),
                    None,
                );
            });
        } else {
            draw_estate_table(ui, state, &rows, commands);
        }

        theme::hairline(ui);
        ui.horizontal(|ui| {
            let footer_text = match lang {
                UiLanguage::Ko => format!("총 {}개 하우징 (world.db는 읽기 전용)", rows.len()),
                UiLanguage::En => format!("{} estates (world.db is read-only)", rows.len()),
                UiLanguage::Ja => format!("全 {}件 (world.db は読取専用)", rows.len()),
            };
            ui.label(RichText::new(footer_text).small().color(theme::GLASS_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::toned_button(
                    ui,
                    lang.pick("닫기", "Close", "閉じる"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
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
                let frame = if selected {
                    theme::selected_section_frame()
                } else {
                    theme::section_frame()
                };
                frame.show(ui, |ui| {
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
                        ui.small(RichText::new(counts).color(theme::GLASS_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::toned_button(
                                ui,
                                lang.pick("불러오기", "Import", "読込"),
                                ButtonTone::Primary,
                                false,
                                true,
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
                ui.add_space(theme::sp::XS);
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
    let prompt_line = unsaved_prompt_line(lang, &pending);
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
        .frame(theme::modal_frame())
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            ui.set_min_width(340.0);
            ui.colored_label(theme::GLASS_AMBER, dirty_msg);
            ui.label(prompt_line);
            ui.add_space(theme::sp::XL);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    if theme::toned_button(
                        ui,
                        lang.pick("저장 후 계속", "Save & Continue", "保存して続行"),
                        ButtonTone::Primary,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: true,
                        });
                        state.unsaved_prompt = None;
                    }
                    let dont_save_btn = egui::Button::new(
                        RichText::new(lang.pick("저장 안 함", "Don't Save", "保存しない"))
                            .color(theme::GLASS_WARN_TEXT),
                    )
                    .fill(theme::GLASS_FILL_SUBTLE)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(theme::radius::CTRL))
                    .min_size(Vec2::new(0.0, theme::control_h(ui)));
                    if ui.add(dont_save_btn).clicked() {
                        commands.push(EditorUiCommand::ResolveUnsaved {
                            action: pending.clone(),
                            save_first: false,
                        });
                        state.unsaved_prompt = None;
                    }
                    if theme::toned_button(
                        ui,
                        lang.pick("취소", "Cancel", "キャンセル"),
                        ButtonTone::Secondary,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        state.unsaved_prompt = None;
                    }
                });
            });
        });
}

fn unsaved_prompt_line(lang: UiLanguage, pending: &PendingUnsavedAction) -> String {
    match lang {
        UiLanguage::Ko => {
            let action_desc = match pending {
                PendingUnsavedAction::CloseApp => "프로그램을 종료하기 전에",
                PendingUnsavedAction::NewPreset => "새 프리셋을 만들기 전에",
                PendingUnsavedAction::OpenPreset(_) => "다른 프리셋을 열기 전에",
                PendingUnsavedAction::ImportJson => "JSON을 가져오기 전에",
                PendingUnsavedAction::ImportWorldDb => "world.db를 불러오기 전에",
            };
            format!("{action_desc} 변경 사항을 저장하시겠습니까?")
        }
        UiLanguage::En => {
            let action_desc = match pending {
                PendingUnsavedAction::CloseApp => "exiting",
                PendingUnsavedAction::NewPreset => "creating a new preset",
                PendingUnsavedAction::OpenPreset(_) => "opening another preset",
                PendingUnsavedAction::ImportJson => "importing JSON",
                PendingUnsavedAction::ImportWorldDb => "importing from world.db",
            };
            format!("Save changes before {action_desc}?")
        }
        UiLanguage::Ja => {
            let action_desc = match pending {
                PendingUnsavedAction::CloseApp => "終了する前に",
                PendingUnsavedAction::NewPreset => "新規プリセット作成前に",
                PendingUnsavedAction::OpenPreset(_) => "別のプリセットを開く前に",
                PendingUnsavedAction::ImportJson => "JSON インポート前に",
                PendingUnsavedAction::ImportWorldDb => "world.db 読込前に",
            };
            format!("{action_desc}変更を保存しますか？")
        }
    }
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
    .frame(theme::modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.set_min_width(300.0);
        ui.label(lang.pick(
            "프로그램을 종료하시겠습니까?",
            "Are you sure you want to exit?",
            "アプリケーションを終了しますか？",
        ));
        ui.add_space(theme::sp::XL);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::M;
                if theme::toned_button(
                    ui,
                    lang.pick("종료", "Exit", "終了"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::ConfirmQuitApp);
                    state.quit_confirm_open = false;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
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
    .frame(theme::modal_frame())
    .show(ctx, |ui| {
        super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
        ui.set_min_width(340.0);
        ui.set_max_width(420.0);
        ui.label(
            RichText::new(transition)
                .strong()
                .color(theme::GLASS_ACCENT),
        );
        ui.add_space(theme::sp::M);
        ui.add(egui::Label::new(RichText::new(warn_body).color(theme::GLASS_AMBER)).wrap());
        ui.add_space(theme::sp::XL);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::M;
                if theme::toned_button(
                    ui,
                    lang.pick(
                        "크기 변경 및 초기화",
                        "Change Size & Reset",
                        "サイズ変更して初期化",
                    ),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::ConfirmHouseSizeReset {
                        size: next_size,
                        district,
                    });
                    state.pending_size_change = None;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    state.pending_size_change = None;
                }
            });
        });
    });
}
