use crate::catalog::types::{
    CatalogRole, FurnitureEntry, MaterialChoiceEntry, PlacementCategory, SpecialBehavior,
    StainEntry,
};
use crate::housing_scene::ids::ZoneScope;

use super::text_fold::{contains_hangul_jamo, fold_text, is_hangul_jamo};

/// Facet filter over `SpecialBehavior` for the catalog browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecialFilter {
    AnySpecial,
    InteractiveSwitch,
    Aquarium,
    MaterialSlot,
    Vase,
    PictureFrame,
    BlankPartition,
    AnglersCanvas,
    Food,
    NpcPermit,
    Orchestrion,
}

impl SpecialFilter {
    pub const fn matches(self, behavior: SpecialBehavior) -> bool {
        match self {
            Self::AnySpecial => !matches!(behavior, SpecialBehavior::None),
            Self::InteractiveSwitch => matches!(behavior, SpecialBehavior::InteractiveSwitch),
            Self::Aquarium => matches!(behavior, SpecialBehavior::Aquarium { .. }),
            Self::MaterialSlot => matches!(behavior, SpecialBehavior::MaterialSlot { .. }),
            Self::Vase => matches!(behavior, SpecialBehavior::MaterialSlot { vase_kind: 1 }),
            Self::PictureFrame => {
                matches!(behavior, SpecialBehavior::MaterialSlot { vase_kind: 2 })
            }
            Self::BlankPartition => {
                matches!(behavior, SpecialBehavior::MaterialSlot { vase_kind: 3 })
            }
            Self::AnglersCanvas => {
                matches!(behavior, SpecialBehavior::MaterialSlot { vase_kind: 4..=7 })
            }
            Self::Food => matches!(behavior, SpecialBehavior::Food),
            Self::NpcPermit => matches!(behavior, SpecialBehavior::NpcPermit { .. }),
            Self::Orchestrion => matches!(behavior, SpecialBehavior::Orchestrion),
        }
    }
}

/// Sort order for catalog browse results and search relevance tie-breaking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CatalogSort {
    #[default]
    PatchNewest, // catalog_id DESC
    GameDefault, // (sort_key, catalog_id) ASC
    PatchOldest, // catalog_id ASC
}

/// Multi-facet pure-CPU search query over `FurnitureEntry` slices.
#[derive(Clone, Debug, Default)]
pub struct CatalogQuery {
    pub text: String,
    pub domain: Option<ZoneScope>,
    pub category: Option<PlacementCategory>,
    pub role: Option<CatalogRole>,
    pub sub_tags_mask: u16,
    pub special: Option<SpecialFilter>,
    pub dyeable_only: bool,
    pub has_light_only: bool,
    pub interactive_only: bool,
    pub hide_npc_permits: bool,
    pub sort: CatalogSort,
}

fn passes_facets(entry: &FurnitureEntry, query: &CatalogQuery) -> bool {
    if let Some(domain) = query.domain
        && entry.domain != domain
    {
        return false;
    }
    if let Some(category) = query.category
        && entry.category != category
    {
        return false;
    }
    if let Some(role) = query.role
        && (entry.role_mask & role.bit()) == 0
    {
        return false;
    }
    if query.sub_tags_mask != 0 && (entry.sub_tags & query.sub_tags_mask) != query.sub_tags_mask {
        return false;
    }
    if query.dyeable_only && entry.dye_count == 0 {
        return false;
    }
    if query.has_light_only && !entry.has_lighting_asset() {
        return false;
    }
    if query.interactive_only && !entry.is_interactive() {
        return false;
    }
    if query.hide_npc_permits && matches!(entry.special, SpecialBehavior::NpcPermit { .. }) {
        return false;
    }
    if let Some(special) = query.special
        && !special.matches(entry.special)
    {
        return false;
    }
    true
}

fn has_word_boundary_prefix(haystack: &str, needle: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric() && !is_hangul_jamo(c))
        .any(|word| !word.is_empty() && word.starts_with(needle))
}

fn chosung_contains_ignoring_spaces(haystack: &str, needle: &str) -> bool {
    let mut needle_iter = needle.chars().filter(|c| !c.is_whitespace());
    let Some(first) = needle_iter.next() else {
        return false;
    };
    let rest_offset = needle
        .char_indices()
        .find(|&(_, c)| !c.is_whitespace())
        .map_or(needle.len(), |(idx, c)| idx + c.len_utf8());
    let needle_rest = &needle[rest_offset..];
    for (idx, hc) in haystack.char_indices() {
        if hc != first {
            continue;
        }
        let mut h_sub = haystack[idx + hc.len_utf8()..]
            .chars()
            .filter(|c| !c.is_whitespace());
        let mut n_sub = needle_rest.chars().filter(|c| !c.is_whitespace());
        loop {
            match n_sub.next() {
                None => return true,
                Some(nc) => match h_sub.next() {
                    Some(hc2) if hc2 == nc => continue,
                    _ => break,
                },
            }
        }
    }
    false
}

fn score_token(entry: &FurnitureEntry, token: &str) -> Option<u8> {
    if token.bytes().all(|b| b.is_ascii_digit())
        && let Ok(num) = token.parse::<u32>()
        && (num == u32::from(entry.catalog_id) || num == entry.item_id)
    {
        return Some(0);
    }

    if entry.name_folded == token {
        return Some(1);
    }
    if entry.name_folded.starts_with(token) {
        return Some(2);
    }
    if has_word_boundary_prefix(&entry.name_folded, token) {
        return Some(3);
    }
    if entry.name_folded.contains(token) {
        return Some(4);
    }

    if contains_hangul_jamo(token) && !entry.chosung.is_empty() {
        if entry.chosung.starts_with(token) {
            return Some(5);
        }
        if has_word_boundary_prefix(&entry.chosung, token) {
            return Some(6);
        }
        if entry.chosung.contains(token) || chosung_contains_ignoring_spaces(&entry.chosung, token)
        {
            return Some(7);
        }
    }

    if !entry.alias_folded.is_empty() {
        if entry.alias_folded.starts_with(token) {
            return Some(8);
        }
        if has_word_boundary_prefix(&entry.alias_folded, token) {
            return Some(9);
        }
        if entry.alias_folded.contains(token) {
            return Some(10);
        }
    }

    None
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SortTieKey {
    primary: u16,
    secondary: u16,
    item_id: u32,
}

const fn sort_tie_key(entry: &FurnitureEntry, sort: CatalogSort) -> SortTieKey {
    match sort {
        CatalogSort::PatchNewest => SortTieKey {
            primary: u16::MAX - entry.catalog_id,
            secondary: entry.sort_key,
            item_id: entry.item_id,
        },
        CatalogSort::GameDefault => SortTieKey {
            primary: entry.sort_key,
            secondary: entry.catalog_id,
            item_id: entry.item_id,
        },
        CatalogSort::PatchOldest => SortTieKey {
            primary: entry.catalog_id,
            secondary: entry.sort_key,
            item_id: entry.item_id,
        },
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SearchRank {
    max_token_rank: u8,
    not_full_prefix: bool,
    sum_token_rank: u16,
    tie: SortTieKey,
}

/// Multi-token AND search with deterministic ranking:
/// exact ID > exact name > exact prefix > word boundary > substring > chosung > alias,
/// tie-broken by `query.sort`.
pub fn search_furniture(entries: &[FurnitureEntry], query: &CatalogQuery) -> Vec<usize> {
    let folded_query = fold_text(&query.text);
    let tokens: Vec<&str> = folded_query.split_whitespace().collect();

    if tokens.is_empty() {
        let mut indices: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| passes_facets(entry, query).then_some(idx))
            .collect();
        indices.sort_by_key(|&idx| sort_tie_key(&entries[idx], query.sort));
        return indices;
    }

    let mut scored: Vec<(SearchRank, usize)> = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        if !passes_facets(entry, query) {
            continue;
        }
        let mut max_token_rank = 0u8;
        let mut sum_token_rank = 0u16;
        let mut matched_all = true;
        for &token in &tokens {
            let Some(rank) = score_token(entry, token) else {
                matched_all = false;
                break;
            };
            max_token_rank = max_token_rank.max(rank);
            sum_token_rank = sum_token_rank.saturating_add(u16::from(rank));
        }
        if !matched_all {
            continue;
        }
        let rank = SearchRank {
            max_token_rank,
            not_full_prefix: !entry.name_folded.starts_with(&folded_query),
            sum_token_rank,
            tie: sort_tie_key(entry, query.sort),
        };
        scored.push((rank, idx));
    }

    scored.sort_by_key(|&(rank, _)| rank);
    scored.into_iter().map(|(_, idx)| idx).collect()
}

/// Sorts housing stains deterministically: `id == 0` (No Color) first, then `Shade`, `SubOrder`, `id`.
pub fn sort_stains(stains: &mut [StainEntry]) {
    stains.sort_by_key(|s| (s.id != 0, s.shade, s.sub_order, s.id));
}

/// Returns the contiguous slice of `MaterialChoiceEntry` rows whose `vase_flower_row_id` falls in
/// `[range_start, range_end]` (expects `entries` sorted by `vase_flower_row_id`).
pub fn slice_vase_range(
    entries: &[MaterialChoiceEntry],
    range_start: u16,
    range_end: u16,
) -> &[MaterialChoiceEntry] {
    if range_end == 0 || range_end < range_start {
        return &[];
    }
    let start = entries.partition_point(|e| e.vase_flower_row_id < range_start);
    let end = entries.partition_point(|e| e.vase_flower_row_id <= range_end);
    &entries[start..end]
}

#[cfg(test)]
mod tests {
    use super::chosung_contains_ignoring_spaces;

    fn reference_chosung_contains(haystack: &str, needle: &str) -> bool {
        let needle_chars: Vec<char> = needle.chars().filter(|c| !c.is_whitespace()).collect();
        if needle_chars.is_empty() {
            return false;
        }
        let hay_chars: Vec<char> = haystack.chars().filter(|c| !c.is_whitespace()).collect();
        hay_chars
            .windows(needle_chars.len())
            .any(|w| w == needle_chars.as_slice())
    }

    #[test]
    fn streaming_chosung_matcher_matches_vec_reference() {
        let haystacks = [
            "",
            "   ",
            "ㄱ ㄱ ㄱ ㄴ ㄷ",
            "ㄱㄴㄷㄹ",
            "ㅍㅌㅅ ㅅㅋㄴ ㅅㄱ",
            "abc ㄱㄱ ㄴ ㄹ",
        ];
        let needles = [
            "",
            "  ",
            "ㄱ",
            "ㄱㄱ",
            "ㄱ ㄱ ㄴ",
            "ㄱㄱㄴ",
            "ㅅㅋ",
            "ㅅ ㅅㅋ",
            "ㄹㅁ",
            "abcㄱ",
        ];
        for hay in haystacks {
            for needle in needles {
                assert_eq!(
                    chosung_contains_ignoring_spaces(hay, needle),
                    reference_chosung_contains(hay, needle),
                    "hay={hay:?} needle={needle:?}"
                );
            }
        }
    }
}
