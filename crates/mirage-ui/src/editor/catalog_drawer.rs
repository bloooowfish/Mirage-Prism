use std::collections::HashSet;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Vec2};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogQuery, CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{
    UiLanguage, catalog_sort_label as i18n_catalog_sort_label,
    placement_filter_label as i18n_placement_filter_label, role_label as i18n_role_label,
    special_filter_label as i18n_special_filter_label,
};

use super::icons::{IconKind, icon_text_full_width_button, paint_icon, selectable_icon_button};
use super::theme::{self, ButtonTone, Thumb};
use super::ui_prefs::FurnitureFavorite;
use super::{
    CatalogFavMenuState, CatalogFilterKey, EditorUiCommand, EditorUiContext, EditorUiState,
    clamp_font_size, small_font_size,
};

pub const CATALOG_GRID_SPACING: f32 = 5.0;
const WIDE_CATALOG_THRESHOLD: f32 = 640.0;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CatalogTileFlags {
    pub armed: bool,
    pub favorite: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CatalogTileAction {
    pub clicked: bool,
    pub right_clicked: Option<Pos2>,
}

#[cfg(test)]
pub fn catalog_role_label(role: CatalogRole) -> &'static str {
    i18n_role_label(UiLanguage::Ko, role)
}

#[cfg(test)]
pub fn catalog_sort_label(sort: CatalogSort) -> &'static str {
    i18n_catalog_sort_label(UiLanguage::Ko, sort)
}

pub fn catalog_grid_tile_height(_tile_w: f32, font_size_px: f32) -> f32 {
    let small_sz = small_font_size(font_size_px);
    (4.0 + theme::thumb(Thumb::Tile) + 3.0 + small_sz.ceil() + 4.0).round()
}

pub(crate) fn catalog_grid_columns(avail_w: f32, font_size_px: f32) -> (usize, f32) {
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(font_size_px);
    let min_tile_w = (60.0 + font_size * 0.5).round();
    let effective_w = avail_w.max(min_tile_w * 2.0);
    let cols = ((effective_w + spacing) / (min_tile_w + spacing))
        .floor()
        .max(2.0) as usize;
    let tile_w = ((effective_w - spacing * (cols as f32 - 1.0)) / cols as f32).max(min_tile_w);
    (cols, tile_w)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CatalogLangChoices<'a> {
    pub active_lang: ExhLang,
    pub available_langs: &'a [ExhLang],
}

pub fn draw_catalog_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let Some(catalog) = data.catalog else {
        state.catalog_fav_menu = None;
        draw_catalog_loading_state(ui, data.catalog_state, lang, commands);
        return;
    };

    let scope = data.session.active_scope();
    let lang_choices = CatalogLangChoices {
        active_lang: catalog.active_lang,
        available_langs: &catalog.available_langs,
    };
    let prev_count = state.catalog.cached_indices.len();
    let _ = draw_catalog_toolbar_measured(ui, state, scope, lang_choices, commands);
    refresh_catalog_cache(state, catalog, scope);
    if state.catalog.cached_indices.len() != prev_count {
        ui.ctx().request_repaint();
    }
    ui.add_space(theme::sp::S);

    let mut just_opened_fav_menu = false;
    if state.catalog.cached_indices.is_empty() {
        draw_catalog_empty_state(ui, state, catalog, scope, lang);
    } else {
        let active_ghost_id = match (data.active_ghost, data.placement_hint) {
            (
                Some(_),
                Some(super::PlacementHint::Furniture {
                    scope: source,
                    catalog_id,
                }),
            ) if source == scope => Some(catalog_id),
            _ => None,
        };
        let right_clicked = draw_catalog_grid(ui, state, data, catalog, active_ghost_id, commands);
        if let Some((catalog_id, pos)) = right_clicked {
            state.catalog_fav_menu = Some(CatalogFavMenuState {
                scope,
                catalog_id,
                pos,
            });
            just_opened_fav_menu = true;
        }
    }

    if state.catalog_fav_menu.is_some() {
        draw_catalog_fav_context_menu(ui, catalog, scope, just_opened_fav_menu, state);
    }
}

fn draw_catalog_empty_state(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    catalog: &HousingCatalog,
    scope: ZoneScope,
    lang: UiLanguage,
) {
    let reset_label = if active_filter_count(&state.catalog, scope) > 0 {
        Some(lang.t("catalog.reset_filters"))
    } else {
        None
    };
    let (icon, empty_msg) = if state.catalog.favorites_only {
        (IconKind::StarOutline, lang.t("catalog.empty_favorites"))
    } else {
        (IconKind::Search, lang.t("catalog.empty_filtered"))
    };
    let reset_clicked = ui
        .scope(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            theme::empty_state(ui, icon, empty_msg, reset_label)
        })
        .inner;
    if reset_clicked {
        clear_catalog_filters(&mut state.catalog);
        refresh_catalog_cache(state, catalog, scope);
        ui.ctx().request_repaint();
    }
}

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
    let lang = state.ui_lang;
    let avail_w = ui.available_width();
    let gap = theme::sp::S;
    let row_h = catalog_toolbar_row_height(ui);
    let small_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Small)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(small_font_size(state.font_size_px)));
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
                            .hint_text(state.keybinds.hint_suffix(
                                crate::keybinds::ShortcutAction::FocusCatalogSearch,
                                lang.t("catalog.search_hint"),
                            )),
                    )
                })
                .inner;
            if state.focus_catalog_search {
                resp.request_focus();
                state.focus_catalog_search = false;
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
    let lang = state.ui_lang;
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

fn draw_catalog_loading_state(
    ui: &mut egui::Ui,
    load_state: &CatalogLoadState,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.strong(lang.t("catalog.loading_heading"));
    theme::hairline(ui);
    ui.add_space(theme::sp::XL);
    match load_state {
        CatalogLoadState::Idle | CatalogLoadState::Loading { .. } => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(lang.t("catalog.loading_status"));
            });
            ui.small(lang.t("catalog.loading_hint"));
        }
        CatalogLoadState::Failed(err) => {
            ui.colored_label(theme::GLASS_AMBER, lang.t("catalog.load_failed"));
            ui.small(err);
            ui.add_space(theme::sp::M);
            if theme::toned_button(
                ui,
                lang.t("catalog.retry"),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                commands.push(EditorUiCommand::RetryCatalogLoad);
            }
        }
        CatalogLoadState::Ready(_) => {
            ui.label(lang.t("catalog.preparing"));
        }
    }
}

fn draw_catalog_header(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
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
    let ui_lang = state.ui_lang;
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
            commands.push(EditorUiCommand::SetCatalogLanguage(selected_lang));
        }
    }

    let fav_on = state.catalog.favorites_only;
    let fav_col = if fav_on {
        theme::GLASS_AMBER
    } else {
        theme::GLASS_MUTED
    };
    if selectable_icon_button(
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
    let lang = state.ui_lang;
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
                        .hint_text(state.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::FocusCatalogSearch,
                            lang.t("catalog.search_hint"),
                        )),
                )
            })
            .inner;
        if state.focus_catalog_search {
            resp.request_focus();
            state.focus_catalog_search = false;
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
    let lang = state.ui_lang;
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
    let lang = state.ui_lang;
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
    let lang = state.ui_lang;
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

fn active_filter_count(cat: &super::CatalogDrawerState, scope: ZoneScope) -> usize {
    usize::from(!cat.search.is_empty())
        + usize::from(cat.role.is_some_and(|r| r.scope() == scope))
        + usize::from(scope == ZoneScope::Interior && cat.category.is_some())
        + usize::from(cat.special.is_some())
        + usize::from(cat.has_light_only)
        + usize::from(cat.interactive_only)
        + usize::from(cat.dyeable_only)
        + usize::from(cat.favorites_only)
}

fn clear_catalog_filters(cat: &mut super::CatalogDrawerState) {
    cat.search.clear();
    cat.role = None;
    cat.category = None;
    cat.special = None;
    cat.has_light_only = false;
    cat.interactive_only = false;
    cat.dyeable_only = false;
    cat.favorites_only = false;
}

fn catalog_cache_is_valid(
    state: &EditorUiState,
    catalog: &HousingCatalog,
    scope: ZoneScope,
) -> bool {
    let Some(cached) = state.catalog.cached_key.as_ref() else {
        return false;
    };
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    let effective_category = if scope == ZoneScope::Exterior {
        None
    } else {
        state.catalog.category
    };
    let favs_match = if state.catalog.favorites_only {
        cached.favorite_filter_ids == state.favorite_furniture.entries
    } else {
        cached.favorite_filter_ids.is_empty()
    };
    cached.lang == catalog.active_lang
        && cached.catalog_len == catalog.furniture.len()
        && cached.scope == scope
        && cached.text == state.catalog.search
        && cached.role == effective_role
        && cached.category == effective_category
        && cached.special == state.catalog.special
        && cached.sort == state.catalog.sort
        && cached.has_light_only == state.catalog.has_light_only
        && cached.interactive_only == state.catalog.interactive_only
        && cached.dyeable_only == state.catalog.dyeable_only
        && cached.favorites_only == state.catalog.favorites_only
        && favs_match
}

pub(crate) fn refresh_catalog_cache(
    state: &mut EditorUiState,
    catalog: &HousingCatalog,
    scope: ZoneScope,
) {
    if catalog_cache_is_valid(state, catalog, scope) {
        return;
    }
    let fav_snapshot = if state.catalog.favorites_only {
        state.favorite_furniture.entries.clone()
    } else {
        Vec::new()
    };
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    let effective_category = if scope == ZoneScope::Exterior {
        None
    } else {
        state.catalog.category
    };
    let key = CatalogFilterKey {
        lang: catalog.active_lang,
        catalog_len: catalog.furniture.len(),
        scope,
        text: state.catalog.search.clone(),
        role: effective_role,
        category: effective_category,
        special: state.catalog.special,
        sort: state.catalog.sort,
        has_light_only: state.catalog.has_light_only,
        interactive_only: state.catalog.interactive_only,
        dyeable_only: state.catalog.dyeable_only,
        favorites_only: state.catalog.favorites_only,
        favorite_filter_ids: fav_snapshot,
    };
    let query = CatalogQuery {
        text: state.catalog.search.clone(),
        domain: Some(scope),
        category: effective_category,
        role: effective_role,
        sub_tags_mask: 0,
        special: state.catalog.special,
        dyeable_only: state.catalog.dyeable_only,
        has_light_only: state.catalog.has_light_only,
        interactive_only: state.catalog.interactive_only,
        hide_npc_permits: false,
        sort: state.catalog.sort,
    };
    let mut indices = catalog.search(&query);
    if state.catalog.favorites_only {
        let fav_set: HashSet<_> = state.favorite_furniture.entries.iter().copied().collect();
        indices.retain(|&idx| {
            let entry = &catalog.furniture[idx];
            fav_set.contains(&FurnitureFavorite {
                scope: entry.domain,
                catalog_id: entry.catalog_id,
            })
        });
    }
    state.catalog.cached_indices = indices;
    state.catalog.cached_key = Some(key);
}

fn draw_catalog_grid(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
    draw_catalog_grid_entries(
        ui,
        state,
        data,
        &catalog.furniture,
        active_ghost_id,
        commands,
    )
}

pub(crate) fn draw_catalog_grid_entries(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    entries: &[FurnitureEntry],
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
    let lang = state.ui_lang;
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(panel_px);
    let content_avail_w = (ui.available_width() - theme::SCROLL_BAR_TOTAL_W).max(120.0);
    let (cols, tile_w) = catalog_grid_columns(content_avail_w, font_size);
    let tile_h = catalog_grid_tile_height(tile_w, font_size);
    let tile_size = Vec2::new(tile_w, tile_h);
    let total = state.catalog.cached_indices.len();
    let row_count = total.div_ceil(cols);
    let fav_set: HashSet<_> = state.favorite_furniture.entries.iter().copied().collect();
    let mut right_clicked = None;
    let mut armed_click = false;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = spacing;
        theme::VScroll::new("mp_catalog_grid_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, tile_h, row_count, |ui, row_range| {
                for row in row_range {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), tile_h),
                        egui::Layout::left_to_right(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            let start = row * cols;
                            let end = (start + cols).min(total);
                            for &entry_idx in &state.catalog.cached_indices[start..end] {
                                let entry = &entries[entry_idx];
                                let flags = CatalogTileFlags {
                                    armed: active_ghost_id == Some(entry.catalog_id),
                                    favorite: fav_set.contains(&FurnitureFavorite {
                                        scope: entry.domain,
                                        catalog_id: entry.catalog_id,
                                    }),
                                };
                                let act = draw_grid_tile(
                                    ui, data, entry, tile_size, flags, font_size, lang,
                                );
                                if act.clicked {
                                    commands.push(EditorUiCommand::ArmPlacementGhost {
                                        scope: entry.domain,
                                        catalog_id: entry.catalog_id,
                                        item_id: entry.item_id,
                                    });
                                    armed_click = true;
                                }
                                if let Some(pos) = act.right_clicked {
                                    right_clicked = Some((entry.catalog_id, pos));
                                }
                            }
                        },
                    );
                }
            });
    });
    if armed_click {
        state.bottom_dock_open = false;
        state.catalog_fav_menu = None;
    }
    right_clicked
}

pub(crate) fn draw_grid_tile(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    tile_size: Vec2,
    flags: CatalogTileFlags,
    font_size_px: f32,
    lang: UiLanguage,
) -> CatalogTileAction {
    let (rect, resp) = ui.allocate_exact_size(tile_size, egui::Sense::click());
    let cr = CornerRadius::same(theme::radius::CARD);
    let bg = if flags.armed {
        if resp.hovered() {
            theme::GLASS_ACCENT_TINT_HOVER
        } else {
            theme::GLASS_ACCENT_TINT
        }
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        super::rgba_glass(255, 255, 255, 5)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);

    let icon_side = theme::thumb(Thumb::Tile);
    let icon_min = Pos2::new(rect.center().x - icon_side * 0.5, rect.top() + 4.0);
    let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_side));
    paint_icon_in_rect(painter, data, entry.icon_id, icon_rect);

    let micro_side = 10.0;
    if entry.dye_count > 0 {
        let palette_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 4.0 - micro_side, rect.top() + 4.0),
            Vec2::splat(micro_side),
        );
        paint_icon(painter, palette_rect, IconKind::Palette, theme::GLASS_MUTED);
    }
    if !matches!(entry.special, SpecialBehavior::None) {
        let sparkle_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
            Vec2::splat(micro_side),
        );
        paint_icon(painter, sparkle_rect, IconKind::Sparkle, theme::GLASS_MUTED);
    }
    if flags.favorite {
        let badge_center = Pos2::new(icon_rect.right() - 5.0, icon_rect.bottom() - 5.0);
        painter.circle_filled(badge_center, 6.5, theme::GLASS_INPUT_BG);
        paint_icon(
            painter,
            Rect::from_center_size(badge_center, Vec2::splat(micro_side)),
            IconKind::Star,
            theme::GLASS_AMBER,
        );
    }

    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, icon_rect.bottom() + 3.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
    );
    let small_sz = small_font_size(font_size_px);
    let mut job = egui::text::LayoutJob::single_section(
        entry.name.clone(),
        egui::TextFormat {
            font_id: egui::FontId::proportional(small_sz),
            color: theme::GLASS_TEXT,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: text_rect.width().max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(job);
    let x = (text_rect.center().x - galley.size().x * 0.5).max(text_rect.left());
    let y = text_rect.center().y - galley.size().y * 0.5;
    painter
        .with_clip_rect(text_rect)
        .galley(Pos2::new(x, y), galley, theme::GLASS_TEXT);

    let resp = resp.on_hover_ui(|ui| {
        draw_catalog_entry_tooltip(ui, entry, lang);
    });
    let right_clicked = resp.secondary_clicked().then(|| {
        ui.input(|i| i.pointer.interact_pos())
            .unwrap_or_else(|| rect.center())
    });
    CatalogTileAction {
        clicked: resp.clicked(),
        right_clicked,
    }
}

fn draw_catalog_fav_context_menu(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    scope: ZoneScope,
    just_opened: bool,
    state: &mut EditorUiState,
) {
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.catalog_fav_menu = None;
        return;
    }
    let Some(menu) = state.catalog_fav_menu else {
        return;
    };
    let lang = state.ui_lang;
    if menu.scope != scope {
        state.catalog_fav_menu = None;
        return;
    }
    let is_fav = state
        .favorite_furniture
        .entries
        .contains(&FurnitureFavorite {
            scope,
            catalog_id: menu.catalog_id,
        });
    let item_name = catalog
        .furniture_by_catalog(scope, menu.catalog_id)
        .map_or_else(
            || {
                let id_str = menu.catalog_id.to_string();
                lang.tf("catalog.item_fallback", &[("id", &id_str)])
            },
            |e| e.name.clone(),
        );
    let menu_w = (clamp_font_size(state.font_size_px) * 13.0)
        .round()
        .clamp(176.0, 260.0);
    let mut toggled = false;

    let area_resp = egui::Area::new(egui::Id::new("mp_catalog_fav_menu"))
        .order(egui::Order::Tooltip)
        .fixed_pos(menu.pos)
        .show(ui.ctx(), |ui| {
            theme::overlay_frame().show(ui, |ui| {
                ui.set_min_width(menu_w);
                ui.set_max_width(menu_w + 56.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&item_name).strong().color(theme::GLASS_TEXT));
                });
                ui.add_space(theme::sp::M);
                let (icon, label, color) = if is_fav {
                    (
                        IconKind::Close,
                        lang.t("catalog.fav_remove"),
                        theme::GLASS_MUTED,
                    )
                } else {
                    (
                        IconKind::Star,
                        lang.t("catalog.fav_add"),
                        theme::GLASS_AMBER,
                    )
                };
                if icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_furniture(menu.scope, menu.catalog_id);
        state.catalog_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.catalog_fav_menu = None;
    }
}

fn paint_icon_in_rect(
    painter: &egui::Painter,
    data: &mut EditorUiContext<'_>,
    icon_id: u32,
    rect: Rect,
) {
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::radius::CARD),
        theme::GLASS_PLACEHOLDER,
    );
    if icon_id != 0
        && let Some(uv) = data.icon_atlas.request_uv(icon_id, data.frame_index)
    {
        painter.image(data.icon_atlas_texture_id, rect, uv, Color32::WHITE);
    } else {
        painter.circle_filled(rect.center(), 4.0, theme::GLASS_MUTED.gamma_multiply(0.35));
    }
}

fn draw_catalog_entry_tooltip(ui: &mut egui::Ui, entry: &FurnitureEntry, lang: UiLanguage) {
    ui.label(RichText::new(&entry.name).strong().color(theme::GLASS_TEXT));
    let dye_str = if entry.dye_count > 0 {
        lang.t("catalog.tooltip_dyeable")
    } else {
        lang.t("catalog.tooltip_undyeable")
    };
    let category = i18n_placement_filter_label(lang, Some(entry.category));
    let meta = if entry.has_lighting_asset() {
        lang.tf(
            "catalog.tooltip_meta_light",
            &[("category", category), ("dye", dye_str)],
        )
    } else {
        lang.tf(
            "catalog.tooltip_meta",
            &[("category", category), ("dye", dye_str)],
        )
    };
    ui.label(RichText::new(meta).small().color(theme::GLASS_MUTED));
    ui.label(
        RichText::new(lang.t("catalog.tooltip_actions"))
            .small()
            .color(theme::GLASS_TEXT_DIM),
    );
}
