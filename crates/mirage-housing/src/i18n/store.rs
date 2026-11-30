use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

use super::UiLanguage;

const EMBEDDED_EN_JSON: &str = include_str!("../../../../locales/en.json");
const EMBEDDED_KO_JSON: &str = include_str!("../../../../locales/ko.json");
const EMBEDDED_JA_JSON: &str = include_str!("../../../../locales/ja.json");

static GLOBAL_STORE: OnceLock<LocaleStore> = OnceLock::new();

#[cfg(test)]
std::thread_local! {
    static TEST_SERDE_STORE: std::cell::RefCell<Option<std::sync::Arc<LocaleStore>>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Clone, Debug)]
struct BuiltinLocale {
    name: String,
    entries: HashMap<String, String>,
}

#[derive(Clone, Debug)]
struct ExternalLocale {
    code: String,
    name: String,
    entries: HashMap<String, String>,
}

struct ParsedLocaleFile {
    code: Option<String>,
    name: Option<String>,
    entries: HashMap<String, String>,
}

/// Immutable localization table loaded from embedded `locales/{en,ko,ja}.json` plus optional
/// runtime overrides and community language files from an external `locales/` directory.
#[derive(Clone, Debug)]
pub struct LocaleStore {
    ko: BuiltinLocale,
    en: BuiltinLocale,
    ja: BuiltinLocale,
    external: Vec<ExternalLocale>,
}

impl LocaleStore {
    /// Builds a store containing only the compile-time embedded built-in locales.
    pub fn embedded_only() -> Self {
        Self {
            ko: load_embedded_builtin(EMBEDDED_KO_JSON, "ko", "한국어"),
            en: load_embedded_builtin(EMBEDDED_EN_JSON, "en", "English"),
            ja: load_embedded_builtin(EMBEDDED_JA_JSON, "ja", "日本語"),
            external: Vec::new(),
        }
    }

    /// Builds a store from embedded built-in locales, then overlays any valid `*.json` files
    /// found directly inside `dir` (sorted by filename).
    ///
    /// - Files with code `en`, `ko`, or `ja` override keys (and optionally `_meta.name`) on top
    ///   of the built-in table; omitted keys fall back to built-in -> English.
    /// - Files with any other code register a new [`UiLanguage::External`] locale sorted by code;
    ///   missing keys fall back to English -> key string.
    /// - Missing directories are silently ignored; unreadable or malformed JSON files log a
    ///   warning and are skipped without panicking.
    pub fn from_embedded_with_dir(dir: &Path) -> Self {
        let mut store = Self::embedded_only();
        if !dir.is_dir() {
            return store;
        }
        let paths = collect_sorted_json_paths(dir);
        let mut external_map: BTreeMap<String, ExternalLocale> = BTreeMap::new();
        let mut loaded_count = 0usize;

        for path in paths {
            let Ok(raw) = fs::read_to_string(&path) else {
                tracing::warn!(
                    target: "mirage_prism::i18n",
                    path = %path.display(),
                    "Failed to read external locale file; skipping"
                );
                continue;
            };
            let Some(parsed) = parse_locale_json(&raw, &path) else {
                continue;
            };
            let Some(code) = resolve_locale_code(parsed.code.as_deref(), &path) else {
                tracing::warn!(
                    target: "mirage_prism::i18n",
                    path = %path.display(),
                    "External locale file has no valid code; skipping"
                );
                continue;
            };
            apply_parsed_locale(
                &mut store,
                &mut external_map,
                code,
                parsed.name,
                parsed.entries,
            );
            loaded_count += 1;
        }

        store.external = external_map.into_values().collect();
        if loaded_count > 0 {
            tracing::info!(
                target: "mirage_prism::i18n",
                dir = %dir.display(),
                files = loaded_count,
                external_languages = store.external.len(),
                "Loaded external locale files"
            );
        }
        store
    }

    /// Returns `[Ko, En, Ja]` followed by all discovered external community languages (sorted by
    /// normalized lowercase code).
    pub fn available_languages(&self) -> Vec<UiLanguage> {
        let mut langs = Vec::with_capacity(UiLanguage::ALL.len() + self.external.len());
        langs.extend_from_slice(&UiLanguage::ALL);
        for idx in 0..self.external.len() {
            if let Ok(slot) = u16::try_from(idx) {
                langs.push(UiLanguage::External(slot));
            }
        }
        langs
    }

    /// Returns the lowercase code for `lang` (`"ko"`, `"en"`, `"ja"`, or external code).
    pub fn code_of(&self, lang: UiLanguage) -> &str {
        match lang {
            UiLanguage::Ko => "ko",
            UiLanguage::En => "en",
            UiLanguage::Ja => "ja",
            UiLanguage::External(idx) => self
                .external
                .get(usize::from(idx))
                .map_or("en", |loc| loc.code.as_str()),
        }
    }

    /// Returns the display label (`_meta.name`) for `lang`.
    pub fn display_label_of(&self, lang: UiLanguage) -> &str {
        match lang {
            UiLanguage::Ko => self.ko.name.as_str(),
            UiLanguage::En => self.en.name.as_str(),
            UiLanguage::Ja => self.ja.name.as_str(),
            UiLanguage::External(idx) => self
                .external
                .get(usize::from(idx))
                .map_or(self.en.name.as_str(), |loc| loc.name.as_str()),
        }
    }

    /// Resolves a locale code case-insensitively to a built-in or registered external language.
    pub fn lang_from_code(&self, code: &str) -> Option<UiLanguage> {
        let norm = code.trim();
        if norm.eq_ignore_ascii_case("ko") {
            return Some(UiLanguage::Ko);
        }
        if norm.eq_ignore_ascii_case("en") {
            return Some(UiLanguage::En);
        }
        if norm.eq_ignore_ascii_case("ja") {
            return Some(UiLanguage::Ja);
        }
        let idx = self
            .external
            .iter()
            .position(|loc| loc.code.eq_ignore_ascii_case(norm))?;
        u16::try_from(idx).ok().map(UiLanguage::External)
    }

    /// Resolves a locale code case-insensitively, falling back to [`UiLanguage::En`] if unknown.
    pub fn parse_code_or_default(&self, code: &str) -> UiLanguage {
        self.lang_from_code(code).unwrap_or(UiLanguage::En)
    }

    /// Looks up `key` for `lang`, falling back to built-in locale (already overlaid) and then `en`.
    pub fn get(&self, lang: UiLanguage, key: &str) -> Option<&str> {
        let primary = match lang {
            UiLanguage::Ko => self.ko.entries.get(key),
            UiLanguage::En => self.en.entries.get(key),
            UiLanguage::Ja => self.ja.entries.get(key),
            UiLanguage::External(idx) => self
                .external
                .get(usize::from(idx))
                .and_then(|loc| loc.entries.get(key)),
        };
        primary
            .or_else(|| self.en.entries.get(key))
            .map(String::as_str)
    }

    /// Looks up `key` for `lang`, falling back to `en` and finally `key` itself.
    #[inline]
    pub fn t<'a>(&'a self, lang: UiLanguage, key: &'a str) -> &'a str {
        self.get(lang, key).unwrap_or(key)
    }

    /// Looks up `key` for `lang` and substitutes `{name}` placeholders in a single pass.
    pub fn tf(&self, lang: UiLanguage, key: &str, args: &[(&str, &str)]) -> String {
        format_template(self.t(lang, key), args)
    }
}

/// Initializes the global locale store from `MIRAGE_LOCALES_DIR` (if set and non-empty) or
/// `<current_exe_dir>/locales`. Safe no-op if the global store is already initialized.
pub fn init_locales_from_exe_dir() {
    let _ = GLOBAL_STORE.get_or_init(|| match resolve_external_locales_dir() {
        Some(dir) => LocaleStore::from_embedded_with_dir(&dir),
        None => LocaleStore::embedded_only(),
    });
}

/// Returns the process-wide locale store, lazily falling back to embedded locales (e.g. in tests).
#[inline]
pub fn global_store() -> &'static LocaleStore {
    GLOBAL_STORE.get_or_init(LocaleStore::embedded_only)
}

#[cfg(not(test))]
pub(super) fn with_serde_store<R>(f: impl FnOnce(&LocaleStore) -> R) -> R {
    f(global_store())
}

#[cfg(test)]
pub(super) fn with_serde_store<R>(f: impl FnOnce(&LocaleStore) -> R) -> R {
    TEST_SERDE_STORE.with(|slot| {
        if let Some(store) = slot.borrow().as_deref() {
            f(store)
        } else {
            f(global_store())
        }
    })
}

/// Temporarily binds `store` on the current test thread for `UiLanguage` serde roundtrip tests
/// without mutating the process-wide `OnceLock`.
#[cfg(test)]
pub fn with_test_store<R>(store: LocaleStore, f: impl FnOnce(&LocaleStore) -> R) -> R {
    struct ResetGuard(Option<std::sync::Arc<LocaleStore>>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            TEST_SERDE_STORE.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }

    let arc = std::sync::Arc::new(store);
    let prev = TEST_SERDE_STORE.with(|slot| slot.borrow_mut().replace(std::sync::Arc::clone(&arc)));
    let _guard = ResetGuard(prev);
    f(&arc)
}

fn resolve_external_locales_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("MIRAGE_LOCALES_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env_dir));
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("locales")))
}

fn load_embedded_builtin(raw: &str, expected_code: &str, default_name: &str) -> BuiltinLocale {
    let parsed = parse_locale_value(raw)
        .unwrap_or_else(|err| panic!("Embedded locale '{expected_code}.json' is invalid: {err}"));
    BuiltinLocale {
        name: parsed.name.unwrap_or_else(|| default_name.to_owned()),
        entries: parsed.entries,
    }
}

fn collect_sorted_json_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        tracing::warn!(
            target: "mirage_prism::i18n",
            dir = %dir.display(),
            "Failed to list external locales directory"
        );
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    paths
}

fn parse_locale_json(raw: &str, path: &Path) -> Option<ParsedLocaleFile> {
    match parse_locale_value(raw) {
        Ok(parsed) => Some(parsed),
        Err(reason) => {
            tracing::warn!(
                target: "mirage_prism::i18n",
                path = %path.display(),
                error = %reason,
                "Ignoring malformed external locale JSON"
            );
            None
        }
    }
}

fn parse_locale_value(raw: &str) -> Result<ParsedLocaleFile, String> {
    let stripped = raw.trim_start_matches('\u{FEFF}');
    let value: Value = serde_json::from_str(stripped).map_err(|err| err.to_string())?;
    let Some(map) = value.as_object() else {
        return Err("root JSON value must be an object".to_owned());
    };

    let (code, name) = match map.get("_meta").and_then(Value::as_object) {
        Some(meta) => (
            meta.get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            meta.get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        ),
        None => (None, None),
    };

    let mut entries = HashMap::with_capacity(map.len());
    for (key, val) in map {
        if key == "_meta" {
            continue;
        }
        if let Some(text) = val.as_str() {
            entries.insert(key.clone(), text.to_owned());
        }
    }
    Ok(ParsedLocaleFile {
        code,
        name,
        entries,
    })
}

fn resolve_locale_code(meta_code: Option<&str>, path: &Path) -> Option<String> {
    let raw = meta_code.or_else(|| path.file_stem().and_then(|s| s.to_str()))?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
}

fn apply_parsed_locale(
    store: &mut LocaleStore,
    external_map: &mut BTreeMap<String, ExternalLocale>,
    code: String,
    name: Option<String>,
    entries: HashMap<String, String>,
) {
    match code.as_str() {
        "ko" => {
            if let Some(n) = name {
                store.ko.name = n;
            }
            store.ko.entries.extend(entries);
        }
        "en" => {
            if let Some(n) = name {
                store.en.name = n;
            }
            store.en.entries.extend(entries);
        }
        "ja" => {
            if let Some(n) = name {
                store.ja.name = n;
            }
            store.ja.entries.extend(entries);
        }
        _ => {
            external_map
                .entry(code.clone())
                .and_modify(|existing| {
                    if let Some(ref n) = name {
                        existing.name.clone_from(n);
                    }
                    existing.entries.extend(entries.clone());
                })
                .or_insert_with(|| ExternalLocale {
                    name: name.unwrap_or_else(|| code.clone()),
                    code,
                    entries,
                });
        }
    }
}

fn format_template(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find('}') {
            let token = &after_open[..close];
            if let Some(inner_open) = token.find('{') {
                out.push('{');
                out.push_str(&token[..inner_open]);
                rest = &after_open[inner_open..];
                continue;
            }
            if let Some(&(_, value)) = args.iter().find(|&&(k, _)| k == token) {
                out.push_str(value);
            } else {
                out.push('{');
                out.push_str(token);
                out.push('}');
            }
            rest = &after_open[close + 1..];
        } else {
            out.push('{');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}
