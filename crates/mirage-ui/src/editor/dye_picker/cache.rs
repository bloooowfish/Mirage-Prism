use std::sync::Arc;

use crate::catalog::HousingCatalog;
use crate::catalog::types::StainEntry;

use super::super::matches_folded_query;
use super::super::theme;

pub(super) const SHADE_ORDER: [u8; 8] = [2, 4, 5, 6, 7, 8, 9, 10];

#[derive(Clone, PartialEq, Eq)]
struct DyePaletteCacheKey {
    stains_hash: u64,
    catalog_len: usize,
    query_folded: String,
    favorites_hash: u64,
}

#[derive(Clone)]
pub(super) struct DyePaletteGroups {
    pub favs: Vec<u8>,
    pub shades: [Vec<u8>; SHADE_ORDER.len()],
    pub others: Vec<u8>,
}

#[derive(Clone)]
struct DyePaletteCache {
    key: DyePaletteCacheKey,
    groups: Arc<DyePaletteGroups>,
}

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

fn fnv1a_byte(h: &mut u64, b: u8) {
    *h ^= u64::from(b);
    *h = h.wrapping_mul(FNV1A_PRIME);
}

fn fnv1a_bytes(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        fnv1a_byte(h, b);
    }
}

fn fnv1a_str(h: &mut u64, s: &str) {
    fnv1a_bytes(h, &(s.len() as u64).to_le_bytes());
    fnv1a_bytes(h, s.as_bytes());
}

fn stains_fingerprint(catalog: &HousingCatalog) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    fnv1a_bytes(&mut h, &(catalog.active_lang as u16).to_le_bytes());
    match catalog.alias_lang {
        Some(lang) => {
            fnv1a_byte(&mut h, 1);
            fnv1a_bytes(&mut h, &(lang as u16).to_le_bytes());
        }
        None => fnv1a_byte(&mut h, 0),
    }
    fnv1a_bytes(&mut h, &(catalog.stains.len() as u64).to_le_bytes());
    for stain in &catalog.stains {
        fnv1a_byte(&mut h, stain.id);
        fnv1a_byte(&mut h, stain.shade);
        fnv1a_byte(&mut h, u8::from(stain.is_housing_applicable));
        fnv1a_str(&mut h, &stain.name_folded);
        fnv1a_str(&mut h, &stain.alias_folded);
        fnv1a_str(&mut h, &stain.chosung);
    }
    h
}

fn favorites_hash(favorite_stains: &[u8]) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    fnv1a_bytes(&mut h, favorite_stains);
    fnv1a_bytes(&mut h, &(favorite_stains.len() as u64).to_le_bytes());
    h
}

pub(super) fn cached_dye_palette_groups(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    query_folded: &str,
    favorite_stains: &[u8],
) -> Arc<DyePaletteGroups> {
    let cache_id = egui::Id::new("mp_dye_palette_groups_cache");
    let key = DyePaletteCacheKey {
        stains_hash: stains_fingerprint(catalog),
        catalog_len: catalog.stains.len(),
        query_folded: query_folded.to_owned(),
        favorites_hash: favorites_hash(favorite_stains),
    };
    if let Some(cached) = ui.data(|d| d.get_temp::<DyePaletteCache>(cache_id))
        && cached.key == key
    {
        return cached.groups;
    }

    let favs = favorite_stains
        .iter()
        .copied()
        .filter(|&id| id != 0)
        .filter(|&id| {
            catalog
                .stain_by_id(id)
                .is_some_and(|s| s.is_housing_applicable && stain_matches_query(s, query_folded))
        })
        .collect();
    let mut shades: [Vec<u8>; SHADE_ORDER.len()] = Default::default();
    let mut others = Vec::new();
    for stain in &catalog.stains {
        if stain.id == 0
            || !stain.is_housing_applicable
            || !stain_matches_query(stain, query_folded)
        {
            continue;
        }
        if let Some(pos) = SHADE_ORDER.iter().position(|&sh| sh == stain.shade) {
            shades[pos].push(stain.id);
        } else {
            others.push(stain.id);
        }
    }
    let groups = Arc::new(DyePaletteGroups {
        favs,
        shades,
        others,
    });
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            DyePaletteCache {
                key,
                groups: Arc::clone(&groups),
            },
        );
    });
    groups
}

fn stain_matches_query(stain: &StainEntry, query_folded: &str) -> bool {
    if query_folded.is_empty() {
        return true;
    }
    let mut id_buf = [0u8; 3];
    let id_str = theme::format_u8_ascii(stain.id, &mut id_buf);
    matches_folded_query(
        &stain.name_folded,
        &stain.alias_folded,
        &stain.chosung,
        id_str,
        query_folded,
    )
}

#[cfg(test)]
pub(crate) fn collect_favorite_entries_with<'a>(
    favorite_stains: &[u8],
    query_folded: &str,
    lookup: impl Fn(u8) -> Option<&'a StainEntry>,
) -> Vec<&'a StainEntry> {
    favorite_stains
        .iter()
        .filter(|&&id| id != 0)
        .filter_map(|&id| lookup(id))
        .filter(|s| s.is_housing_applicable && stain_matches_query(s, query_folded))
        .collect()
}
