use std::fmt::{self, Write as _};

pub(super) const EVENT_LIMIT: usize = 64 * 1024;
const OVERSIZE: &str = "[oversize]";
const TRUNCATED: &str = "[truncated]";

#[derive(Default)]
pub(super) struct RedactionConfig {
    roots: Vec<(String, &'static str)>,
    username: Option<String>,
}

fn separator(c: char) -> bool {
    matches!(c, '/' | '\\')
}

fn delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '=' | '<' | '>' | '(' | ')' | '[' | ']' | ',' | ';' | '|'
        )
}

fn fold_eq(a: char, b: char) -> bool {
    a == b
        || (a.is_ascii() && b.is_ascii() && a.eq_ignore_ascii_case(&b))
        || (!a.is_ascii() && a.to_lowercase().eq(b.to_lowercase()))
}

// Match slash runs as a unit so both displayed paths and JSON/Debug escaped
// paths are recognized. Return the consumed byte length in the original text.
fn match_prefix(text: &str, prefix: &str) -> Option<usize> {
    let mut input = text.char_indices().peekable();
    let mut token = prefix.chars().peekable();
    while let Some(want) = token.next() {
        let (_, got) = input.next()?;
        if separator(want) && separator(got) {
            while token.next_if(|&c| separator(c)).is_some() {}
            while input.next_if(|&(_, c)| separator(c)).is_some() {}
        } else if !fold_eq(want, got) {
            return None;
        }
    }
    Some(input.peek().map_or(text.len(), |(offset, _)| *offset))
}

fn standard_home(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() || bytes.get(1) != Some(&b':') {
        return None;
    }
    let start = 2 + match_prefix(&text[2..], "/Users/")?;
    let tail = &text[start..];
    let end = tail
        .find(|c: char| separator(c) || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '|'))
        .unwrap_or(tail.len());
    (end > 0).then_some(start + end)
}

impl RedactionConfig {
    pub(super) fn from_env() -> Self {
        let roots = [
            ("LOCALAPPDATA", "<LOCAL_APPDATA>"),
            ("APPDATA", "<APPDATA>"),
            ("TEMP", "<TEMP>"),
            ("TMP", "<TEMP>"),
            ("USERPROFILE", "<USER_HOME>"),
        ]
        .into_iter()
        .filter_map(|(key, label)| std::env::var(key).ok().map(|root| (root, label)));
        Self::new(roots, std::env::var("USERNAME").ok())
    }

    pub(super) fn new(
        roots: impl IntoIterator<Item = (String, &'static str)>,
        username: Option<String>,
    ) -> Self {
        let mut roots: Vec<_> = roots
            .into_iter()
            .map(|(path, label)| (path.trim_end_matches(separator).to_owned(), label))
            .filter(|(path, _)| !path.is_empty())
            .collect();
        roots.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
        Self {
            roots,
            username: username.filter(|name| !name.is_empty()),
        }
    }

    fn replacement(&self, text: &str, previous: Option<char>) -> Option<(usize, &'static str)> {
        if !previous.is_none_or(|c| separator(c) || delimiter(c) || matches!(c, ':' | '?')) {
            return None;
        }
        for (root, label) in &self.roots {
            if let Some(len) = match_prefix(text, root)
                && text[len..]
                    .chars()
                    .next()
                    .is_none_or(|c| separator(c) || delimiter(c))
            {
                return Some((len, label));
            }
        }
        if let Some(len) = standard_home(text) {
            return Some((len, "<USER_HOME>"));
        }
        let name = self.username.as_deref()?;
        let len = match_prefix(text, name)?;
        let next = text[len..].chars().next();
        if next.is_none_or(|c| separator(c) || delimiter(c))
            && (previous.is_some_and(separator)
                || next.is_some_and(separator)
                || name.chars().count() >= 3)
        {
            return Some((len, "<USER>"));
        }
        None
    }

    pub(super) fn scan(&self, text: &str, out: &mut impl fmt::Write) {
        let mut offset = 0;
        let mut previous = None;
        let mut plain_start = 0;
        while offset < text.len() {
            let tail = &text[offset..];
            // A second check on the worker must not rewrite the first pass's
            // markers, even when a local username happens to be "TEMP" or "USER".
            if tail.starts_with('<')
                && let Some(marker) = [
                    "<LOCAL_APPDATA>",
                    "<APPDATA>",
                    "<TEMP>",
                    "<USER_HOME>",
                    "<USER>",
                ]
                .into_iter()
                .find(|marker| tail.starts_with(marker))
            {
                offset += marker.len();
                previous = Some('>');
                continue;
            }
            if let Some((len, label)) = self.replacement(tail, previous) {
                if out.write_str(&text[plain_start..offset]).is_err()
                    || out.write_str(label).is_err()
                {
                    return;
                }
                offset += len;
                previous = text[..offset].chars().next_back();
                plain_start = offset;
            } else {
                let c = tail.chars().next().unwrap_or_default();
                offset += c.len_utf8();
                previous = Some(c);
            }
        }
        let _ = out.write_str(&text[plain_start..]);
    }

    pub(super) fn redact(&self, text: &str) -> String {
        let mut result = LimitedText::new(512 * 1024);
        if text.len() > result.limit {
            return OVERSIZE.to_owned();
        }
        self.scan(text, &mut result);
        result.finish_field()
    }

    pub(super) fn bounded_record(&self, text: &str, limit: usize) -> String {
        if limit == 0 {
            return String::new();
        }
        let limit_body = limit - 1;
        let mut output = LimitedText::new(limit_body);
        if text.len() > limit.saturating_mul(2) {
            let _ = output.write_str(OVERSIZE);
        } else {
            self.scan(text.trim_end_matches(['\r', '\n']), &mut output);
        }
        output.finish_line()
    }
}

// The formatter receives a real error as soon as it runs out of room. This
// avoids materializing an oversized Debug/Display value before a later slice.
pub(super) struct LimitedText {
    pub(super) text: String,
    limit: usize,
    pub(super) overflowed: bool,
}

impl LimitedText {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            limit,
            overflowed: false,
        }
    }

    pub(super) fn finish_field(self) -> String {
        if self.overflowed {
            OVERSIZE.to_owned()
        } else {
            self.text
        }
    }

    // limit is the maximum body length. The caller reserves an extra byte for LF.
    pub(super) fn finish_line(mut self) -> String {
        if self.overflowed {
            let marker = &TRUNCATED[..self.limit.min(TRUNCATED.len())];
            let body_len = self.limit - marker.len();
            self.text
                .truncate(self.text.floor_char_boundary(body_len.min(self.text.len())));
            self.text.reserve_exact(marker.len());
            self.text.push_str(marker);
        }
        self.text.reserve_exact(1);
        self.text.push('\n');
        self.text
    }
}

impl fmt::Write for LimitedText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.overflowed {
            return Err(fmt::Error);
        }
        let room = self.limit - self.text.len();
        let length = s.floor_char_boundary(room.min(s.len()));
        if length > 0 {
            let needed = self.text.len() + length;
            if needed > self.text.capacity() {
                let capacity = needed
                    .max(self.text.capacity().saturating_mul(2))
                    .min(self.limit);
                self.text.reserve_exact(capacity - self.text.len());
            }
            self.text.push_str(&s[..length]);
        }
        if length == s.len() {
            Ok(())
        } else {
            self.overflowed = true;
            Err(fmt::Error)
        }
    }
}

pub(super) fn bounded_format(args: fmt::Arguments<'_>, limit: usize) -> String {
    let mut text = LimitedText::new(limit);
    if text.write_fmt(args).is_err() {
        return OVERSIZE.to_owned();
    }
    text.finish_field()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_full_components_and_escaped_paths_with_longest_root_first() {
        let config = RedactionConfig::new(
            [
                (r"D:\Profilés\길".into(), "<USER_HOME>"),
                (r"D:\Profilés\길\Temp".into(), "<TEMP>"),
            ],
            Some("길".to_owned()),
        );
        assert_eq!(
            config.redact(r#"path="d:\\PROFILÉS\\길\\temp\\x""#),
            r#"path="<TEMP>\\x""#
        );
        assert_eq!(config.redact("D:/Profilés/길이/x"), "D:/Profilés/길이/x");
        assert_eq!(config.redact("D:/Profiles/길/x"), "D:/Profiles/<USER>/x");
        assert_eq!(
            config.redact(r"C:\Users\Jane Doe\Desktop"),
            r"<USER_HOME>\Desktop"
        );
    }

    #[test]
    fn cuts_only_after_redaction_and_keeps_newline_inside_limit() {
        let config = RedactionConfig::default();
        let source = format!("{} C:/Users/privateuser/file", "집".repeat(28));
        let output = config.bounded_record(&source, 88);
        assert!(output.len() <= 88 && output.ends_with("[truncated]\n"));
        assert!(!output.contains("private"));
        assert_eq!(
            config.bounded_record(&"x".repeat(500_000), EVENT_LIMIT),
            "[oversize]\n"
        );
    }

    #[test]
    fn final_check_preserves_existing_placeholders() {
        let config = RedactionConfig::new([(r"D:\Cache".into(), "<TEMP>")], Some("TEMP".into()));
        let first = config.redact(r"D:\Cache\TEMP\file");
        assert_eq!(first, r"<TEMP>\<USER>\file");
        assert_eq!(config.redact(&first), first);
    }
}
