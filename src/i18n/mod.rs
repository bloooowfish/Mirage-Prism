mod labels;
mod store;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::assets::exd_fast::ExhLang;

pub use labels::{
    catalog_sort_label, district_label, house_size_label, localize_history_label,
    placement_filter_label, role_label, shade_group_label, special_filter_label,
};
#[cfg(test)]
pub use store::with_test_store;
pub use store::{LocaleStore, init_locales_from_exe_dir};

/// Returns the process-wide locale store, lazily falling back to embedded locales (e.g. in tests).
#[inline]
pub fn global_store() -> &'static LocaleStore {
    store::global_store()
}

/// Supported Mirage Prism interface (UI) languages, kept independent from the FFXIV
/// game-data catalog language (`ExhLang`).
///
/// Built-in languages (`Ko`, `En`, `Ja`) are embedded from `locales/*.json` at compile time.
/// Additional community locale files placed in `<exe_dir>/locales/*.json` (or
/// `MIRAGE_LOCALES_DIR`) are registered at startup as `External(idx)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UiLanguage {
    Ko,
    #[default]
    En,
    Ja,
    External(u16),
}

impl UiLanguage {
    pub const ALL: [Self; 3] = [Self::Ko, Self::En, Self::Ja];

    /// Returns all available UI languages: the 3 built-in languages (`Ko`, `En`, `Ja`)
    /// followed by any discovered external community languages sorted by code.
    pub fn available_languages() -> Vec<Self> {
        global_store().available_languages()
    }

    pub fn code(self) -> &'static str {
        global_store().code_of(self)
    }

    pub fn display_label(self) -> &'static str {
        global_store().display_label_of(self)
    }

    /// Maps a Windows LANGID (primary language bits `lang_id & 0x03FF`) to a supported UI language.
    /// Korean (`0x12`) -> Ko, Japanese (`0x11`) -> Ja, everything else -> En.
    pub const fn from_win32_lang_id(lang_id: u16) -> Self {
        match lang_id & 0x03FF {
            0x12 => Self::Ko,
            0x11 => Self::Ja,
            _ => Self::En,
        }
    }

    /// Looks up a localized string from the global locale store with zero allocations.
    /// Fallback chain: active locale -> built-in locale -> English -> `key`.
    #[inline]
    pub fn t(self, key: &'static str) -> &'static str {
        global_store().t(self, key)
    }

    /// Formats a localized template string by substituting `{name}` placeholders.
    /// Missing, extra, or reordered placeholders never panic.
    pub fn tf(self, key: &'static str, args: &[(&str, &str)]) -> String {
        global_store().tf(self, key, args)
    }
}

impl Serialize for UiLanguage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        store::with_serde_store(|store| serializer.serialize_str(store.code_of(*self)))
    }
}

impl<'de> Deserialize<'de> for UiLanguage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(store::with_serde_store(|store| {
            store.parse_code_or_default(&raw)
        }))
    }
}

/// Queries the current Windows user's default UI language identifier (LANGID).
#[cfg(windows)]
pub fn detect_win32_ui_lang_id() -> u16 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }

    // SAFETY: `GetUserDefaultUILanguage` takes no arguments and returns a value-typed Win32 LANGID.
    unsafe { GetUserDefaultUILanguage() }
}

/// Fallback Win32 LANGID (`en-US`) on non-Windows targets.
#[cfg(not(windows))]
pub fn detect_win32_ui_lang_id() -> u16 {
    0x0409
}

/// Detects the default interface language from the host OS UI locale.
pub fn detect_system_ui_language() -> UiLanguage {
    UiLanguage::from_win32_lang_id(detect_win32_ui_lang_id())
}

/// Maps a Windows LANGID (primary language bits `lang_id & 0x03FF`) to an FFXIV game-data
/// language when one exists.
pub const fn game_lang_from_win32_lang_id(lang_id: u16) -> Option<ExhLang> {
    match lang_id & 0x03FF {
        0x12 => Some(ExhLang::Ko),
        0x11 => Some(ExhLang::Ja),
        0x09 => Some(ExhLang::En),
        0x07 => Some(ExhLang::De),
        0x0C => Some(ExhLang::Fr),
        _ => None,
    }
}

/// Detects the preferred FFXIV game-data language from the host OS UI locale.
pub fn detect_system_game_language() -> Option<ExhLang> {
    game_lang_from_win32_lang_id(detect_win32_ui_lang_id())
}

/// Resolves the initial game-data language against the languages installed in the connected
/// FFXIV client:
/// 1. Matches the detected OS language if installed in the client.
/// 2. Otherwise defaults to English (`ExhLang::En`) if installed.
/// 3. Otherwise picks the first installed language, defaulting to `ExhLang::En` when empty.
pub fn resolve_initial_game_language(
    system_lang: Option<ExhLang>,
    available: &[ExhLang],
) -> ExhLang {
    if let Some(lang) = system_lang
        && available.contains(&lang)
    {
        return lang;
    }
    if available.contains(&ExhLang::En) {
        return ExhLang::En;
    }
    available.first().copied().unwrap_or(ExhLang::En)
}
