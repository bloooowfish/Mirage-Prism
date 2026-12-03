use std::collections::HashSet;

use crate::catalog::HousingCatalog;
use crate::catalog::search::CatalogQuery;
use crate::housing_scene::ids::ZoneScope;

use super::super::ui_prefs::FurnitureFavorite;
use super::super::{CatalogDrawerState, CatalogFilterKey, EditorUiState};

pub(super) fn active_filter_count(cat: &CatalogDrawerState, scope: ZoneScope) -> usize {
    usize::from(!cat.search.is_empty())
        + usize::from(cat.role.is_some_and(|r| r.scope() == scope))
        + usize::from(scope == ZoneScope::Interior && cat.category.is_some())
        + usize::from(cat.special.is_some())
        + usize::from(cat.has_light_only)
        + usize::from(cat.interactive_only)
        + usize::from(cat.dyeable_only)
        + usize::from(cat.favorites_only)
}

pub(super) fn clear_catalog_filters(cat: &mut CatalogDrawerState) {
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
        cached.favorite_filter_ids == state.prefs.favorite_furniture.entries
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
        state.prefs.favorite_furniture.entries.clone()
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
        let fav_set: HashSet<_> = state
            .prefs
            .favorite_furniture
            .entries
            .iter()
            .copied()
            .collect();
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
