use crate::assets::exd_fast::ExhLang;
use crate::catalog::types::{
    CatalogRole, FurnitureEntry, FurnitureSubTags, MaterialChoiceEntry, PlacementCategory,
    SpecialBehavior, StainEntry,
};
use crate::housing_scene::ids::ZoneScope;
use unicode_normalization::UnicodeNormalization;

const HANGUL_SYLLABLE_BASE: u32 = 0xAC00;
const HANGUL_SYLLABLE_END: u32 = 0xD7A3;
const HANGUL_CHOSUNG_STRIDE: u32 = 588;

const HANGUL_CHOSUNG: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];

struct LatinRules {
    phrases: &'static [&'static str],
    word_suffixes: &'static [&'static str],
    exclude_phrases: &'static [&'static str],
    exclude_suffixes: &'static [&'static str],
}

impl LatinRules {
    const fn phrases(phrases: &'static [&'static str]) -> Self {
        Self {
            phrases,
            word_suffixes: &[],
            exclude_phrases: &[],
            exclude_suffixes: &[],
        }
    }
}

struct CjkRules {
    includes: &'static [&'static str],
    excludes: &'static [&'static str],
    guarded: &'static [(&'static str, &'static [&'static str])],
}

impl CjkRules {
    const fn includes(includes: &'static [&'static str]) -> Self {
        Self {
            includes,
            excludes: &[],
            guarded: &[],
        }
    }
}

struct SubTagSpec {
    bit: u16,
    en: LatinRules,
    ko: CjkRules,
    ja: CjkRules,
    de: LatinRules,
    fr: LatinRules,
}

const LOFT_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::LOFT,
    en: LatinRules::phrases(&["loft", "lofts", "mezzanine", "mezzanines"]),
    ko: CjkRules::includes(&["로프트", "다락"]),
    ja: CjkRules::includes(&["ロフト", "メザニン"]),
    de: LatinRules {
        phrases: &["empore", "emporen", "hochbett", "mezzanine"],
        word_suffixes: &["empore", "hochbett"],
        exclude_phrases: &[],
        exclude_suffixes: &[],
    },
    fr: LatinRules::phrases(&["mezzanine", "mezzanines"]),
};

const PARTITION_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::PARTITION,
    en: LatinRules {
        phrases: &[
            "partition",
            "partitions",
            "pillar",
            "pillars",
            "column",
            "columns",
            "screen",
            "screens",
            "arch",
            "arches",
            "archway",
            "archways",
            "doorway",
            "doorways",
            "panel",
            "panels",
            "alcove",
            "alcoves",
        ],
        word_suffixes: &[],
        exclude_phrases: &["arch window", "floor panel"],
        exclude_suffixes: &[],
    },
    ko: CjkRules {
        includes: &["파티션", "칸막이", "기둥", "아치", "병풍", "문틀", "가벽"],
        excludes: &["아치 창문", "아치형 창문"],
        guarded: &[],
    },
    ja: CjkRules {
        includes: &[
            "パーティション",
            "パーテーション",
            "ピラー",
            "スクリーン",
            "衝立",
            "屏風",
            "間仕切り",
            "自在内壁",
            "白銀柱",
            "白銀床柱",
            "複製サレタ柱",
        ],
        excludes: &[],
        guarded: &[("アーチ", &["ウィンドウ"])],
    },
    de: LatinRules {
        phrases: &[
            "trennwand",
            "raumteiler",
            "raumtrenner",
            "wandschirm",
            "stellschirm",
            "säule",
            "säulen",
            "pfeiler",
            "partition",
            "alkoven",
            "marmorbogen",
            "gartenbogen",
            "triumphbogen",
            "bogen",
        ],
        word_suffixes: &[
            "trennwand",
            "raumteiler",
            "raumtrenner",
            "wandschirm",
            "stellschirm",
            "säule",
            "säulen",
            "pfeiler",
            "partition",
            "alkoven",
        ],
        exclude_phrases: &["miniatur"],
        exclude_suffixes: &[],
    },
    fr: LatinRules {
        phrases: &[
            "cloison",
            "cloisons",
            "cloisonnante",
            "partition",
            "partitions",
            "paravent",
            "paravents",
            "pilier",
            "piliers",
            "colonne",
            "colonnes",
            "arche",
            "arches",
            "alcôve",
            "alcôves",
            "fusuma",
            "panneau",
            "panneaux",
        ],
        word_suffixes: &[],
        exclude_phrases: &[
            "miniature",
            "panneau danger",
            "panneau en céramique",
            "colonne de douche",
        ],
        exclude_suffixes: &[],
    },
};

const LIGHTING_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::LIGHTING,
    en: LatinRules {
        phrases: &[
            "lamp",
            "lamps",
            "lamppost",
            "lampposts",
            "cosmolamp",
            "lantern",
            "lanterns",
            "candle",
            "candles",
            "candlestand",
            "candlestands",
            "candlelit",
            "candelabra",
            "candelabras",
            "chandelier",
            "chandeliers",
            "sconce",
            "sconces",
            "torch",
            "torches",
            "brazier",
            "braziers",
            "fireplace",
            "fireplaces",
            "hearth",
            "hearths",
            "fire pit",
            "pricket",
            "prickets",
            "beacon",
            "beacons",
            "campfire",
            "campfires",
            "bonfire",
            "bonfires",
            "lighting",
            "spotlight",
            "spotlights",
            "streetlight",
            "streetlights",
            "waylight",
            "waylights",
            "pendant light",
            "floor light",
            "wall light",
            "ceiling light",
            "table light",
            "path light",
            "studio light",
            "luminous",
        ],
        word_suffixes: &[],
        exclude_phrases: &["authentic copy of"],
        exclude_suffixes: &[],
    },
    ko: CjkRules {
        includes: &[
            "조명",
            "램프",
            "랜턴",
            "등불",
            "촛대",
            "양초",
            "난로",
            "벽난로",
            "화로",
            "가로등",
            "벽등",
            "샹들리에",
            "횃불",
            "네온",
            "등롱",
            "초롱",
            "모닥불",
            "봉화",
            "다운라이트",
            "스포트라이트",
        ],
        excludes: &["포스터"],
        guarded: &[],
    },
    ja: CjkRules {
        includes: &[
            "フロアライト",
            "ウォールライト",
            "スポットライト",
            "ペンダントライト",
            "フットライト",
            "スタンドライト",
            "シーリングライト",
            "テーブルライト",
            "ダウンライト",
            "トップライト",
            "ステップライト",
            "パーティライト",
            "ハイウェイライト",
            "ランプ",
            "ランタン",
            "キャンドル",
            "燭台",
            "暖炉",
            "ファイアプレイス",
            "オープンハース",
            "照明",
            "行灯",
            "行燈",
            "提灯",
            "灯籠",
            "灯篭",
            "瓦灯",
            "街灯",
            "シャンデリア",
            "ブラケット",
            "トーチ",
            "ネオン",
            "ブレイザー",
            "篝火",
            "プリケット",
            "囲炉裏",
            "蛍籠",
            "焚火炉",
            "ボーンファイア",
        ],
        excludes: &["ポスター"],
        guarded: &[],
    },
    de: LatinRules {
        phrases: &[
            "lampe",
            "lampen",
            "laterne",
            "laternen",
            "kerze",
            "kerzen",
            "kandelaber",
            "kamin",
            "leuchte",
            "leuchten",
            "beleuchtung",
            "scheinwerfer",
            "fackel",
            "fackeln",
            "feuerschale",
            "feuerstelle",
            "lagerfeuer",
            "wachfeuer",
            "leuchtkörper",
            "laternenmast",
            "laternenfahl",
            "lampenbaum",
            "lampenpfosten",
            "kerzensammlung",
            "kerzenständer",
            "kerzenhalter",
            "wandlicht",
            "trittlicht",
            "irrlicht",
            "plasmakugel",
            "blitzkugel",
            "feuerbecken",
        ],
        word_suffixes: &[
            "lampe",
            "laterne",
            "kerze",
            "kandelaber",
            "kamin",
            "leuchte",
            "beleuchtung",
            "scheinwerfer",
            "fackel",
            "feuerschale",
            "feuerstelle",
            "lagerfeuer",
            "wachfeuer",
            "laternenmast",
            "laternenfahl",
            "lampenbaum",
            "lampenpfosten",
            "kerzenständer",
            "kerzenhalter",
            "wandlicht",
            "trittlicht",
            "irrlicht",
            "feuerbecken",
        ],
        exclude_phrases: &["plakat", "poster"],
        exclude_suffixes: &[],
    },
    fr: LatinRules {
        phrases: &[
            "lampe",
            "lampes",
            "lampadaire",
            "lampadaires",
            "lanterne",
            "lanternes",
            "bougie",
            "bougies",
            "chandelle",
            "chandelles",
            "chandelier",
            "chandeliers",
            "candélabre",
            "candélabres",
            "cheminée",
            "cheminées",
            "âtre",
            "foyer",
            "luminaire",
            "luminaires",
            "éclairage",
            "éclairée",
            "éclairé",
            "flambeau",
            "flambeaux",
            "torche",
            "torches",
            "torchère",
            "torchères",
            "braséro",
            "braséros",
            "fanal",
            "quinquet",
            "girandole",
            "réverbère",
            "néon",
            "néons",
            "projecteur",
            "andon",
            "feu de camp",
        ],
        word_suffixes: &[],
        exclude_phrases: &["affiche", "projecteur de ciel"],
        exclude_suffixes: &[],
    },
};

const FAUX_WINDOW_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::FAUX_WINDOW,
    en: LatinRules::phrases(&[
        "window",
        "windows",
        "windowed",
        "windoor",
        "skylight",
        "skylights",
        "faux window",
        "stained crystal",
    ]),
    ko: CjkRules::includes(&[
        "창문",
        "모조 창",
        "가짜 창",
        "채광창",
        "천창",
        "스테인드글라스",
        "스테인드 크리스탈",
    ]),
    ja: CjkRules::includes(&["ウィンドウ", "窓", "ステンドクリスタル", "だまし障子"]),
    de: LatinRules {
        phrases: &[
            "fenster",
            "fensterimitation",
            "gitterfensterschrank",
            "gitterfensterbank",
        ],
        word_suffixes: &[
            "fenster",
            "fensterimitation",
            "fensterschrank",
            "fensterbank",
        ],
        exclude_phrases: &[],
        exclude_suffixes: &[],
    },
    fr: LatinRules {
        phrases: &[
            "fenêtre",
            "fenêtres",
            "vitrine extérieure",
            "vitrail",
            "vitraux",
        ],
        word_suffixes: &[],
        exclude_phrases: &["lanterne à vitrail"],
        exclude_suffixes: &[],
    },
};

const STAGE_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::STAGE,
    en: LatinRules {
        phrases: &[
            "stage",
            "stages",
            "stair",
            "stairs",
            "staircase",
            "staircases",
            "stairway",
            "stairways",
            "step",
            "steps",
            "stepladder",
            "platform",
            "platforms",
            "podium",
            "podiums",
            "dais",
            "daises",
        ],
        word_suffixes: &[],
        exclude_phrases: &["platform bed"],
        exclude_suffixes: &[],
    },
    ko: CjkRules::includes(&["무대", "계단", "단상", "발판", "스테이지", "연단", "디딤대"]),
    ja: CjkRules {
        includes: &["ステージ", "階段", "踏み台", "踏台", "ステップ"],
        excludes: &[
            "アジムステップ",
            "ステップキッチン",
            "ステップベッド",
            "ステップライト",
            "ステップストーン",
            "ステップウッド",
        ],
        guarded: &[],
    },
    de: LatinRules {
        phrases: &[
            "bühne",
            "bühnen",
            "bühnenkulisse",
            "bühnenvorhang",
            "treppe",
            "treppen",
            "podest",
            "stehleiter",
            "trittleiter",
            "gartenleiter",
        ],
        word_suffixes: &["bühne", "treppe", "podest"],
        exclude_phrases: &["ausstellpodest", "würfelpodest"],
        exclude_suffixes: &[],
    },
    fr: LatinRules {
        phrases: &[
            "scène",
            "scènes",
            "estrade",
            "estrades",
            "escalier",
            "escaliers",
            "marchepied",
            "escabeau",
        ],
        word_suffixes: &[],
        exclude_phrases: &["dynastie des thorne", "rampe", "dressoir"],
        exclude_suffixes: &[],
    },
};

const SEATING_SPEC: SubTagSpec = SubTagSpec {
    bit: FurnitureSubTags::SEATING,
    en: LatinRules {
        phrases: &[
            "chair",
            "chairs",
            "armchair",
            "armchairs",
            "cosmochair",
            "stool",
            "stools",
            "tomestool",
            "bench",
            "benches",
            "circumferbench",
            "sofa",
            "sofas",
            "mogsofa",
            "couch",
            "couches",
            "settee",
            "settees",
            "divan",
            "divans",
            "bed",
            "beds",
            "futon",
            "futons",
            "cot",
            "cots",
            "cushion",
            "cushions",
            "seat",
            "seats",
            "seater",
            "seating",
            "mogseat",
            "cosmoseat",
            "throne",
            "thrones",
            "lounger",
            "loungers",
            "hammock",
            "hammocks",
        ],
        word_suffixes: &[],
        exclude_phrases: &[
            "forging bench",
            "flower bed",
            "wildflower bed",
            "lavender beds",
            "phasmascape",
            "authentic copy of",
        ],
        exclude_suffixes: &[],
    },
    ko: CjkRules {
        includes: &[
            "의자", "소파", "벤치", "스툴", "침대", "방석", "쿠션", "왕좌", "좌석", "해먹", "걸상",
            "평상",
        ],
        excludes: &["포스터", "라벤더 안식처"],
        guarded: &[],
    },
    ja: CjkRules {
        includes: &[
            "チェア",
            "スツール",
            "ソファ",
            "カウチ",
            "ベッド",
            "寝台",
            "布団",
            "座布団",
            "クッション",
            "玉座",
            "椅子",
            "腰掛け",
            "縁台",
            "床机",
            "コット",
            "ディヴァン",
            "ハンモック",
            "着席",
        ],
        excludes: &[
            "ポスター",
            "ラベンダーベッド",
            "ワークベンチ",
            "スミシングベンチ",
        ],
        guarded: &[("ベンチ", &["ャ"])],
    },
    de: LatinRules {
        phrases: &[
            "stuhl",
            "stühle",
            "hocker",
            "bank",
            "bänke",
            "bett",
            "betten",
            "sofa",
            "sofas",
            "couch",
            "sessel",
            "thron",
            "kissen",
            "diwan",
            "futon",
            "futonmatratze",
            "hängematte",
            "strandliege",
            "klappsitz",
            "sitzmodul",
        ],
        word_suffixes: &[
            "stuhl",
            "hocker",
            "bank",
            "bett",
            "sofa",
            "couch",
            "sessel",
            "thron",
            "kissen",
            "diwan",
            "hängematte",
            "liege",
            "sitz",
        ],
        exclude_phrases: &["plakat", "poster"],
        exclude_suffixes: &["werkbank"],
    },
    fr: LatinRules {
        phrases: &[
            "chaise",
            "chaises",
            "fauteuil",
            "fauteuils",
            "tabouret",
            "tabourets",
            "banc",
            "bancs",
            "banquette",
            "banquettes",
            "canapé",
            "canapés",
            "sofa",
            "sofas",
            "divan",
            "divans",
            "siège",
            "sièges",
            "assise",
            "lit",
            "lits",
            "couchette",
            "couchettes",
            "couche",
            "futon",
            "coussin",
            "coussins",
            "trône",
            "trônes",
            "hamac",
            "hamacs",
            "balancelle",
            "balançoire",
            "station assise",
        ],
        word_suffixes: &[],
        exclude_phrases: &["affiche"],
        exclude_suffixes: &[],
    },
};

const SUB_TAG_SPECS: &[SubTagSpec] = &[
    LOFT_SPEC,
    PARTITION_SPEC,
    LIGHTING_SPEC,
    FAUX_WINDOW_SPEC,
    STAGE_SPEC,
    SEATING_SPEC,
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

fn detect_script_lang(text: &str) -> ExhLang {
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
