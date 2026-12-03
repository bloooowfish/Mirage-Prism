mod cache;
mod grid;
mod toolbar;

use egui::Pos2;

use crate::assets::exd_fast::ExhLang;
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
#[cfg(test)]
use crate::{
    catalog::search::CatalogSort,
    catalog::types::CatalogRole,
    i18n::{catalog_sort_label as i18n_catalog_sort_label, role_label as i18n_role_label},
};

use super::icons::IconKind;
use super::theme::{self, ButtonTone, Thumb};
use super::{
    CatalogCmd, CatalogFavMenuState, EditorUiCommand, EditorUiContext, EditorUiState,
    clamp_font_size, small_font_size,
};

pub(crate) use self::cache::refresh_catalog_cache;
#[cfg(test)]
pub(crate) use self::grid::{draw_catalog_grid_entries, draw_grid_tile};
pub(crate) use self::toolbar::draw_catalog_toolbar_measured;

pub const CATALOG_GRID_SPACING: f32 = 5.0;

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
    let lang = state.prefs.ui_lang;
    let Some(catalog) = data.catalog else {
        state.modals.catalog_fav_menu = None;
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
        let right_clicked =
            grid::draw_catalog_grid(ui, state, data, catalog, active_ghost_id, commands);
        if let Some((catalog_id, pos)) = right_clicked {
            state.modals.catalog_fav_menu = Some(CatalogFavMenuState {
                scope,
                catalog_id,
                pos,
            });
            just_opened_fav_menu = true;
        }
    }

    if state.modals.catalog_fav_menu.is_some() {
        grid::draw_catalog_fav_context_menu(ui, catalog, scope, just_opened_fav_menu, state);
    }
}

fn draw_catalog_empty_state(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    catalog: &HousingCatalog,
    scope: ZoneScope,
    lang: UiLanguage,
) {
    let reset_label = if cache::active_filter_count(&state.catalog, scope) > 0 {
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
        cache::clear_catalog_filters(&mut state.catalog);
        refresh_catalog_cache(state, catalog, scope);
        ui.ctx().request_repaint();
    }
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
                commands.push(CatalogCmd::RetryCatalogLoad.into());
            }
        }
        CatalogLoadState::Ready(_) => {
            ui.label(lang.t("catalog.preparing"));
        }
    }
}
