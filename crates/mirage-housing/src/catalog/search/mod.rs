mod query;
mod subtag_rules;
mod text_fold;

pub use query::{
    CatalogQuery, CatalogSort, SpecialFilter, search_furniture, slice_vase_range, sort_stains,
};
pub use text_fold::{contains_hangul_jamo, extract_hangul_chosung, fold_text};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::types::{FurnitureSubTags, SpecialBehavior};

use subtag_rules::SUB_TAG_SPECS;
use text_fold::detect_script_lang;

pub(super) struct LatinRules {
    pub(super) phrases: &'static [&'static str],
    pub(super) word_suffixes: &'static [&'static str],
    pub(super) exclude_phrases: &'static [&'static str],
    pub(super) exclude_suffixes: &'static [&'static str],
}

impl LatinRules {
    pub(super) const fn phrases(phrases: &'static [&'static str]) -> Self {
        Self {
            phrases,
            word_suffixes: &[],
            exclude_phrases: &[],
            exclude_suffixes: &[],
        }
    }
}

pub(super) struct CjkRules {
    pub(super) includes: &'static [&'static str],
    pub(super) excludes: &'static [&'static str],
    pub(super) guarded: &'static [(&'static str, &'static [&'static str])],
}

impl CjkRules {
    pub(super) const fn includes(includes: &'static [&'static str]) -> Self {
        Self {
            includes,
            excludes: &[],
            guarded: &[],
        }
    }
}

pub(super) struct SubTagSpec {
    pub(super) bit: u16,
    pub(super) en: LatinRules,
    pub(super) ko: CjkRules,
    pub(super) ja: CjkRules,
    pub(super) de: LatinRules,
    pub(super) fr: LatinRules,
}

fn resolve_tag_lang(folded: &str, lang: ExhLang) -> ExhLang {
    if lang == ExhLang::None {
        detect_script_lang(folded)
    } else {
        lang
    }
}

fn tokenize_latin(folded: &str, keep_apostrophe: bool) -> Vec<&str> {
    folded
        .split(|c: char| !(c.is_alphanumeric() || keep_apostrophe && c == '\''))
        .map(|tok| tok.trim_matches('\''))
        .filter(|tok| !tok.is_empty())
        .collect()
}

fn matches_phrase(tokens: &[&str], phrase: &str) -> bool {
    if !phrase.contains(' ') {
        return tokens.contains(&phrase);
    }
    let mut phrase_iter = phrase.split(' ');
    let Some(first) = phrase_iter.next() else {
        return false;
    };
    for (idx, &tok) in tokens.iter().enumerate() {
        if tok != first {
            continue;
        }
        let mut rest_tokens = tokens[idx + 1..].iter().copied();
        if phrase_iter
            .clone()
            .all(|part| rest_tokens.next() == Some(part))
        {
            return true;
        }
    }
    false
}

fn matches_latin(folded: &str, keep_apostrophe: bool, rules: &LatinRules) -> bool {
    if folded.is_empty() {
        return false;
    }
    let tokens = tokenize_latin(folded, keep_apostrophe);
    if tokens.is_empty()
        || rules
            .exclude_phrases
            .iter()
            .any(|&ex| matches_phrase(&tokens, ex))
    {
        return false;
    }
    if rules.phrases.iter().any(|&ph| matches_phrase(&tokens, ph)) {
        return true;
    }
    if rules.word_suffixes.is_empty() {
        return false;
    }
    tokens.iter().any(|&tok| {
        !rules.exclude_suffixes.iter().any(|&ex| tok.ends_with(ex))
            && rules.word_suffixes.iter().any(|&suf| tok.ends_with(suf))
    })
}

fn matches_guarded_keyword(haystack: &str, kw: &str, forbidden_next: &[&str]) -> bool {
    if kw.is_empty() {
        return false;
    }
    let mut rest = haystack;
    while let Some(pos) = rest.find(kw) {
        let after = &rest[pos + kw.len()..];
        if !forbidden_next.iter().any(|&bad| after.starts_with(bad)) {
            return true;
        }
        rest = after;
    }
    false
}

fn matches_cjk(folded: &str, rules: &CjkRules) -> bool {
    if folded.is_empty() || rules.excludes.iter().any(|&ex| folded.contains(ex)) {
        return false;
    }
    if rules.includes.iter().any(|&kw| folded.contains(kw)) {
        return true;
    }
    rules
        .guarded
        .iter()
        .any(|&(kw, bad)| matches_guarded_keyword(folded, kw, bad))
}

fn matches_spec_for_lang(folded: &str, lang: ExhLang, spec: &SubTagSpec) -> bool {
    match lang {
        ExhLang::En => matches_latin(folded, true, &spec.en),
        ExhLang::Ko => matches_cjk(folded, &spec.ko),
        ExhLang::Ja => matches_cjk(folded, &spec.ja),
        ExhLang::De => matches_latin(folded, false, &spec.de),
        ExhLang::Fr => matches_latin(folded, false, &spec.fr),
        ExhLang::None | ExhLang::Chs | ExhLang::Tc => false,
    }
}

/// Pure-CPU language-scoped architectural sub-tagger over localized primary and alias names.
pub fn infer_furniture_sub_tags_for_langs(
    name: &str,
    name_lang: ExhLang,
    alias_name: &str,
    alias_lang: Option<ExhLang>,
    special: SpecialBehavior,
) -> u16 {
    if matches!(
        special,
        SpecialBehavior::Food | SpecialBehavior::NpcPermit { .. }
    ) {
        return FurnitureSubTags::NONE;
    }
    let primary = fold_text(name);
    let alias = fold_text(alias_name);
    let resolved_primary_lang = resolve_tag_lang(&primary, name_lang);
    let resolved_alias_lang = alias_lang.map(|lang| resolve_tag_lang(&alias, lang));

    let mut mask = FurnitureSubTags::NONE;
    for spec in SUB_TAG_SPECS {
        if spec.bit == FurnitureSubTags::SEATING
            && matches!(special, SpecialBehavior::CraftingFacility { .. })
        {
            continue;
        }
        let matched = matches_spec_for_lang(&primary, resolved_primary_lang, spec)
            || resolved_alias_lang.is_some_and(|lang| matches_spec_for_lang(&alias, lang, spec));
        if matched {
            mask |= spec.bit;
        }
    }
    if matches!(special, SpecialBehavior::MaterialSlot { vase_kind: 3 }) {
        mask |= FurnitureSubTags::PARTITION;
    }
    mask
}

/// Pure-CPU bilingual architectural sub-tagger inferring script languages (`En`/`Ko`/`Ja`)
/// when explicit `ExhLang` metadata is unavailable.
pub fn infer_furniture_sub_tags(name: &str, alias_name: &str, special: SpecialBehavior) -> u16 {
    let primary_lang = detect_script_lang(name);
    let alias_lang = (!alias_name.trim().is_empty()).then(|| detect_script_lang(alias_name));
    infer_furniture_sub_tags_for_langs(name, primary_lang, alias_name, alias_lang, special)
}
