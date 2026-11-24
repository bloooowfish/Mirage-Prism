use crate::catalog::types::{
    FurnitureEntry, FurnitureSubTags, MaterialChoiceEntry, PlacementCategory, SpecialBehavior,
    StainEntry,
};
use crate::scene::ids::ZoneScope;

const HANGUL_SYLLABLE_BASE: u32 = 0xAC00;
const HANGUL_SYLLABLE_END: u32 = 0xD7A3;
const HANGUL_CHOSUNG_STRIDE: u32 = 588;

const HANGUL_CHOSUNG: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];

const LOFT_KEYWORDS: &[&str] = &["loft", "로프트", "다락", "ロフト", "empore", "mezzanine"];

const PARTITION_KEYWORDS: &[&str] = &[
    "partition",
    "pillar",
    "arch",
    "column",
    "screen",
    "doorway",
    "panel",
    "alcove",
    "파티션",
    "칸막이",
    "기둥",
    "아치",
    "병풍",
    "문틀",
    "パーティション",
    "パーテーション",
    "ピラー",
    "アーチ",
    "衝立",
    "trennwand",
    "säule",
    "bogen",
    "cloison",
    "pilier",
    "arche",
];

const LIGHTING_KEYWORDS: &[&str] = &[
    "lamp",
    "lantern",
    "candle",
    "candelabra",
    "chandelier",
    "sconce",
    "torch",
    "brazier",
    "fireplace",
    "hearth",
    "lighting",
    "spotlight",
    "streetlight",
    "pendant light",
    "floor light",
    "wall light",
    "조명",
    "램프",
    "등불",
    "촛대",
    "양초",
    "난로",
    "벽난로",
    "화로",
    "ランプ",
    "ランタン",
    "キャンドル",
    "燭台",
    "暖炉",
    "照明",
    "ライト",
    "lampe",
    "laterne",
    "kerze",
    "kamin",
    "leuchte",
    "lanterne",
    "bougie",
    "cheminée",
    "luminaire",
];

const FAUX_WINDOW_KEYWORDS: &[&str] = &[
    "window",
    "skylight",
    "창문",
    "모조 창",
    "가짜 창",
    "채광창",
    "스테인드글라스",
    "ウィンドウ",
    "窓",
    "fenster",
    "fenêtre",
];

const STAGE_KEYWORDS: &[&str] = &[
    "stage",
    "stair",
    "steps",
    "platform",
    "podium",
    "dais",
    "무대",
    "계단",
    "단상",
    "발판",
    "스테이지",
    "ステージ",
    "階段",
    "ステップ",
    "bühne",
    "treppe",
    "scène",
    "escalier",
];

const SEATING_KEYWORDS: &[&str] = &[
    "chair",
    "stool",
    "bench",
    "sofa",
    "couch",
    "settee",
    "divan",
    "bed",
    "futon",
    "cot",
    "cushion",
    "seat",
    "throne",
    "lounger",
    "hammock",
    "의자",
    "소파",
    "벤치",
    "스툴",
    "침대",
    "방석",
    "왕좌",
    "좌석",
    "해먹",
    "チェア",
    "スツール",
    "ベンチ",
    "ソファ",
    "ベッド",
    "布団",
    "座布団",
    "玉座",
    "stuhl",
    "hocker",
    "bank",
    "bett",
    "thron",
    "chaise",
    "tabouret",
    "banc",
    "canapé",
    "lit",
    "trône",
];

/// Lowercases Unicode text, normalizes fullwidth ASCII & curly apostrophes, and collapses
/// whitespace into single ASCII spaces.
pub fn fold_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for raw in input.chars() {
        let ch = normalize_search_char(raw);
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        prev_space = false;
        for lc in ch.to_lowercase() {
            out.push(lc);
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn normalize_search_char(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(ch) - 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

fn is_hangul_jamo(ch: char) -> bool {
    matches!(ch, '\u{3131}'..='\u{314E}' | '\u{1100}'..='\u{1112}')
}

/// Returns `true` if `input` contains any Korean Hangul consonant Jamo (`ㄱ..ㅎ`).
pub fn contains_hangul_jamo(input: &str) -> bool {
    input.chars().any(is_hangul_jamo)
}

/// Extracts Korean Hangul initial consonants (`ㄱ..ㅎ`) from Hangul syllables (`0xAC00..=0xD7A3`),
/// preserving existing compatibility Jamo, lowercased ASCII alphanumerics, and single spaces.
pub fn extract_hangul_chosung(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for raw in input.chars() {
        let ch = normalize_search_char(raw);
        let cp = u32::from(ch);
        if (HANGUL_SYLLABLE_BASE..=HANGUL_SYLLABLE_END).contains(&cp) {
            let idx = ((cp - HANGUL_SYLLABLE_BASE) / HANGUL_CHOSUNG_STRIDE) as usize;
            if let Some(&initial) = HANGUL_CHOSUNG.get(idx) {
                out.push(initial);
                prev_space = false;
            }
        } else if is_hangul_jamo(ch) {
            out.push(ch);
            prev_space = false;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if ch.is_whitespace() && !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn contains_any_keyword(haystack: &str, keywords: &[&str]) -> bool {
    !haystack.is_empty() && keywords.iter().any(|kw| haystack.contains(kw))
}

/// Pure-CPU bilingual architectural sub-tagger over localized primary + secondary alias names.
pub fn infer_furniture_sub_tags(name: &str, alias_name: &str, special: SpecialBehavior) -> u16 {
    let primary = fold_text(name);
    let alias = fold_text(alias_name);
    let has =
        |kws: &[&str]| contains_any_keyword(&primary, kws) || contains_any_keyword(&alias, kws);

    let mut mask = FurnitureSubTags::NONE;
    if has(LOFT_KEYWORDS) {
        mask |= FurnitureSubTags::LOFT;
    }
    if has(PARTITION_KEYWORDS) || matches!(special, SpecialBehavior::MaterialSlot { vase_kind: 3 })
    {
        mask |= FurnitureSubTags::PARTITION;
    }
    if has(LIGHTING_KEYWORDS) {
        mask |= FurnitureSubTags::LIGHTING;
    }
    if has(FAUX_WINDOW_KEYWORDS) {
        mask |= FurnitureSubTags::FAUX_WINDOW;
    }
    if has(STAGE_KEYWORDS) {
        mask |= FurnitureSubTags::STAGE;
    }
    if has(SEATING_KEYWORDS) {
        mask |= FurnitureSubTags::SEATING;
    }
    mask
}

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

/// Multi-facet pure-CPU search query over `FurnitureEntry` slices.
#[derive(Clone, Debug, Default)]
pub struct CatalogQuery {
    pub text: String,
    pub domain: Option<ZoneScope>,
    pub category: Option<PlacementCategory>,
    pub sub_tags_mask: u16,
    pub special: Option<SpecialFilter>,
    pub dyeable_only: bool,
    pub hide_npc_permits: bool,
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
    if query.sub_tags_mask != 0 && (entry.sub_tags & query.sub_tags_mask) != query.sub_tags_mask {
        return false;
    }
    if query.dyeable_only && entry.dye_count == 0 {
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
    let needle_chars: Vec<char> = needle.chars().filter(|c| !c.is_whitespace()).collect();
    if needle_chars.is_empty() {
        return false;
    }
    let hay_chars: Vec<char> = haystack.chars().filter(|c| !c.is_whitespace()).collect();
    hay_chars
        .windows(needle_chars.len())
        .any(|w| w == needle_chars.as_slice())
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
struct SearchRank {
    max_token_rank: u8,
    not_full_prefix: bool,
    sum_token_rank: u16,
    sort_key: u16,
    catalog_id: u16,
}

/// Multi-token AND search with deterministic ranking:
/// exact ID > exact name > exact prefix > word boundary > substring > chosung > alias,
/// tie-broken by `sort_key` then `catalog_id`.
pub fn search_furniture(entries: &[FurnitureEntry], query: &CatalogQuery) -> Vec<usize> {
    let folded_query = fold_text(&query.text);
    let tokens: Vec<&str> = folded_query.split_whitespace().collect();

    if tokens.is_empty() {
        let mut indices: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| passes_facets(entry, query).then_some(idx))
            .collect();
        indices.sort_by_key(|&idx| (entries[idx].sort_key, entries[idx].catalog_id));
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
            sort_key: entry.sort_key,
            catalog_id: entry.catalog_id,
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
