use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::scene::ids::{HouseSize, HousingDistrict};

/// Supported Mirage Prism interface (UI) languages, kept independent from the FFXIV
/// game-data catalog language (`ExhLang`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    Ko,
    #[default]
    En,
    Ja,
}

impl UiLanguage {
    pub const ALL: [Self; 3] = [Self::Ko, Self::En, Self::Ja];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Ko => "ko",
            Self::En => "en",
            Self::Ja => "ja",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Ko => "한국어",
            Self::En => "English",
            Self::Ja => "日本語",
        }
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

    #[inline]
    pub const fn pick(self, ko: &'static str, en: &'static str, ja: &'static str) -> &'static str {
        match self {
            Self::Ko => ko,
            Self::En => en,
            Self::Ja => ja,
        }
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

pub const fn role_label(lang: UiLanguage, role: CatalogRole) -> &'static str {
    match role {
        CatalogRole::Structure => lang.pick("건축·구조", "Structure", "建築・構造"),
        CatalogRole::WindowsDrapes => lang.pick("창문·채광", "Windows & Drapes", "窓・採光"),
        CatalogRole::Lighting => lang.pick("조명·광원", "Lighting", "照明・光源"),
        CatalogRole::SeatingBeds => lang.pick("좌석·침구", "Seating & Beds", "椅子・寝具"),
        CatalogRole::TablesStorage => {
            lang.pick("테이블·수납", "Tables & Storage", "テーブル・収納")
        }
        CatalogRole::NatureGreenery => lang.pick("식물·자연", "Nature & Plants", "植物・自然"),
        CatalogRole::WallFabric => {
            lang.pick("벽장식·패브릭", "Wall & Fabric", "壁装飾・ファブリック")
        }
        CatalogRole::FoodProps => lang.pick("음식·소품", "Food & Props", "料理・小物"),
        CatalogRole::FunctionalNpc => lang.pick("기능·NPC", "Functional & NPC", "機能・NPC"),
        CatalogRole::YardStructure => lang.pick("건축·구조", "Structures & Paths", "建築・構造"),
        CatalogRole::YardFlora => lang.pick("수목·화초", "Trees & Plants", "樹木・花草"),
        CatalogRole::YardWaterStone => lang.pick("수경·정원석", "Water & Stone", "水景・庭石"),
        CatalogRole::YardLighting => lang.pick("조명·화기", "Lights & Fire", "照明・火気"),
        CatalogRole::YardSeatingDining => {
            lang.pick("휴식·야외가구", "Seating & Patio", "休憩・庭家具")
        }
        CatalogRole::YardDecor => lang.pick("조형·장식", "Statues & Decor", "造形・装飾"),
        CatalogRole::YardUtility => lang.pick("기능·시설", "Utility & Facilities", "機能・施設"),
    }
}

pub const fn catalog_sort_label(lang: UiLanguage, sort: CatalogSort) -> &'static str {
    match sort {
        CatalogSort::PatchNewest => lang.pick("최신 패치순", "Newest Patch", "新着パッチ順"),
        CatalogSort::GameDefault => lang.pick("게임순", "Game Default", "ゲーム順"),
        CatalogSort::PatchOldest => lang.pick("오래된순", "Oldest First", "古い順"),
    }
}

pub const fn placement_filter_label(
    lang: UiLanguage,
    cat: Option<PlacementCategory>,
) -> &'static str {
    match cat {
        None => lang.pick("배치: 전체", "Placement: All", "配置: すべて"),
        Some(PlacementCategory::Floor) => lang.pick("바닥", "Floor", "床置き"),
        Some(PlacementCategory::Table) => lang.pick("탁자", "Table", "台座"),
        Some(PlacementCategory::Tabletop) => lang.pick("탁상", "Tabletop", "卓上"),
        Some(PlacementCategory::WallMounted) => lang.pick("벽걸이", "Wall-mounted", "壁掛"),
        Some(PlacementCategory::Rug) => lang.pick("러그", "Rug", "敷物"),
        Some(PlacementCategory::OutdoorFurnishing) => lang.pick("정원구", "Outdoor", "庭具"),
    }
}

pub const fn special_filter_label(lang: UiLanguage, filter: Option<SpecialFilter>) -> &'static str {
    match filter {
        None => lang.pick("특수: 전체", "Special: All", "特殊: すべて"),
        Some(SpecialFilter::AnySpecial) => lang.pick("모든 특수", "Any Special", "特殊機能あり"),
        Some(SpecialFilter::InteractiveSwitch) => {
            lang.pick("스위치/조명", "Switch / Light", "スイッチ・照明")
        }
        Some(SpecialFilter::Aquarium) => lang.pick("수족관", "Aquarium", "アクアリウム"),
        Some(SpecialFilter::MaterialSlot) => lang.pick("재질 슬롯", "Display Slot", "装飾スロット"),
        Some(SpecialFilter::Vase) => lang.pick("화병", "Vase", "花瓶"),
        Some(SpecialFilter::PictureFrame) => lang.pick("액자", "Picture Frame", "額縁"),
        Some(SpecialFilter::BlankPartition) => {
            lang.pick("빈 칸막이", "Blank Partition", "壁紙パーティション")
        }
        Some(SpecialFilter::AnglersCanvas) => lang.pick("어탁 액자", "Angler's Canvas", "魚拓額縁"),
        Some(SpecialFilter::Food) => lang.pick("음식", "Food", "料理"),
        Some(SpecialFilter::NpcPermit) => lang.pick("NPC 고용 증서", "NPC Permit", "NPC雇用証書"),
        Some(SpecialFilter::Orchestrion) => {
            lang.pick("오케스트리온", "Orchestrion", "オーケストリオン")
        }
    }
}

pub const fn district_label(lang: UiLanguage, district: HousingDistrict) -> &'static str {
    match district {
        HousingDistrict::Mist => lang.pick("안개빛 마을", "Mist", "ミスト・ヴィレッジ"),
        HousingDistrict::LavenderBeds => {
            lang.pick("라벤더 안식처", "The Lavender Beds", "ラベンダーベッド")
        }
        HousingDistrict::Goblet => lang.pick("하늘잔 마루", "The Goblet", "ゴブレットビュート"),
        HousingDistrict::Shirogane => lang.pick("시로가네", "Shirogane", "シロガネ"),
        HousingDistrict::Empyreum => lang.pick("엠피레움", "Empyreum", "エンピレアム"),
    }
}

pub const fn house_size_label(lang: UiLanguage, size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => lang.pick("소형 (S)", "Small (S)", "Sサイズ"),
        HouseSize::Medium => lang.pick("중형 (M)", "Medium (M)", "Mサイズ"),
        HouseSize::Large => lang.pick("대형 (L)", "Large (L)", "Lサイズ"),
        HouseSize::Apartment => lang.pick("아파트 (Apt)", "Apartment", "アパルトメント"),
        HouseSize::FcRoom => lang.pick("개인실 (FC)", "FC Private Room", "FC個室"),
    }
}

pub const fn shade_group_label(lang: UiLanguage, shade: u8) -> &'static str {
    match shade {
        2 => lang.pick("백 · 회 · 흑", "White / Gray / Black", "白・灰・黒"),
        4 => lang.pick("빨강", "Red", "赤系"),
        5 => lang.pick("갈색", "Brown", "茶系"),
        6 => lang.pick("노랑", "Yellow", "黄系"),
        7 => lang.pick("초록", "Green", "緑系"),
        8 => lang.pick("파랑", "Blue", "青系"),
        9 => lang.pick("보라", "Purple", "紫系"),
        10 => lang.pick("특수 · 메탈릭", "Special / Metallic", "特殊・メタリック"),
        _ => lang.pick("기타", "Other", "その他"),
    }
}

const HISTORY_LABELS: &[(&str, &str, &str)] = &[
    ("Place furniture", "가구 배치", "家具を配置"),
    ("Delete furniture", "가구 삭제", "家具を削除"),
    ("Paste furniture", "가구 붙여넣기", "家具を貼り付け"),
    (
        "Place custom design",
        "조합 가구 배치",
        "カスタムデザインを配置",
    ),
    ("Move furniture", "가구 이동", "家具を移動"),
    ("Rotate furniture", "가구 회전", "家具を回転"),
    ("Align furniture", "가구 정렬", "家具を整列"),
    ("Distribute furniture", "가구 균등 분배", "家具を均等配置"),
    ("Mirror furniture", "가구 대칭", "家具を反転"),
    ("Dye furniture", "가구 염색", "家具を染色"),
    ("Group furniture", "가구 그룹화", "家具をグループ化"),
    ("Ungroup furniture", "가구 그룹 해제", "家具のグループ解除"),
    ("Update item state", "가구 상태 변경", "家具の状態を変更"),
    ("Change interior fixtures", "실내 내장재 변경", "内装を変更"),
    ("Change exterior fixtures", "실외 외장재 변경", "外装を変更"),
    (
        "Change exterior entrance",
        "마당 입구 위치 변경",
        "庭の入り口位置を変更",
    ),
    (
        "Change exterior surroundings",
        "주변 환경 변경",
        "周辺環境を変更",
    ),
    (
        "Change house size and reset layout",
        "하우징 크기 변경 및 초기화",
        "ハウスサイズ変更と初期化",
    ),
    (
        "Change house layout",
        "하우징 구조 변경",
        "ハウス構造を変更",
    ),
    ("Adjust atmosphere", "분위기·조명 조정", "環境・照明を調整"),
    ("Toggle visibility", "표시/숨김 전환", "表示/非表示を切替"),
    ("Hide items", "가구 숨기기", "家具を非表示"),
    ("Show items", "가구 보이기", "家具を表示"),
    ("Toggle lock", "잠금 전환", "固定を切替"),
    ("Lock items", "가구 잠금", "家具を固定"),
    ("Unlock items", "가구 잠금 해제", "家具の固定を解除"),
    ("Unhide all", "숨긴 가구 모두 표시", "非表示をすべて表示"),
    ("Disable VFX", "VFX 이펙트 끄기", "VFXエフェクトをオフ"),
    ("Enable VFX", "VFX 이펙트 켜기", "VFXエフェクトをオン"),
    ("Ungroup", "그룹 해제", "グループ解除"),
    (
        "Toggle group visibility",
        "그룹 표시/숨김 전환",
        "グループ表示/非表示を切替",
    ),
    ("Toggle group lock", "그룹 잠금 전환", "グループ固定を切替"),
    ("Set transform", "위치·회전 설정", "位置・回転を設定"),
    ("Drop to floor", "바닥으로 내리기", "床に接地"),
    ("Auto-attach to wall", "벽면 자동 부착", "壁面へ自動吸着"),
    ("Transform furniture", "가구 변형", "家具を変形"),
    ("Transform selection", "선택 항목 변형", "選択項目を変形"),
];

/// Localizes canonical English `UndoHistory` command labels for UI tooltips while keeping
/// the underlying transaction labels unchanged. Falls back to `label` for unknown strings.
pub fn localize_history_label<'a>(lang: UiLanguage, label: &'a str) -> Cow<'a, str> {
    if lang == UiLanguage::En {
        return Cow::Borrowed(label);
    }
    if let Some(&(en, ko, ja)) = HISTORY_LABELS.iter().find(|&&(en, _, _)| en == label) {
        return Cow::Borrowed(lang.pick(ko, en, ja));
    }
    Cow::Borrowed(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localize_history_label_covers_all_canonical_labels_in_all_languages() {
        for &(canonical, expected_ko, expected_ja) in HISTORY_LABELS {
            assert_eq!(localize_history_label(UiLanguage::En, canonical), canonical);
            let ko = localize_history_label(UiLanguage::Ko, canonical);
            assert_eq!(ko, expected_ko);
            assert!(!ko.is_empty());
            let ja = localize_history_label(UiLanguage::Ja, canonical);
            assert_eq!(ja, expected_ja);
            assert!(!ja.is_empty());
        }
    }

    #[test]
    fn localize_history_label_preserves_unknown_labels() {
        let custom = "Custom test command";
        for lang in UiLanguage::ALL {
            assert_eq!(localize_history_label(lang, custom), custom);
        }
    }
}
