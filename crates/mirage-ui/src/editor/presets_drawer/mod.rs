mod list;
mod trash;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::housing_scene::ids::HouseSize;
use crate::i18n::UiLanguage;
use mirage_housing::editor::repo::{PresetQuery, PresetSort};

use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone};
use super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, PendingUnsavedAction,
    PresetCmd, house_size_label, house_size_short,
};

const WIDE_PRESETS_THRESHOLD: f32 = 640.0;

pub fn draw_presets_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let wide = ui.available_width() >= WIDE_PRESETS_THRESHOLD;
    if wide {
        draw_wide_presets_toolbar(ui, state, data, commands);
    } else {
        ui.label(
            RichText::new(lang.t("presets.title"))
                .strong()
                .color(theme::GLASS_TEXT),
        );
        ui.add_space(theme::sp::S);
        draw_preset_action_buttons(ui, state, data, commands);
    }

    if !wide {
        ui.add_space(theme::sp::S);
        draw_preset_filters(ui, state);
    }
    theme::hairline(ui);

    if state.presets.trash_needs_refresh {
        state.presets.trash_cache = data.repo.list_trash().unwrap_or_default();
        state.presets.trash_needs_refresh = false;
    }

    let query_key = super::state::PresetsQueryKey {
        repo_revision: data.repo.revision(),
        search: state.presets.search.clone(),
        size_filter: state.presets.size_filter,
        sort: state.presets.sort,
    };
    if state.presets.cached_query_key.as_ref() != Some(&query_key) {
        let query = PresetQuery {
            text: query_key.search.clone(),
            size: query_key.size_filter,
            district: None,
            tag: None,
            scope: None,
            sort: query_key.sort,
        };
        state.presets.cached_summaries = data.repo.list(&query).into_iter().cloned().collect();
        state.presets.cached_query_key = Some(query_key);
    }
    let summaries = std::mem::take(&mut state.presets.cached_summaries);

    let panel_px = super::panel_font_size_px(state.prefs.font_size_px);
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
        let card_h_id = egui::Id::new(("mp_presets_card_h", panel_px.to_bits(), wide));
        let cached_card_h = ui
            .data(|d| d.get_temp::<f32>(card_h_id))
            .filter(|&h| h.is_finite() && h > 16.0);
        let uniform_rows =
            state.presets.renaming_id.is_none() && state.presets.confirm_delete_id.is_none();
        if uniform_rows && let Some(card_h) = cached_card_h {
            if wide {
                list::draw_preset_cards_grid_virtual(
                    ui,
                    state,
                    data,
                    &summaries,
                    list::PresetVirtualGridSpec {
                        list_max_h,
                        card_h,
                        card_h_id,
                    },
                    commands,
                );
            } else {
                let row_h = card_h + theme::sp::S;
                theme::VScroll::new("mp_presets_list_scroll")
                    .max_height(list_max_h)
                    .auto_shrink([false, false])
                    .hover_gate(true)
                    .show_rows(ui, row_h, summaries.len(), |ui, row_range| {
                        for summary in &summaries[row_range] {
                            let h = list::draw_preset_card(ui, state, data, summary, commands);
                            ui.add_space(theme::sp::S);
                            if (h - card_h).abs() > 0.5 && h > 16.0 {
                                ui.data_mut(|d| d.insert_temp(card_h_id, h));
                            }
                        }
                    });
            }
        } else {
            let mut max_h = 0.0f32;
            theme::VScroll::new("mp_presets_list_scroll")
                .max_height(list_max_h)
                .auto_shrink([false, false])
                .hover_gate(true)
                .show(ui, |ui| {
                    if wide {
                        max_h = list::draw_preset_cards_grid(ui, state, data, &summaries, commands);
                    } else {
                        for summary in &summaries {
                            max_h = max_h
                                .max(list::draw_preset_card(ui, state, data, summary, commands));
                            ui.add_space(theme::sp::S);
                        }
                    }
                });
            if uniform_rows && max_h > 16.0 {
                ui.data_mut(|d| d.insert_temp(card_h_id, max_h));
            }
        }
    }
    state.presets.cached_summaries = summaries;

    let y_before = ui.cursor().top();
    theme::hairline(ui);
    trash::draw_trash_section(ui, state, data, commands);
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
            lang.t("presets.empty_filtered"),
            Some(lang.t("presets.clear_filter")),
        )
    } else {
        (IconKind::Presets, lang.t("presets.empty_none"), None)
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
    let lang = state.prefs.ui_lang;
    if theme::toned_button(
        ui,
        lang.t("presets.new_btn"),
        ButtonTone::Primary,
        false,
        true,
    )
    .clicked()
    {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::NewPreset, commands);
    }

    if draw_import_json_button(ui, lang).clicked() {
        request_or_prompt_unsaved(state, data, PendingUnsavedAction::ImportJson, commands);
    }
}

fn draw_import_json_button(ui: &mut egui::Ui, lang: UiLanguage) -> egui::Response {
    let label = lang.t("presets.import_btn");
    let tip = lang.t("presets.import_tip");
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
    let icon_w = icon_side + theme::sp::S;
    let w = (theme::sp::L * 2.0 + icon_w + galley.size().x).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let (bg, fg) = if resp.is_pointer_button_down_on() {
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
    let icon_rect = Rect::from_center_size(
        Pos2::new(cursor_x + icon_side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, IconKind::Import, fg);
    cursor_x += icon_w;
    painter.galley(
        Pos2::new(cursor_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.on_hover_text(tip)
}

fn draw_wide_presets_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let avail_w = ui.available_width();
    let panel_px = super::panel_font_size_px(state.prefs.font_size_px);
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
                        .hint_text(lang.t("presets.search_hint")),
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

fn draw_preset_filters(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.prefs.ui_lang;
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
                    .hint_text(lang.t("presets.search_hint")),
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
    let lang = state.prefs.ui_lang;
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
    let lang = state.prefs.ui_lang;
    let all_lbl = lang.t("presets.filter_all");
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
        PresetSort::UpdatedDesc => lang.t("presets.sort_recent"),
        PresetSort::NameAsc => lang.t("presets.sort_name"),
        PresetSort::SizeAsc => lang.t("presets.sort_size"),
        PresetSort::ObjectCountDesc => lang.t("presets.sort_items"),
    }
}

pub(super) fn request_or_prompt_unsaved(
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
        PendingUnsavedAction::RestoreRecovery(id) => {
            commands.push(PresetCmd::RestoreRecovery(id).into())
        }
        PendingUnsavedAction::NewPreset => {
            let shell = &data.session.document.shell;
            state.open_new_preset_modal(shell.size, shell.district);
        }
        PendingUnsavedAction::OpenPreset(id) => {
            commands.push(PresetCmd::OpenPreset(id).into());
        }
        PendingUnsavedAction::ImportJson => {
            commands.push(PresetCmd::ImportJsonFile.into());
        }
        PendingUnsavedAction::CloseApp => {
            commands.push(
                PresetCmd::ResolveUnsaved {
                    action: PendingUnsavedAction::CloseApp,
                    save_first: false,
                }
                .into(),
            );
        }
    }
}
