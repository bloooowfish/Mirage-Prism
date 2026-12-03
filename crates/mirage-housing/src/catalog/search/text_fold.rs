use unicode_normalization::UnicodeNormalization;

use crate::assets::exd_fast::ExhLang;

const HANGUL_SYLLABLE_BASE: u32 = 0xAC00;
const HANGUL_SYLLABLE_END: u32 = 0xD7A3;
const HANGUL_CHOSUNG_STRIDE: u32 = 588;

const HANGUL_CHOSUNG: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];

/// Lowercases Unicode text, normalizes fullwidth ASCII & curly apostrophes, and collapses
/// whitespace into single ASCII spaces.
pub fn fold_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in normalized_search_chars(input) {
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

fn normalized_search_chars(input: &str) -> impl Iterator<Item = char> + '_ {
    // Compose syllables before folding the remaining standalone leading consonants.
    input.nfc().map(|ch| match ch {
        '\u{1100}'..='\u{1112}' => HANGUL_CHOSUNG[(ch as u32 - 0x1100) as usize],
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(ch) - 0xFEE0).unwrap_or(ch),
        _ => ch,
    })
}

pub(super) fn is_hangul_jamo(ch: char) -> bool {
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
    for ch in normalized_search_chars(input) {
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

pub(super) fn detect_script_lang(text: &str) -> ExhLang {
    let mut has_cjk = false;
    for ch in text.chars() {
        let cp = u32::from(ch);
        if (HANGUL_SYLLABLE_BASE..=HANGUL_SYLLABLE_END).contains(&cp) || is_hangul_jamo(ch) {
            return ExhLang::Ko;
        }
        if matches!(cp, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF) {
            has_cjk = true;
        }
    }
    if has_cjk { ExhLang::Ja } else { ExhLang::En }
}
