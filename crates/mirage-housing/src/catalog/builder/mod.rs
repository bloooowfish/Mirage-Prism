mod assemble;
mod classify;
mod lang_sources;
mod sheets;

pub use lang_sources::{merge_available_languages, overlay_item_names, overlay_stain_names};
pub use sheets::RawStain;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;

use crate::assets::FastSqPack;
use crate::assets::exd_fast::ExhLang;
use crate::catalog::item_reader::read_housing_items_parallel;
use crate::catalog::sgb_scan::scan_furniture_sgbs_parallel;
use crate::catalog::{HousingCatalog, select_alias_language, select_default_language};
use crate::housing_scene::ids::ZoneScope;

use assemble::{
    build_aquarium_fish, build_aquarium_trims, build_fixture_entries, build_furniture_entries,
    build_material_choices, build_presets, build_stains,
};
use lang_sources::{ItemLookup, LangSources};
use sheets::{collect_explicit_item_ids, read_raw_sheets};

pub(crate) fn build_catalog_from_sqpack(
    fast: &Arc<FastSqPack>,
    requested_lang: Option<ExhLang>,
) -> Result<HousingCatalog> {
    build_catalog_from_sqpack_with_extras(fast, &[], requested_lang)
}

pub(crate) fn build_catalog_from_sqpack_with_extras(
    fast: &Arc<FastSqPack>,
    extras: &[Arc<FastSqPack>],
    requested_lang: Option<ExhLang>,
) -> Result<HousingCatalog> {
    let sources = LangSources::discover(fast, extras);
    let available_langs = sources.merged_langs.clone();
    let active_lang = match requested_lang {
        Some(lang) if available_langs.is_empty() || available_langs.contains(&lang) => lang,
        _ => select_default_language(&available_langs),
    };
    let alias_lang = select_alias_language(active_lang, &available_langs);

    let mut pool = fast.new_reader_pool();
    let raw = read_raw_sheets(&sources, &mut pool, active_lang, alias_lang)?;
    let explicit_ids = collect_explicit_item_ids(&raw);

    let primary_text_lang = if sources.uses_primary(active_lang) {
        active_lang
    } else {
        sources.primary_fallback
    };
    let mut primary_items = read_housing_items_parallel(fast, primary_text_lang, &explicit_ids)?;
    if !sources.uses_primary(active_lang)
        && let Some(ext_fast) = sources.source_for(active_lang)
        && let Ok(ext_items) = read_housing_items_parallel(ext_fast, active_lang, &explicit_ids)
    {
        overlay_item_names(&mut primary_items, &ext_items);
    }

    let alias_items = alias_lang.and_then(|lang| {
        let src = sources.source_for(lang).unwrap_or(fast);
        read_housing_items_parallel(src, lang, &explicit_ids).ok()
    });

    let lookup = ItemLookup {
        primary: &primary_items,
        alias: alias_items.as_ref(),
        active_lang,
        alias_lang,
    };

    let sgb_targets: Vec<(ZoneScope, u16)> = raw
        .furniture
        .iter()
        .map(|row| (ZoneScope::Interior, row.model_key))
        .chain(
            raw.yard_objects
                .iter()
                .map(|row| (ZoneScope::Exterior, row.model_key)),
        )
        .collect();
    let sgb_flags = scan_furniture_sgbs_parallel(fast, &sgb_targets);

    let furniture = build_furniture_entries(&raw.furniture, &raw.yard_objects, &lookup, &sgb_flags);
    let mut furniture_index = HashMap::with_capacity(furniture.len());
    for (idx, entry) in furniture.iter().enumerate() {
        furniture_index.insert((entry.domain, entry.catalog_id), idx);
    }

    let fixtures = build_fixture_entries(
        &raw.interior_fixtures,
        &raw.exterior_fixtures,
        &raw.united_exteriors,
        &lookup,
    );

    let (stains, stain_index) =
        build_stains(&raw.stains, &raw.alias_stain_names, active_lang, alias_lang);
    let aquarium_fish = build_aquarium_fish(&raw.aquarium_fish, &lookup);
    let aquarium_trims = build_aquarium_trims(&lookup);
    let material_choices = build_material_choices(&raw.vase_flowers, &raw.picture_images, &lookup);
    let presets = build_presets(&raw.presets, &primary_items);

    let mut catalog = HousingCatalog {
        active_lang,
        alias_lang,
        available_langs,
        furniture,
        fixtures,
        stains,
        aquarium_fish,
        aquarium_waters: raw.aquarium_waters,
        aquarium_trims,
        material_choices,
        renovations: raw.renovations,
        presets,
        pile_limits: raw.pile_limits,
        employment_npc_lists: raw.employment_npc_lists,
        furniture_index,
        furniture_item_index: HashMap::new(),
        pile_limit_index: [None; 256],
        material_key_index: HashMap::new(),
        material_item_index: HashMap::new(),
        fixture_id_index: HashMap::new(),
        fixture_item_index: HashMap::new(),
        indexed_pile_len: 0,
        indexed_furniture_len: 0,
        indexed_material_len: 0,
        indexed_fixture_len: 0,
        stain_index,
        vase_ranges: raw.vase_ranges,
    };
    catalog.rebuild_lookup_indices();
    Ok(catalog)
}
