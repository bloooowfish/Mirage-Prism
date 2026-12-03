use egui::{Rect, RichText, Vec2};

use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{
    UiLanguage, catalog_sort_label as i18n_catalog_sort_label,
    placement_filter_label as i18n_placement_filter_label, role_label as i18n_role_label,
    special_filter_label as i18n_special_filter_label,
};

use super::super::icons::IconKind;
use super::super::theme::{self, ButtonTone};
use super::super::{CatalogCmd, EditorUiCommand, EditorUiState, small_font_size};
use super::CatalogLangChoices;
use super::cache::{active_filter_count, clear_catalog_filters};

const WIDE_CATALOG_THRESHOLD: f32 = 640.0;

pub(crate) fn draw_catalog_toolbar_measured(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Vec<Rect> {
    if ui.available_width() >= WIDE_CATALOG_THRESHOLD {
        let combo_rects = draw_wide_row1_bar(ui, state, scope, lang_choices, commands);
        ui.add_space(theme::sp::XS);
        draw_catalog_row2_chips(ui, state, scope);
        combo_rects
    } else {
        draw_catalog_header(ui, state, lang_choices, commands);
        draw_search_bar(ui, state);
        let combo_rects = draw_narrow_role_and_secondary_filters(ui, state, scope);
        ui.add_space(theme::sp::XS);
        draw_catalog_row2_chips(ui, state, scope);
        combo_rects
    }
}

fn catalog_toolbar_row_height(ui: &egui::Ui) -> f32 {
    let small_h = ui.text_style_height(&egui::TextStyle::Small);
    let pad_y = ui.spacing().button_padding.y * 2.0;
    theme::control_h(ui).max((small_h + pad_y).ceil())
}

fn format_result_count(lang: UiLanguage, count: usize) -> String {
    let count_str = count.to_string();
    lang.tf("catalog.result_count", &[("count", &count_str)])
}

fn format_reset_filters_label(lang: UiLanguage, count: usize) -> String {
    let count_str = count.to_string();
    lang.tf("catalog.reset_filters_count", &[("count", &count_str)])
}

fn draw_wide_row1_bar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Vec<Rect> {
    let lang = state.prefs.ui_lang;
    let avail_w = ui.available_width();
    let gap = theme::sp::S;
    let row_h = catalog_toolbar_row_height(ui);
    let small_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Small)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(small_font_size(state.prefs.font_size_px)));
    let lang_w = if lang_choices.available_langs.is_empty() {
        0.0
    } else {
        (small_font.size * 2.8 + 20.0).round().clamp(52.0, 72.0)
    };
    let count_text = format_result_count(lang, state.catalog.cached_indices.len());
    let count_w = ui
        .painter()
        .layout_no_wrap(count_text.clone(), small_font, theme::GLASS_MUTED)
        .size()
        .x
        .ceil()
        .max(40.0);
    let right_reserve =
        count_w + gap + row_h + gap + if lang_w > 0.0 { lang_w + gap } else { 0.0 } + theme::sp::S;
    let left_budget = (avail_w - right_reserve).max(180.0);
    let combo_count = if scope == ZoneScope::Interior {
        3.0
    } else {
        2.0
    };
    let clear_reserve = if state.catalog.search.is_empty() {
        0.0
    } else {
        row_h + gap
    };
    let max_combo_for_budget =
        ((left_budget - 110.0 - clear_reserve) / combo_count - gap).max(58.0);
    let combo_w = (left_budget * 0.19)
        .floor()
        .clamp(72.0, 110.0)
        .min(max_combo_for_budget);
    let combos_total = combo_w * combo_count + gap * combo_count;
    let search_w = (left_budget - combos_total - clear_reserve - gap).max(96.0);

    let mut combo_rects = Vec::with_capacity(3);
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = gap;

            let resp = ui
                .scope(|ui| {
                    theme::apply_recessed_input_visuals(ui);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.catalog.search)
                            .desired_width(search_w)
                            .hint_text(state.prefs.keybinds.hint_suffix(
                                crate::keybinds::ShortcutAction::FocusCatalogSearch,
                                lang.t("catalog.search_hint"),
                            )),
                    )
                })
                .inner;
            if state.dock.focus_catalog_search {
                resp.request_focus();
                state.dock.focus_catalog_search = false;
            }
            if !state.catalog.search.is_empty()
                && theme::icon_btn(
                    ui,
                    IconKind::Close,
                    ButtonTone::Ghost,
                    true,
                    lang.t("catalog.clear_search"),
                )
                .clicked()
            {
                state.catalog.search.clear();
            }

            combo_rects = draw_catalog_filter_combos(ui, state, scope, combo_w);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = gap;
                draw_catalog_fav_and_lang_controls(
                    ui,
                    state,
                    lang_choices,
                    row_h,
                    lang_w,
                    commands,
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(count_w, row_h),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&count_text).small().color(theme::GLASS_MUTED),
                            )
                            .truncate(),
                        );
                    },
                );
            });
        },
    );
    combo_rects
}

fn draw_catalog_row2_chips(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    let lang = state.prefs.ui_lang;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(theme::sp::S, theme::sp::XS);
        draw_attribute_filter_chips(ui, state);
        let active_count = active_filter_count(&state.catalog, scope);
        if active_count > 0 {
            let reset_lbl = format_reset_filters_label(lang, active_count);
            if theme::toned_button(ui, &reset_lbl, ButtonTone::Ghost, false, true).clicked() {
                clear_catalog_filters(&mut state.catalog);
            }
        }
    });
}

fn draw_catalog_header(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let row_h = catalog_toolbar_row_height(ui);
    let lang_w = 56.0;
    let count_text = format_result_count(lang, state.catalog.cached_indices.len());
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            ui.strong(lang.t("catalog.header_title"));
            ui.label(RichText::new(count_text).small().color(theme::GLASS_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                draw_catalog_fav_and_lang_controls(
                    ui,
                    state,
                    lang_choices,
                    row_h,
                    lang_w,
                    commands,
                );
            });
        },
    );
}

fn draw_catalog_fav_and_lang_controls(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    toggle_side: f32,
    lang_w: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let ui_lang = state.prefs.ui_lang;
    if !lang_choices.available_langs.is_empty() {
        let mut selected_lang = lang_choices.active_lang;
        let mut changed = false;
        egui::ComboBox::from_id_salt("mp_catalog_lang")
            .width(lang_w)
            .selected_text(RichText::new(selected_lang.code().to_uppercase()).small())
            .show_ui(ui, |ui| {
                for &lang in lang_choices.available_langs {
                    if ui
                        .selectable_value(&mut selected_lang, lang, lang.display_label())
                        .changed()
                    {
                        changed = true;
                    }
                }
            })
            .response
            .on_hover_text(ui_lang.t("catalog.game_lang_tip"));
        if changed && selected_lang != lang_choices.active_lang {
            commands.push(CatalogCmd::SetCatalogLanguage(selected_lang).into());
        }
    }

    let fav_on = state.catalog.favorites_only;
    let fav_col = if fav_on {
        theme::GLASS_AMBER
    } else {
        theme::GLASS_MUTED
    };
    if theme::selectable_icon_button(
        ui,
        fav_on,
        IconKind::Star,
        Vec2::splat(toggle_side),
        fav_col,
        ui_lang.t("catalog.favorites_only_tip"),
    )
    .clicked()
    {
        state.catalog.favorites_only = !state.catalog.favorites_only;
    }
}

fn draw_search_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.prefs.ui_lang;
    let clear_side = theme::control_h(ui);
    ui.add_space(theme::sp::S);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let w = (ui.available_width()
            - if state.catalog.search.is_empty() {
                0.0
            } else {
                clear_side + theme::sp::S
            })
        .max(80.0);
        let resp = ui
            .scope(|ui| {
                theme::apply_recessed_input_visuals(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut state.catalog.search)
                        .desired_width(w)
                        .hint_text(state.prefs.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::FocusCatalogSearch,
                            lang.t("catalog.search_hint"),
                        )),
                )
            })
            .inner;
        if state.dock.focus_catalog_search {
            resp.request_focus();
            state.dock.focus_catalog_search = false;
        }
        if !state.catalog.search.is_empty()
            && theme::icon_btn(
                ui,
                IconKind::Close,
                ButtonTone::Ghost,
                true,
                lang.t("catalog.clear_search"),
            )
            .clicked()
        {
            state.catalog.search.clear();
        }
    });
}

fn draw_narrow_role_and_secondary_filters(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Vec<Rect> {
    ui.add_space(theme::sp::S);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(theme::sp::S, theme::sp::XS);
        draw_role_filter_chips(ui, state, scope);
    });

    ui.add_space(theme::sp::XS);
    draw_narrow_filter_combos_row(ui, state, scope)
}

fn draw_role_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    let lang = state.prefs.ui_lang;
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    if theme::toned_button(
        ui,
        lang.t("catalog.role_all"),
        ButtonTone::Secondary,
        effective_role.is_none(),
        true,
    )
    .clicked()
    {
        state.catalog.role = None;
    }
    for &role in CatalogRole::for_scope(scope) {
        let active = effective_role == Some(role);
        if theme::toned_button(
            ui,
            i18n_role_label(lang, role),
            ButtonTone::Secondary,
            active,
            true,
        )
        .clicked()
        {
            state.catalog.role = if active { None } else { Some(role) };
        }
    }
}

fn draw_attribute_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.prefs.ui_lang;
    if theme::toned_button(
        ui,
        lang.t("catalog.filter_light"),
        ButtonTone::Secondary,
        state.catalog.has_light_only,
        true,
    )
    .on_hover_text(lang.t("catalog.filter_light_tip"))
    .clicked()
    {
        state.catalog.has_light_only = !state.catalog.has_light_only;
    }
    if theme::toned_button(
        ui,
        lang.t("catalog.filter_interactive"),
        ButtonTone::Secondary,
        state.catalog.interactive_only,
        true,
    )
    .on_hover_text(lang.t("catalog.filter_interactive_tip"))
    .clicked()
    {
        state.catalog.interactive_only = !state.catalog.interactive_only;
    }
    if theme::toned_button(
        ui,
        lang.t("catalog.filter_dyeable"),
        ButtonTone::Secondary,
        state.catalog.dyeable_only,
        true,
    )
    .on_hover_text(lang.t("catalog.filter_dyeable_tip"))
    .clicked()
    {
        state.catalog.dyeable_only = !state.catalog.dyeable_only;
    }
}

fn draw_narrow_filter_combos_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Vec<Rect> {
    let avail_w = ui.available_width();
    let gap = theme::sp::S;
    let col_w = if scope == ZoneScope::Interior {
        ((avail_w - gap * 2.0) / 3.0).floor().max(60.0)
    } else {
        ((avail_w - gap) / 2.0).floor().max(60.0)
    };
    let row_h = catalog_toolbar_row_height(ui);

    let mut rects = Vec::with_capacity(3);
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = gap;
            rects = draw_catalog_filter_combos(ui, state, scope, col_w);
        },
    );
    rects
}

fn draw_catalog_filter_combos(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    col_w: f32,
) -> Vec<Rect> {
    let lang = state.prefs.ui_lang;
    let mut rects = Vec::with_capacity(3);
    let sort_resp = egui::ComboBox::from_id_salt("mp_catalog_sort")
        .width(col_w)
        .truncate()
        .selected_text(RichText::new(i18n_catalog_sort_label(lang, state.catalog.sort)).small())
        .show_ui(ui, |ui| {
            for sort in [
                CatalogSort::PatchNewest,
                CatalogSort::GameDefault,
                CatalogSort::PatchOldest,
            ] {
                ui.selectable_value(
                    &mut state.catalog.sort,
                    sort,
                    i18n_catalog_sort_label(lang, sort),
                );
            }
        })
        .response
        .on_hover_text(lang.t("catalog.sort_tip"));
    rects.push(sort_resp.rect);

    if scope == ZoneScope::Interior {
        let place_resp = egui::ComboBox::from_id_salt("mp_catalog_placement")
            .width(col_w)
            .truncate()
            .selected_text(
                RichText::new(i18n_placement_filter_label(lang, state.catalog.category)).small(),
            )
            .show_ui(ui, |ui| {
                let choices = [
                    None,
                    Some(PlacementCategory::Floor),
                    Some(PlacementCategory::Table),
                    Some(PlacementCategory::Tabletop),
                    Some(PlacementCategory::WallMounted),
                    Some(PlacementCategory::Rug),
                ];
                for val in choices {
                    ui.selectable_value(
                        &mut state.catalog.category,
                        val,
                        i18n_placement_filter_label(lang, val),
                    );
                }
            })
            .response
            .on_hover_text(lang.t("catalog.placement_tip"));
        rects.push(place_resp.rect);
    }

    let special_resp = egui::ComboBox::from_id_salt("mp_catalog_special")
        .width(col_w)
        .truncate()
        .selected_text(
            RichText::new(i18n_special_filter_label(lang, state.catalog.special)).small(),
        )
        .show_ui(ui, |ui| {
            let choices = [
                None,
                Some(SpecialFilter::AnySpecial),
                Some(SpecialFilter::InteractiveSwitch),
                Some(SpecialFilter::Aquarium),
                Some(SpecialFilter::MaterialSlot),
                Some(SpecialFilter::Vase),
                Some(SpecialFilter::PictureFrame),
                Some(SpecialFilter::BlankPartition),
                Some(SpecialFilter::AnglersCanvas),
                Some(SpecialFilter::Food),
                Some(SpecialFilter::Orchestrion),
                Some(SpecialFilter::NpcPermit),
            ];
            for val in choices {
                ui.selectable_value(
                    &mut state.catalog.special,
                    val,
                    i18n_special_filter_label(lang, val),
                );
            }
        })
        .response
        .on_hover_text(lang.t("catalog.special_tip"));
    rects.push(special_resp.rect);
    rects
}
