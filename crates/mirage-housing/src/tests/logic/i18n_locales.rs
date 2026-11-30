use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::i18n::{LocaleStore, UiLanguage, with_test_store};
use crate::keybinds::{ShortcutAction, ShortcutGroup};
use crate::settings::AppSettings;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("mirage-prism-{tag}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp locale dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Extracts top-level JSON object keys in file order without deduplicating or sorting,
/// so tests can assert `_meta` comes first, keys are strictly alphabetical, and there are
/// no duplicate keys in the raw file.
fn parse_raw_top_level_keys(raw: &str) -> Vec<String> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut depth = 0i32;
    let mut expect_key = false;
    let mut keys = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'{' => {
                depth += 1;
                if depth == 1 {
                    expect_key = true;
                }
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                i += 1;
            }
            b',' => {
                if depth == 1 {
                    expect_key = true;
                }
                i += 1;
            }
            b':' => {
                if depth == 1 {
                    expect_key = false;
                }
                i += 1;
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                if depth == 1 && expect_key {
                    let parsed: String =
                        serde_json::from_str(&raw[start..i]).expect("valid JSON key string");
                    keys.push(parsed);
                    expect_key = false;
                }
            }
            _ => i += 1,
        }
    }
    keys
}

fn extract_placeholders(template: &str) -> BTreeSet<String> {
    let mut placeholders = BTreeSet::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        let token = &after_open[..close];
        if let Some(inner_open) = token.find('{') {
            rest = &after_open[inner_open..];
            continue;
        }
        if !token.is_empty() {
            placeholders.insert(token.to_owned());
        }
        rest = &after_open[close + 1..];
    }
    placeholders
}

fn load_and_validate_builtin_locale_file(
    locales_dir: &Path,
    expected_code: &str,
) -> BTreeMap<String, String> {
    let path = locales_dir.join(format!("{expected_code}.json"));
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    assert!(
        !raw.starts_with('\u{FEFF}'),
        "{} must not start with UTF-8 BOM",
        path.display()
    );

    let raw_keys = parse_raw_top_level_keys(&raw);
    assert!(
        raw_keys.first().map(String::as_str) == Some("_meta"),
        "{}: first top-level key must be `_meta`",
        path.display()
    );
    let data_keys = &raw_keys[1..];
    for pair in data_keys.windows(2) {
        assert!(
            pair[0] < pair[1],
            "{}: keys must be strictly sorted and unique (`{}` before `{}`)",
            path.display(),
            pair[0],
            pair[1]
        );
    }

    let root: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("{}: invalid JSON: {err}", path.display()));
    let obj = root
        .as_object()
        .unwrap_or_else(|| panic!("{}: root must be an object", path.display()));

    let meta = obj
        .get("_meta")
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("{}: `_meta` must be an object", path.display()));
    assert_eq!(
        meta.get("code").and_then(Value::as_str),
        Some(expected_code),
        "{}: `_meta.code` mismatch",
        path.display()
    );
    let meta_name = meta
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{}: `_meta.name` must be a string", path.display()));
    assert!(
        !meta_name.trim().is_empty(),
        "{}: `_meta.name` must not be empty",
        path.display()
    );

    let mut entries = BTreeMap::new();
    for (key, val) in obj {
        if key == "_meta" {
            continue;
        }
        let text = val.as_str().unwrap_or_else(|| {
            panic!(
                "{}: key `{key}` must have a string value, found {val}",
                path.display()
            )
        });
        assert!(
            !text.trim().is_empty(),
            "{}: key `{key}` must not be empty",
            path.display()
        );
        entries.insert(key.clone(), text.to_owned());
    }
    assert_eq!(
        entries.len(),
        data_keys.len(),
        "{}: duplicate keys detected",
        path.display()
    );
    entries
}

#[test]
fn quick_no_assets_i18n_locale_files_key_and_placeholder_parity() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let locales_dir = workspace_root.join("locales");
    let en = load_and_validate_builtin_locale_file(&locales_dir, "en");
    let ko = load_and_validate_builtin_locale_file(&locales_dir, "ko");
    let ja = load_and_validate_builtin_locale_file(&locales_dir, "ja");

    assert!(!en.is_empty(), "en.json must contain locale keys");

    let en_keys: BTreeSet<&String> = en.keys().collect();
    let ko_keys: BTreeSet<&String> = ko.keys().collect();
    let ja_keys: BTreeSet<&String> = ja.keys().collect();
    assert_eq!(en_keys, ko_keys, "en.json and ko.json key sets must match");
    assert_eq!(en_keys, ja_keys, "en.json and ja.json key sets must match");

    for (key, en_val) in &en {
        let en_ph = extract_placeholders(en_val);
        let ko_ph = extract_placeholders(&ko[key]);
        let ja_ph = extract_placeholders(&ja[key]);
        assert_eq!(
            en_ph, ko_ph,
            "placeholder mismatch between en and ko for key `{key}`"
        );
        assert_eq!(
            en_ph, ja_ph,
            "placeholder mismatch between en and ja for key `{key}`"
        );
    }

    for lang in UiLanguage::ALL {
        for group in ShortcutGroup::ALL {
            let lbl = group.label(lang);
            assert!(!lbl.is_empty());
            assert!(
                !lbl.starts_with("shortcut."),
                "unresolved shortcut group label `{lbl}` in {lang:?}"
            );
        }
        for action in ShortcutAction::ALL {
            let lbl = action.label(lang);
            assert!(!lbl.is_empty());
            assert!(
                !lbl.starts_with("shortcut."),
                "unresolved shortcut action label `{lbl}` in {lang:?}"
            );
        }
    }
}

#[test]
fn quick_no_assets_i18n_external_override_and_community_language() {
    let temp = TempDirGuard::new("i18n-locales");
    let dir = temp.path();

    fs::write(
        dir.join("ko.json"),
        r#"{
  "_meta": { "code": "ko", "name": "한국어 (커스텀)" },
  "district.mist": "안개마을 커스텀",
  "ignored_non_string": 123
}"#,
    )
    .expect("write ko override");

    // Prefix with UTF-8 BOM and uppercase `_meta.code` to verify normalization & BOM stripping.
    fs::write(
        dir.join("zh-cn.json"),
        "\u{FEFF}{\n  \"_meta\": { \"code\": \"ZH-CN\", \"name\": \"简体中文\" },\n  \"district.mist\": \"海雾村\",\n  \"shortcut.action.undo\": \"撤销\",\n  \"sample.formatted\": \"你好 {user} — {count} 项 ({user})\"\n}\n",
    )
    .expect("write zh-cn locale");

    // Omit `_meta.code` so filename stem `de` becomes the code.
    fs::write(
        dir.join("de.json"),
        r#"{
  "_meta": { "name": "Deutsch" },
  "district.mist": "Dorf des Nebels"
}"#,
    )
    .expect("write de locale");

    // Malformed / non-object / non-json files must be ignored safely without panicking.
    fs::write(dir.join("broken.json"), "{ invalid json !!!").expect("write broken json");
    fs::write(dir.join("array.json"), "[1, 2, 3]").expect("write array json");
    fs::write(dir.join("notes.txt"), "not a locale file").expect("write txt file");

    let store = LocaleStore::from_embedded_with_dir(dir);
    let available = store.available_languages();
    assert_eq!(available.len(), 5);
    assert_eq!(available[0], UiLanguage::Ko);
    assert_eq!(available[1], UiLanguage::En);
    assert_eq!(available[2], UiLanguage::Ja);

    // External locales are sorted alphabetically by normalized lowercase code: `de` then `zh-cn`.
    let de = available[3];
    let zh_cn = available[4];
    assert_eq!(de, UiLanguage::External(0));
    assert_eq!(zh_cn, UiLanguage::External(1));
    assert_eq!(store.code_of(de), "de");
    assert_eq!(store.display_label_of(de), "Deutsch");
    assert_eq!(store.code_of(zh_cn), "zh-cn");
    assert_eq!(store.display_label_of(zh_cn), "简体中文");

    // Built-in `ko` override + fallback to embedded `ko` for untouched keys.
    assert_eq!(store.display_label_of(UiLanguage::Ko), "한국어 (커스텀)");
    assert_eq!(store.t(UiLanguage::Ko, "district.mist"), "안개마을 커스텀");
    assert_eq!(store.t(UiLanguage::Ko, "district.shirogane"), "시로가네");
    assert!(store.get(UiLanguage::Ko, "ignored_non_string").is_none());

    // Community language translated keys + English fallback + raw key fallback.
    assert_eq!(store.t(zh_cn, "district.mist"), "海雾村");
    assert_eq!(store.t(zh_cn, "shortcut.action.undo"), "撤销");
    assert_eq!(store.t(zh_cn, "district.shirogane"), "Shirogane");
    assert_eq!(store.t(de, "district.mist"), "Dorf des Nebels");
    assert_eq!(store.t(de, "district.empyreum"), "Empyreum");
    assert_eq!(store.t(zh_cn, "missing.unknown.key"), "missing.unknown.key");

    // Template formatting: single-pass substitution, reordered/repeated/omitted args, safe values.
    assert_eq!(
        store.tf(
            zh_cn,
            "sample.formatted",
            &[("count", "3"), ("user", "{count}")]
        ),
        "你好 {count} — 3 项 ({count})"
    );
    assert_eq!(
        store.tf(zh_cn, "sample.formatted", &[("user", "Alice")]),
        "你好 Alice — {count} 项 (Alice)"
    );
    assert_eq!(
        store.tf(UiLanguage::En, "district.mist", &[("unused", "1")]),
        "Mist"
    );
    assert_eq!(
        UiLanguage::En.tf("district.mist", &[("unused", "1")]),
        "Mist"
    );
    assert_eq!(UiLanguage::Ko.tf("district.mist", &[]), "안개빛 마을");

    // Serde roundtrip for built-in, external (case-insensitive), unknown fallback, and AppSettings.
    with_test_store(store, |_| {
        for (lang, expected_json) in [
            (UiLanguage::Ko, "\"ko\""),
            (UiLanguage::En, "\"en\""),
            (UiLanguage::Ja, "\"ja\""),
            (de, "\"de\""),
            (zh_cn, "\"zh-cn\""),
        ] {
            let encoded = serde_json::to_string(&lang).expect("serialize UiLanguage");
            assert_eq!(encoded, expected_json);
            let decoded: UiLanguage =
                serde_json::from_str(&encoded).expect("deserialize UiLanguage");
            assert_eq!(decoded, lang);
        }

        let upper_zh: UiLanguage =
            serde_json::from_str("\"ZH-CN\"").expect("case-insensitive external code");
        assert_eq!(upper_zh, zh_cn);

        let unknown: UiLanguage =
            serde_json::from_str("\"xx-removed\"").expect("unknown code falls back to En");
        assert_eq!(unknown, UiLanguage::En);

        let mut settings = AppSettings::default();
        settings.interface.ui_language = Some(zh_cn);
        let json = serde_json::to_string(&settings).expect("serialize AppSettings");
        assert!(json.contains("\"ui_language\":\"zh-cn\""));
        let decoded: AppSettings = serde_json::from_str(&json).expect("deserialize AppSettings");
        assert_eq!(decoded.interface.ui_language, Some(zh_cn));
    });
}

#[derive(Debug, PartialEq, Eq)]
enum RustToken {
    Ident(String),
    StrLit(String),
    Punct(char),
}

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
    let mut depth = 1usize;
    while i + 1 < bytes.len() && depth > 0 {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    i
}

fn read_regular_string(raw: &str, bytes: &[u8], start: usize) -> (String, usize) {
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                b'\'' => out.push('\''),
                b'\r' | b'\n' => {
                    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                        i += 1;
                    }
                    continue;
                }
                other => {
                    out.push('\\');
                    out.push(char::from(other));
                }
            }
            i += 1;
        } else if b == b'"' {
            return (out, i + 1);
        } else {
            let ch = raw[i..].chars().next().expect("valid utf-8 char");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, i)
}

fn try_read_raw_string(raw: &str, bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let mut i = start + 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    let content_start = i;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes
                && i + 1 + matched < bytes.len()
                && bytes[i + 1 + matched] == b'#'
            {
                matched += 1;
            }
            if matched == hashes {
                let text = raw[content_start..i].to_owned();
                return Some((text, i + 1 + hashes));
            }
        }
        i += 1;
    }
    Some((raw[content_start..].to_owned(), bytes.len()))
}

fn skip_char_or_lifetime(bytes: &[u8], start: usize) -> usize {
    let i = start + 1;
    if i >= bytes.len() {
        return i;
    }
    if bytes[i] == b'\\' {
        let mut j = i + 1;
        while j < bytes.len() && bytes[j] != b'\'' {
            j += 1;
        }
        return (j + 1).min(bytes.len());
    }
    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
        return i + 2;
    }
    // UTF-8 multi-byte char literal `'·'` vs lifetime `'a`
    let mut j = i;
    while j < bytes.len() && !bytes[j].is_ascii() {
        j += 1;
    }
    if j > i && j < bytes.len() && bytes[j] == b'\'' {
        return j + 1;
    }
    i
}

fn tokenize_rust_source(raw: &str) -> Vec<RustToken> {
    let bytes = raw.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i = skip_block_comment(bytes, i + 2);
                continue;
            }
        }
        if b == b'r'
            && let Some((lit, next)) = try_read_raw_string(raw, bytes, i)
        {
            tokens.push(RustToken::StrLit(lit));
            i = next;
            continue;
        }
        if matches!(b, b'b' | b'c') && i + 1 < bytes.len() && matches!(bytes[i + 1], b'"' | b'r') {
            if bytes[i + 1] == b'"' {
                let (_, next) = read_regular_string(raw, bytes, i + 1);
                i = next;
                continue;
            }
            if let Some((_, next)) = try_read_raw_string(raw, bytes, i + 1) {
                i = next;
                continue;
            }
        }
        if b == b'"' {
            let (lit, next) = read_regular_string(raw, bytes, i);
            tokens.push(RustToken::StrLit(lit));
            i = next;
            continue;
        }
        if b == b'\'' {
            i = skip_char_or_lifetime(bytes, i);
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(RustToken::Ident(raw[start..i].to_owned()));
            continue;
        }
        if b.is_ascii_digit() {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        tokens.push(RustToken::Punct(char::from(b)));
        i += 1;
    }
    tokens
}

fn find_matching_delim(tokens: &[RustToken], open_idx: usize, open: char, close: char) -> usize {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        if *tok == RustToken::Punct(open) {
            depth += 1;
        } else if *tok == RustToken::Punct(close) {
            depth -= 1;
            if depth == 0 {
                return idx;
            }
        }
    }
    tokens.len().saturating_sub(1)
}

fn is_cfg_test_attribute(attr_tokens: &[RustToken]) -> bool {
    matches!(
        attr_tokens,
        [
            RustToken::Ident(cfg),
            RustToken::Punct('('),
            RustToken::Ident(test_kw),
            RustToken::Punct(')'),
        ] if cfg == "cfg" && test_kw == "test"
    )
}

fn strip_cfg_test_items(tokens: &[RustToken]) -> Vec<&RustToken> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i] == RustToken::Punct('#') && tokens.get(i + 1) == Some(&RustToken::Punct('[')) {
            let attr_end = find_matching_delim(tokens, i + 1, '[', ']');
            if is_cfg_test_attribute(&tokens[i + 2..attr_end]) {
                let mut k = attr_end + 1;
                while k < tokens.len()
                    && tokens[k] == RustToken::Punct('#')
                    && tokens.get(k + 1) == Some(&RustToken::Punct('['))
                {
                    k = find_matching_delim(tokens, k + 1, '[', ']') + 1;
                }
                while k < tokens.len() {
                    if tokens[k] == RustToken::Punct('{') {
                        k = find_matching_delim(tokens, k, '{', '}') + 1;
                        break;
                    }
                    if tokens[k] == RustToken::Punct(';') {
                        k += 1;
                        break;
                    }
                    k += 1;
                }
                i = k;
                continue;
            }
        }
        out.push(&tokens[i]);
        i += 1;
    }
    out
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn extract_tf_arg_names(slice_tokens: &[&RustToken]) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut i = 0usize;
    while i < slice_tokens.len() {
        if *slice_tokens[i] == RustToken::Punct(',') {
            i += 1;
            continue;
        }
        if *slice_tokens[i] != RustToken::Punct('(') {
            return None;
        }
        let mut depth = 1usize;
        let tuple_start = i + 1;
        i += 1;
        while i < slice_tokens.len() && depth > 0 {
            match slice_tokens[i] {
                RustToken::Punct('(') => depth += 1,
                RustToken::Punct(')') => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let tuple_end = i - 1;
        let RustToken::StrLit(arg_name) = slice_tokens.get(tuple_start)? else {
            return None;
        };
        if slice_tokens.get(tuple_start + 1) != Some(&&RustToken::Punct(','))
            || tuple_start + 1 >= tuple_end
        {
            return None;
        }
        assert!(
            names.insert(arg_name.clone()),
            "duplicate .tf() placeholder argument `{arg_name}`"
        );
    }
    Some(names)
}

fn find_matching_ref_delim(
    tokens: &[&RustToken],
    open_idx: usize,
    open: char,
    close: char,
) -> usize {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        if **tok == RustToken::Punct(open) {
            depth += 1;
        } else if **tok == RustToken::Punct(close) {
            depth -= 1;
            if depth == 0 {
                return idx;
            }
        }
    }
    tokens.len().saturating_sub(1)
}

const KEY_TABLE_PREFIXES: &[&str] = &[
    "catalog_sort.",
    "district.",
    "history.",
    "house_size.",
    "placement_filter.",
    "role.",
    "shade_group.",
    "shortcut.",
    "special_filter.",
];

fn scan_prod_file_i18n_refs(
    rel: &str,
    tokens: &[&RustToken],
    en: &BTreeMap<String, String>,
    referenced: &mut BTreeSet<String>,
    t_count: &mut usize,
    tf_count: &mut usize,
) {
    let is_key_table_file = rel.ends_with("/i18n/labels.rs") || rel.ends_with("/keybinds.rs");

    for (i, tok) in tokens.iter().enumerate() {
        if let RustToken::StrLit(lit) = tok {
            if en.contains_key(lit) {
                referenced.insert(lit.clone());
            } else if is_key_table_file
                && KEY_TABLE_PREFIXES
                    .iter()
                    .any(|prefix| lit.starts_with(prefix))
            {
                panic!("{rel}: key table references unknown locale key `{lit}`");
            }
        }

        if **tok != RustToken::Punct('.') {
            continue;
        }
        let Some(RustToken::Ident(method)) = tokens.get(i + 1) else {
            continue;
        };
        if tokens.get(i + 2) != Some(&&RustToken::Punct('(')) {
            continue;
        }

        if method == "t"
            && let Some(RustToken::StrLit(key)) = tokens.get(i + 3)
        {
            assert!(
                en.contains_key(key),
                "{rel}: `.t(\"{key}\")` references key missing from locales/en.json"
            );
            referenced.insert(key.clone());
            *t_count += 1;
        } else if method == "tf"
            && let Some(RustToken::StrLit(key)) = tokens.get(i + 3)
        {
            let Some(template) = en.get(key) else {
                panic!("{rel}: `.tf(\"{key}\", ...)` references key missing from locales/en.json");
            };
            referenced.insert(key.clone());
            *tf_count += 1;

            // Validate literal `&[("arg", ...), ...]` placeholder argument names.
            if tokens.get(i + 4) == Some(&&RustToken::Punct(','))
                && tokens.get(i + 5) == Some(&&RustToken::Punct('&'))
                && tokens.get(i + 6) == Some(&&RustToken::Punct('['))
            {
                let close = find_matching_ref_delim(tokens, i + 6, '[', ']');
                let arg_names = extract_tf_arg_names(&tokens[i + 7..close]).unwrap_or_else(|| {
                    panic!("{rel}: failed to parse `.tf(\"{key}\", &[...])` argument slice")
                });
                let expected_ph = extract_placeholders(template);
                assert_eq!(
                    arg_names, expected_ph,
                    "{rel}: `.tf(\"{key}\", ...)` args mismatch placeholders in locales/en.json"
                );
            }
        }
    }
}

#[test]
fn quick_no_assets_i18n_source_keys_and_placeholders_guardrail() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let en = load_and_validate_builtin_locale_file(&manifest_dir.join("locales"), "en");

    let mut rs_files = Vec::new();
    for rel_root in ["src", "crates/mirage-housing/src", "crates/mirage-ui/src"] {
        collect_rs_files(&manifest_dir.join(rel_root), &mut rs_files);
    }
    assert!(
        !rs_files.is_empty(),
        "expected Rust sources under workspace app crates"
    );

    let mut referenced = BTreeSet::new();
    let mut t_count = 0usize;
    let mut tf_count = 0usize;

    for path in &rs_files {
        let rel = path
            .strip_prefix(manifest_dir)
            .expect("relative to manifest")
            .to_string_lossy()
            .replace('\\', "/");
        let raw =
            fs::read_to_string(path).unwrap_or_else(|err| panic!("failed to read {rel}: {err}"));
        let tokens = tokenize_rust_source(&raw);

        // (d) Zero `.pick(` calls anywhere in `src/` (including `src/tests/`).
        for win in tokens.windows(3) {
            if win[0] == RustToken::Punct('.')
                && matches!(&win[1], RustToken::Ident(name) if name == "pick")
                && win[2] == RustToken::Punct('(')
            {
                panic!("{rel}: legacy `.pick(...)` call found; use `.t(...)` or `.tf(...)`");
            }
        }

        if rel.contains("/tests/")
            || rel.starts_with("src/tests/")
            || rel.ends_with("/i18n/store.rs")
        {
            continue;
        }
        let prod_tokens = strip_cfg_test_items(&tokens);
        scan_prod_file_i18n_refs(
            &rel,
            &prod_tokens,
            &en,
            &mut referenced,
            &mut t_count,
            &mut tf_count,
        );
    }

    assert!(
        t_count > 500,
        "expected >500 literal .t() calls, saw {t_count}"
    );
    assert!(
        tf_count >= 90,
        "expected >=90 literal .tf() calls, saw {tf_count}"
    );

    let unused: Vec<&String> = en.keys().filter(|k| !referenced.contains(*k)).collect();
    assert!(
        unused.is_empty(),
        "unused locale keys in locales/en.json ({}): {:?}",
        unused.len(),
        &unused[..unused.len().min(20)]
    );
}
