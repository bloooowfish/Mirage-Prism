use crate::assets::exd_fast::{ExhLang, decode_sestring_plain, parse_exh};
use crate::catalog::search::{CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, PlacementCategory};
use crate::catalog::{
    select_alias_language, select_default_language, select_default_language_for_locale,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict};
use crate::i18n::{
    UiLanguage, catalog_sort_label, district_label, game_lang_from_win32_lang_id, house_size_label,
    placement_filter_label, resolve_initial_game_language, role_label, shade_group_label,
    special_filter_label,
};

#[test]
fn multi_client_language_merge_and_text_overlay_preserve_primary_fallbacks() {
    use crate::catalog::builder::{
        RawStain, merge_available_languages, overlay_item_names, overlay_stain_names,
    };
    use crate::catalog::item_reader::RawItemRow;
    use std::collections::HashMap;

    let merged = merge_available_languages(
        &[ExhLang::En, ExhLang::Ja, ExhLang::De, ExhLang::Fr],
        &[vec![ExhLang::Ko], vec![ExhLang::En, ExhLang::Chs]],
    );
    assert_eq!(
        merged,
        vec![
            ExhLang::Ja,
            ExhLang::En,
            ExhLang::De,
            ExhLang::Fr,
            ExhLang::Ko,
            ExhLang::Chs,
        ]
    );

    let mut base = HashMap::new();
    base.insert(
        100,
        RawItemRow {
            id: 100,
            name: "Riviera Chair".to_owned(),
            description: "EN desc".to_owned(),
            icon_id: 1234,
            filter_group: 14,
            additional_data: 0,
            ui_category: 65,
            subcategory_sort: 1,
            dye_count: 1,
        },
    );
    base.insert(
        200,
        RawItemRow {
            id: 200,
            name: "Global-Only Item".to_owned(),
            description: "Global desc".to_owned(),
            icon_id: 5678,
            filter_group: 14,
            additional_data: 0,
            ui_category: 65,
            subcategory_sort: 2,
            dye_count: 0,
        },
    );

    let mut localized = HashMap::new();
    localized.insert(
        100,
        RawItemRow {
            id: 100,
            name: "라노시아 의자".to_owned(),
            description: "KO desc".to_owned(),
            icon_id: 9999,
            filter_group: 14,
            additional_data: 0,
            ui_category: 65,
            subcategory_sort: 1,
            dye_count: 1,
        },
    );

    overlay_item_names(&mut base, &localized);
    assert_eq!(base[&100].name, "라노시아 의자");
    assert_eq!(base[&100].description, "KO desc");
    assert_eq!(
        base[&100].icon_id, 1234,
        "structural icon_id must come from primary"
    );
    assert_eq!(
        base[&200].name, "Global-Only Item",
        "missing item keeps primary name"
    );

    let mut stains = vec![
        RawStain {
            id: 1,
            color: 0xFFFFFF,
            shade: 1,
            sub_order: 1,
            item_id: 0,
            name: "Snow White".to_owned(),
            is_metallic: false,
            is_housing_applicable: true,
        },
        RawStain {
            id: 2,
            color: 0x000000,
            shade: 1,
            sub_order: 2,
            item_id: 0,
            name: "Ruby Tide".to_owned(),
            is_metallic: false,
            is_housing_applicable: true,
        },
    ];
    let mut ext_stains = HashMap::new();
    ext_stains.insert(1, "순백색".to_owned());
    overlay_stain_names(&mut stains, &ext_stains);
    assert_eq!(stains[0].name, "순백색");
    assert_eq!(stains[1].name, "Ruby Tide");
}

#[test]
fn language_policy_prioritizes_ko_and_supports_global_four() {
    let global = [ExhLang::Ja, ExhLang::En, ExhLang::De, ExhLang::Fr];
    assert_eq!(
        select_default_language_for_locale(Some(ExhLang::Ko), &global),
        ExhLang::En
    );
    assert_eq!(
        select_alias_language(ExhLang::En, &global),
        Some(ExhLang::Ja)
    );
    assert_eq!(
        select_alias_language(ExhLang::Ja, &global),
        Some(ExhLang::En)
    );
    assert_eq!(
        select_alias_language(ExhLang::De, &global),
        Some(ExhLang::En)
    );
    assert_eq!(
        select_alias_language(ExhLang::Fr, &global),
        Some(ExhLang::En)
    );

    let korean_only = [ExhLang::Ko];
    assert_eq!(select_default_language(&korean_only), ExhLang::Ko);
    assert_eq!(
        select_default_language_for_locale(Some(ExhLang::Ko), &korean_only),
        ExhLang::Ko
    );
    assert_eq!(select_alias_language(ExhLang::Ko, &korean_only), None);

    let korean_and_en = [ExhLang::En, ExhLang::Ko];
    assert_eq!(
        select_default_language_for_locale(Some(ExhLang::Ko), &korean_and_en),
        ExhLang::Ko
    );
    assert_eq!(
        select_default_language_for_locale(Some(ExhLang::En), &korean_and_en),
        ExhLang::En
    );
    assert_eq!(
        select_alias_language(ExhLang::Ko, &korean_and_en),
        Some(ExhLang::En)
    );

    assert_eq!(select_default_language(&[ExhLang::Ja]), ExhLang::Ja);
    assert_eq!(select_alias_language(ExhLang::Ja, &[ExhLang::Ja]), None);
    assert_eq!(select_default_language(&[]), ExhLang::En);

    assert_eq!(ExhLang::Ko.code(), "ko");
    assert_eq!(ExhLang::En.code(), "en");
    assert_eq!(ExhLang::Ja.code(), "ja");
    assert_eq!(ExhLang::De.code(), "de");
    assert_eq!(ExhLang::Fr.code(), "fr");
    assert!(ExhLang::Ko.display_label().contains("KO"));
    assert!(ExhLang::En.display_label().contains("EN"));
}

#[test]
fn ui_and_game_language_win32_lang_id_mapping() {
    let ui_cases = [
        (0x0412, UiLanguage::Ko),
        (0x0411, UiLanguage::Ja),
        (0x0409, UiLanguage::En),
        (0x0809, UiLanguage::En),
        (0x0407, UiLanguage::En),
        (0x040C, UiLanguage::En),
        (0x0C0A, UiLanguage::En),
    ];
    for (lang_id, expected) in ui_cases {
        assert_eq!(UiLanguage::from_win32_lang_id(lang_id), expected);
    }

    assert_eq!(UiLanguage::default(), UiLanguage::En);
    assert_eq!(
        UiLanguage::ALL,
        [UiLanguage::Ko, UiLanguage::En, UiLanguage::Ja]
    );
    let meta = [
        (UiLanguage::Ko, "ko", "한국어", "안갯빛 마을"),
        (UiLanguage::En, "en", "English", "Mist"),
        (UiLanguage::Ja, "ja", "日本語", "ミスト・ヴィレッジ"),
    ];
    for (lang, code, label, expected_mist) in meta {
        assert_eq!(lang.code(), code);
        assert_eq!(lang.display_label(), label);
        assert_eq!(lang.t("district.mist"), expected_mist);
        let json = serde_json::to_string(&lang).expect("serialize UiLanguage");
        let back: UiLanguage = serde_json::from_str(&json).expect("deserialize UiLanguage");
        assert_eq!(back, lang);
    }

    let game_cases = [
        (0x0412, Some(ExhLang::Ko)),
        (0x0411, Some(ExhLang::Ja)),
        (0x0409, Some(ExhLang::En)),
        (0x0809, Some(ExhLang::En)),
        (0x0407, Some(ExhLang::De)),
        (0x040C, Some(ExhLang::Fr)),
        (0x0C0A, None),
        (0x0804, None),
    ];
    for (lang_id, expected) in game_cases {
        assert_eq!(game_lang_from_win32_lang_id(lang_id), expected);
    }
}

#[test]
fn resolve_initial_game_language_matrix() {
    let global = [ExhLang::Ja, ExhLang::En, ExhLang::De, ExhLang::Fr];
    let kr = [ExhLang::Ko];
    let cases = [
        (Some(ExhLang::Ko), global.as_slice(), ExhLang::En),
        (Some(ExhLang::Ko), kr.as_slice(), ExhLang::Ko),
        (Some(ExhLang::Ja), global.as_slice(), ExhLang::Ja),
        (Some(ExhLang::De), global.as_slice(), ExhLang::De),
        (Some(ExhLang::Fr), global.as_slice(), ExhLang::Fr),
        (Some(ExhLang::En), global.as_slice(), ExhLang::En),
        (None, global.as_slice(), ExhLang::En),
        (Some(ExhLang::En), kr.as_slice(), ExhLang::Ko),
        (None, [ExhLang::Ja].as_slice(), ExhLang::Ja),
        (Some(ExhLang::Ko), [].as_slice(), ExhLang::En),
        (None, [].as_slice(), ExhLang::En),
    ];
    for (system_lang, available, expected) in cases {
        assert_eq!(
            resolve_initial_game_language(system_lang, available),
            expected,
            "system_lang={system_lang:?}, available={available:?}"
        );
        assert_eq!(
            select_default_language_for_locale(system_lang, available),
            expected,
            "delegate system_lang={system_lang:?}, available={available:?}"
        );
    }
}

#[test]
fn i18n_shared_lookup_labels_cover_all_languages_and_variants() {
    let placements = [
        None,
        Some(PlacementCategory::Floor),
        Some(PlacementCategory::Table),
        Some(PlacementCategory::Tabletop),
        Some(PlacementCategory::WallMounted),
        Some(PlacementCategory::Rug),
        Some(PlacementCategory::OutdoorFurnishing),
    ];
    let specials = [
        None,
        Some(SpecialFilter::AnySpecial),
        Some(SpecialFilter::InteractiveSwitch),
        Some(SpecialFilter::Aquarium),
        Some(SpecialFilter::MaterialSlot),
        Some(SpecialFilter::Vase),
        Some(SpecialFilter::PictureFrame),
        Some(SpecialFilter::BlankPartition),
        Some(SpecialFilter::AnglersCanvas),
        Some(SpecialFilter::Food),
        Some(SpecialFilter::NpcPermit),
        Some(SpecialFilter::Orchestrion),
    ];
    let districts = [
        HousingDistrict::Mist,
        HousingDistrict::LavenderBeds,
        HousingDistrict::Goblet,
        HousingDistrict::Shirogane,
        HousingDistrict::Empyreum,
    ];
    let sorts = [
        CatalogSort::PatchNewest,
        CatalogSort::GameDefault,
        CatalogSort::PatchOldest,
    ];

    for lang in UiLanguage::ALL {
        for role in CatalogRole::ALL {
            assert!(!role_label(lang, role).is_empty());
        }
        for sort in sorts {
            assert!(!catalog_sort_label(lang, sort).is_empty());
        }
        for cat in placements {
            assert!(!placement_filter_label(lang, cat).is_empty());
        }
        for filter in specials {
            assert!(!special_filter_label(lang, filter).is_empty());
        }
        for district in districts {
            assert!(!district_label(lang, district).is_empty());
        }
        for size in HouseSize::ALL {
            assert!(!house_size_label(lang, size).is_empty());
        }
        assert_eq!(
            house_size_label(lang, HouseSize::FcRoom),
            house_size_label(lang, HouseSize::Apartment)
        );
        for shade in [2u8, 4, 5, 6, 7, 8, 9, 10, 99] {
            assert!(!shade_group_label(lang, shade).is_empty());
        }
    }

    assert_eq!(
        district_label(UiLanguage::Ko, HousingDistrict::Mist),
        "안갯빛 마을"
    );
    assert_eq!(
        district_label(UiLanguage::En, HousingDistrict::Mist),
        "Mist"
    );
    assert_eq!(
        district_label(UiLanguage::Ja, HousingDistrict::Mist),
        "ミスト・ヴィレッジ"
    );
    assert_eq!(
        house_size_label(UiLanguage::Ko, HouseSize::Large),
        "대형 (L)"
    );
    assert_eq!(
        house_size_label(UiLanguage::En, HouseSize::Large),
        "Large (L)"
    );
    assert_eq!(
        house_size_label(UiLanguage::Ja, HouseSize::Large),
        "Lサイズ"
    );
    assert_eq!(shade_group_label(UiLanguage::Ko, 10), "특수 · 메탈릭");
    assert_eq!(shade_group_label(UiLanguage::En, 10), "Special / Metallic");
    assert_eq!(shade_group_label(UiLanguage::Ja, 10), "特殊・メタリック");
}

#[test]
fn exh_parser_reads_two_byte_le_language_table_including_korean() {
    let mut bytes = vec![0u8; 0x20 + 4 + 8 + 14];
    bytes[0..4].copy_from_slice(b"EXHF");
    bytes[0x06..0x08].copy_from_slice(&4u16.to_be_bytes());
    bytes[0x08..0x0A].copy_from_slice(&1u16.to_be_bytes());
    bytes[0x0A..0x0C].copy_from_slice(&1u16.to_be_bytes());
    bytes[0x0C..0x0E].copy_from_slice(&7u16.to_be_bytes());
    bytes[0x11] = 1;
    bytes[0x20..0x24].copy_from_slice(&[0x00, 0x03, 0x00, 0x00]);
    bytes[0x24..0x28].copy_from_slice(&0u32.to_be_bytes());
    bytes[0x28..0x2C].copy_from_slice(&500u32.to_be_bytes());
    let mut off = 0x2C;
    for code in [1u16, 2, 3, 4, 5, 7, 8] {
        bytes[off..off + 2].copy_from_slice(&code.to_le_bytes());
        off += 2;
    }

    let exh = parse_exh(&bytes).expect("parse synthetic EXH");
    assert_eq!(exh.row_size, 4);
    assert_eq!(exh.pages.len(), 1);
    assert_eq!(exh.pages[0].row_count, 500);
    assert_eq!(
        exh.languages,
        vec![
            ExhLang::Ja,
            ExhLang::En,
            ExhLang::De,
            ExhLang::Fr,
            ExhLang::Chs,
            ExhLang::Ko,
            ExhLang::Tc,
        ]
    );

    let sestring = b"White\x02\x10\x01\x03Partition\x02\x1F\x01\x03Test";
    assert_eq!(decode_sestring_plain(sestring), "White Partition-Test");
}
