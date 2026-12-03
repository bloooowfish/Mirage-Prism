use std::collections::HashMap;
use std::sync::Arc;

use crate::assets::FastSqPack;
use crate::assets::exd_fast::{ExhLang, detect_available_languages};
use crate::catalog::item_reader::RawItemRow;

use super::sheets::RawStain;

pub(super) struct ItemLookup<'a> {
    pub(super) primary: &'a HashMap<u32, RawItemRow>,
    pub(super) alias: Option<&'a HashMap<u32, RawItemRow>>,
    pub(super) active_lang: ExhLang,
    pub(super) alias_lang: Option<ExhLang>,
}

impl<'a> ItemLookup<'a> {
    pub(super) fn alias_name(&self, item_id: u32) -> String {
        self.alias
            .and_then(|map| map.get(&item_id))
            .map(|row| row.name.trim().to_owned())
            .unwrap_or_default()
    }
}

pub(super) struct ExtraLangSource<'a> {
    pub(super) fast: &'a Arc<FastSqPack>,
    pub(super) langs: Vec<ExhLang>,
}

pub(super) struct LangSources<'a> {
    pub(super) primary: &'a Arc<FastSqPack>,
    pub(super) primary_langs: Vec<ExhLang>,
    pub(super) primary_fallback: ExhLang,
    pub(super) extras: Vec<ExtraLangSource<'a>>,
    pub(super) merged_langs: Vec<ExhLang>,
}

impl<'a> LangSources<'a> {
    pub(super) fn discover(
        primary: &'a Arc<FastSqPack>,
        extra_packs: &'a [Arc<FastSqPack>],
    ) -> Self {
        let mut pool = primary.new_reader_pool();
        let primary_langs = detect_available_languages(primary, &mut pool);
        let primary_fallback = if primary_langs.contains(&ExhLang::En) {
            ExhLang::En
        } else {
            primary_langs.first().copied().unwrap_or(ExhLang::None)
        };
        let mut extras = Vec::with_capacity(extra_packs.len());
        let mut per_extra_langs = Vec::with_capacity(extra_packs.len());
        for ext in extra_packs {
            let mut ext_pool = ext.new_reader_pool();
            let langs = detect_available_languages(ext, &mut ext_pool);
            per_extra_langs.push(langs.clone());
            extras.push(ExtraLangSource { fast: ext, langs });
        }
        let merged_langs = merge_available_languages(&primary_langs, &per_extra_langs);
        Self {
            primary,
            primary_langs,
            primary_fallback,
            extras,
            merged_langs,
        }
    }

    pub(super) fn source_for(&self, lang: ExhLang) -> Option<&'a Arc<FastSqPack>> {
        if self.primary_langs.contains(&lang) {
            return Some(self.primary);
        }
        self.extras
            .iter()
            .find(|ext| ext.langs.contains(&lang))
            .map(|ext| ext.fast)
    }

    pub(super) fn uses_primary(&self, lang: ExhLang) -> bool {
        self.primary_langs.is_empty() || self.primary_langs.contains(&lang)
    }
}

/// Merges primary and extra client languages in canonical display order without duplicates.
pub fn merge_available_languages(primary: &[ExhLang], extras: &[Vec<ExhLang>]) -> Vec<ExhLang> {
    const ORDER: [ExhLang; 7] = [
        ExhLang::Ja,
        ExhLang::En,
        ExhLang::De,
        ExhLang::Fr,
        ExhLang::Ko,
        ExhLang::Chs,
        ExhLang::Tc,
    ];
    ORDER
        .into_iter()
        .filter(|lang| primary.contains(lang) || extras.iter().any(|list| list.contains(lang)))
        .collect()
}

/// Overlays non-empty localized item names/descriptions onto primary structural item rows.
pub fn overlay_item_names(
    base: &mut HashMap<u32, RawItemRow>,
    localized: &HashMap<u32, RawItemRow>,
) {
    for (id, loc) in localized {
        if let Some(target) = base.get_mut(id) {
            let name = loc.name.trim();
            if !name.is_empty() {
                target.name = name.to_owned();
            }
            let desc = loc.description.trim();
            if !desc.is_empty() {
                target.description = desc.to_owned();
            }
        }
    }
}

/// Overlays non-empty localized stain names onto primary stain rows by stain ID.
pub fn overlay_stain_names(base: &mut [RawStain], localized: &HashMap<u8, String>) {
    for row in base {
        if let Some(name) = localized.get(&row.id)
            && !name.trim().is_empty()
        {
            row.name = name.trim().to_owned();
        }
    }
}
