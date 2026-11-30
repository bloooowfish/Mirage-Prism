use crate::assets::exd_fast::{ExhLang, decode_sestring_plain, parse_exh};
use crate::assets::tex::{
    DecodedRgba8, RawTex, decode_tex_mip0_premul_rgba8, downscale_box_premul,
};
use crate::catalog::search::{
    CatalogQuery, CatalogSort, SpecialFilter, contains_hangul_jamo, extract_hangul_chosung,
    fold_text, infer_furniture_sub_tags, infer_furniture_sub_tags_for_langs, search_furniture,
    slice_vase_range, sort_stains,
};
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{
    CatalogRole, DistrictDefaultPreset, FurnitureEntry, FurnitureSubTags, MaterialChoiceEntry,
    PlacementCategory, SpecialBehavior, StainEntry,
};
use crate::catalog::{
    CatalogLoadState, CatalogLoader, select_alias_language, select_default_language,
    select_default_language_for_locale,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
use crate::i18n::{
    UiLanguage, catalog_sort_label, district_label, game_lang_from_win32_lang_id, house_size_label,
    placement_filter_label, resolve_initial_game_language, role_label, shade_group_label,
    special_filter_label,
};
use crate::ui::icon_loader::{icon_hr1_path, icon_sd_path};

struct FurnitureSpec<'a> {
    catalog_id: u16,
    item_id: u32,
    name: &'a str,
    alias: &'a str,
    category: PlacementCategory,
    special: SpecialBehavior,
    dye_count: u8,
    sort_key: u16,
}

#[path = "makeplace_import.rs"]
mod makeplace_import;

fn make_furniture(spec: FurnitureSpec<'_>) -> FurnitureEntry {
    let domain = spec.category.scope();
    let role_mask = classify_furniture_roles(&RoleClassifyInput {
        domain,
        catalog_id: spec.catalog_id,
        category: spec.category,
        special: spec.special,
        has_sgb_light: false,
        has_lightshaft: false,
        name: spec.name,
        name_lang: ExhLang::None,
        alias_name: spec.alias,
        alias_lang: (!spec.alias.is_empty()).then_some(ExhLang::None),
    });
    FurnitureEntry {
        domain,
        catalog_id: spec.catalog_id,
        item_id: spec.item_id,
        model_key: spec.catalog_id,
        category: spec.category,
        sub_tags: infer_furniture_sub_tags(spec.name, spec.alias, spec.special),
        role_mask,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: spec.special,
        pile_limit_id: 0,
        dye_count: spec.dye_count,
        destroy_on_removal: matches!(spec.special, SpecialBehavior::Food),
        allow_storeroom: !matches!(spec.special, SpecialBehavior::NpcPermit { .. }),
        icon_id: 50_000 + u32::from(spec.catalog_id),
        sort_key: spec.sort_key,
        name: spec.name.to_owned(),
        description: format!("Description for {}", spec.name),
        alias_name: spec.alias.to_owned(),
        name_folded: fold_text(spec.name),
        alias_folded: fold_text(spec.alias),
        chosung: extract_hangul_chosung(spec.name),
    }
}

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

fn synthetic_tex(format_raw: u32, width: u16, height: u16, payload: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; 80 + payload.len()];
    buf[0..4].copy_from_slice(&0x0020_0000u32.to_le_bytes()); // TEXTURE_TYPE2_D
    buf[4..8].copy_from_slice(&format_raw.to_le_bytes());
    buf[8..10].copy_from_slice(&width.to_le_bytes());
    buf[10..12].copy_from_slice(&height.to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14] = 1;
    buf[15] = 1;
    buf[28..32].copy_from_slice(&80u32.to_le_bytes());
    buf[80..].copy_from_slice(payload);
    buf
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
        (UiLanguage::Ko, "ko", "한국어", "안개빛 마을"),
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
        for shade in [2u8, 4, 5, 6, 7, 8, 9, 10, 99] {
            assert!(!shade_group_label(lang, shade).is_empty());
        }
    }

    assert_eq!(
        district_label(UiLanguage::Ko, HousingDistrict::Mist),
        "안개빛 마을"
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

#[test]
fn hangul_chosung_and_text_folding_handle_korean_and_ascii() {
    assert_eq!(fold_text("  White   Partition\t"), "white partition");
    assert_eq!(fold_text("ＡＢＣ’s  Loft"), "abc's loft");
    assert_eq!(extract_hangul_chosung("화이트 파티션"), "ㅎㅇㅌ ㅍㅌㅅ");
    assert_eq!(extract_hangul_chosung("Tier 4 수족관"), "tier 4 ㅅㅈㄱ");
    assert_eq!(extract_hangul_chosung("ㅍㅌㅅ"), "ㅍㅌㅅ");
    assert!(contains_hangul_jamo("ㅍㅌㅅ"));
    assert!(contains_hangul_jamo("화이트 ㅍㅌㅅ"));
    assert!(!contains_hangul_jamo("화이트 파티션"));
    assert!(!contains_hangul_jamo("white partition"));
}

#[test]
fn search_furniture_multi_token_chosung_and_deterministic_ranking() {
    let entries = vec![
        make_furniture(FurnitureSpec {
            catalog_id: 10,
            item_id: 1010,
            name: "화이트 파티션",
            alias: "White Partition",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 20,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 11,
            item_id: 1011,
            name: "Partition Wall",
            alias: "파티션 벽",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 50,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 12,
            item_id: 1012,
            name: "White Partition",
            alias: "ホワイトパーティション",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 10,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 13,
            item_id: 1013,
            name: "Subpartition Frame",
            alias: "Frame",
            category: PlacementCategory::WallMounted,
            special: SpecialBehavior::MaterialSlot { vase_kind: 2 },
            dye_count: 0,
            sort_key: 5,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 14,
            item_id: 1014,
            name: "Marble Arch",
            alias: "White Partition Arch",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 1,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 15,
            item_id: 1015,
            name: "White Rectangular Partition",
            alias: "ホワイトパーティション",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 5,
        }),
    ];

    let q_cho = CatalogQuery {
        text: "ㅍㅌㅅ".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_cho), vec![0]);

    let q_cho_compact = CatalogQuery {
        text: "ㅎㅇㅌㅍㅌㅅ".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_cho_compact), vec![0]);

    let q_ko = CatalogQuery {
        text: "화이트 파티션".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_ko), vec![0]);

    // Prefix > word boundary > substring > alias, tie-break sort_key then catalog_id
    let q_rank = CatalogQuery {
        text: "partition".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_rank), vec![1, 5, 2, 3, 4, 0]);

    let q_multi = CatalogQuery {
        text: "white partition".to_owned(),
        ..CatalogQuery::default()
    };
    let multi = search_furniture(&entries, &q_multi);
    assert_eq!(multi[0], 2);
    assert_eq!(multi[1], 5);
    assert_eq!(multi.len(), 4);

    let q_cat = CatalogQuery {
        text: "13".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_cat), vec![3]);

    let q_item = CatalogQuery {
        text: "1014".to_owned(),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_item), vec![4]);
}

#[test]
fn hangul_search_canonicalizes_all_modern_initials_after_syllable_composition() {
    let leading = "ᄀᄁᄂᄃᄄᄅᄆᄇᄈᄉᄊᄋᄌᄍᄎᄏᄐᄑᄒ";
    let compatible = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
    assert_eq!(fold_text(leading), compatible);
    assert_eq!(extract_hangul_chosung(leading), compatible);
    assert_eq!(fold_text("깎 파티션 A-42"), "깎 파티션 a-42");
    assert_eq!(extract_hangul_chosung("깎 파티션"), "ㄲ ㅍㅌㅅ");
}

#[test]
fn hangul_search_catalog_and_ui_agree_across_nfc_nfd_and_initials() {
    use crate::ui::editor::matches_folded_query;

    for (name, alias) in [("파티션 A42", "벽"), ("파티션 A42", "벽")] {
        let entry = make_furniture(FurnitureSpec {
            catalog_id: 10,
            item_id: 1010,
            name,
            alias,
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 0,
            sort_key: 0,
        });
        for text in [
            "파티션",
            "파티션",
            "ㅍㅌㅅ",
            "ᄑᄐᄉ",
            "ᄑᄐᄉ A42",
            "벽",
            "벽",
            "1010",
        ] {
            let query = CatalogQuery {
                text: text.to_owned(),
                ..Default::default()
            };
            assert_eq!(
                search_furniture(std::slice::from_ref(&entry), &query),
                [0],
                "{name} / {text}"
            );
            assert!(
                matches_folded_query(
                    &entry.name_folded,
                    &entry.alias_folded,
                    &entry.chosung,
                    "1010",
                    &fold_text(text)
                ),
                "{name} / {text}"
            );
        }
    }
}

#[test]
fn hangul_search_exact_lookups_keep_whole_names_and_aliases() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{FixtureEntry, FixtureSlotKind};

    let entry = make_furniture(FurnitureSpec {
        catalog_id: 18,
        item_id: 21,
        name: "파티션",
        alias: "벽",
        category: PlacementCategory::Floor,
        special: SpecialBehavior::None,
        dye_count: 0,
        sort_key: 0,
    });
    let fixture = FixtureEntry {
        domain: entry.domain,
        kind: FixtureSlotKind::InteriorWall,
        fixture_id: 74,
        item_id: 37,
        plot_size: None,
        united_part_ids: None,
        dye_count: 0,
        icon_id: 0,
        name: entry.name.clone(),
        alias_name: entry.alias_name.clone(),
        name_folded: entry.name_folded.clone(),
        alias_folded: entry.alias_folded.clone(),
        chosung: entry.chosung.clone(),
    };
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(vec![entry], vec![]);
    catalog.fixtures.push(fixture);
    for (name, found) in [
        ("파티션", true),
        ("벽", true),
        ("ㅍㅌㅅ", false),
        ("파티", false),
    ] {
        assert_eq!(
            catalog
                .furniture_by_name(ZoneScope::Interior, name)
                .is_some(),
            found
        );
        assert_eq!(
            catalog
                .fixture_by_name(FixtureSlotKind::InteriorWall, name)
                .is_some(),
            found
        );
    }
}

#[test]
fn facet_filters_and_bilingual_sub_tagger() {
    assert_eq!(
        PlacementCategory::from_housing_item_category(12),
        Some(PlacementCategory::Floor)
    );
    assert_eq!(
        PlacementCategory::from_housing_item_category(13),
        Some(PlacementCategory::Table)
    );
    assert_eq!(
        PlacementCategory::from_housing_item_category(14),
        Some(PlacementCategory::Tabletop)
    );
    assert_eq!(
        PlacementCategory::from_housing_item_category(15),
        Some(PlacementCategory::WallMounted)
    );
    assert_eq!(
        PlacementCategory::from_housing_item_category(16),
        Some(PlacementCategory::Rug)
    );
    assert_eq!(
        PlacementCategory::from_housing_item_category(17),
        Some(PlacementCategory::OutdoorFurnishing)
    );
    assert_eq!(PlacementCategory::from_housing_item_category(99), None);

    let entries = vec![
        make_furniture(FurnitureSpec {
            catalog_id: 1,
            item_id: 101,
            name: "Wooden Loft",
            alias: "ウッドロフト",
            category: PlacementCategory::WallMounted,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 1,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 2,
            item_id: 102,
            name: "Imitation Stained Crystal Window",
            alias: "모조 창문",
            category: PlacementCategory::WallMounted,
            special: SpecialBehavior::None,
            dye_count: 0,
            sort_key: 2,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 3,
            item_id: 103,
            name: "Indirect Stand Lighting",
            alias: "간접 조명",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::InteractiveSwitch,
            dye_count: 1,
            sort_key: 3,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 4,
            item_id: 104,
            name: "Wooden Steps Stage",
            alias: "계단 무대",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 4,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 5,
            item_id: 105,
            name: "Riviera Armchair",
            alias: "의자",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 5,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 6,
            item_id: 106,
            name: "Junkmonger Permit",
            alias: "",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::NpcPermit { npc_list_id: 10 },
            dye_count: 0,
            sort_key: 6,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 7,
            item_id: 107,
            name: "Blank Riviera Partition",
            alias: "",
            category: PlacementCategory::Floor,
            special: SpecialBehavior::MaterialSlot { vase_kind: 3 },
            dye_count: 0,
            sort_key: 7,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 8,
            item_id: 108,
            name: "Garden Patch",
            alias: "",
            category: PlacementCategory::OutdoorFurnishing,
            special: SpecialBehavior::GardenPatch,
            dye_count: 0,
            sort_key: 8,
        }),
    ];

    assert_ne!(entries[0].sub_tags & FurnitureSubTags::LOFT, 0);
    assert_ne!(entries[1].sub_tags & FurnitureSubTags::FAUX_WINDOW, 0);
    assert_ne!(entries[2].sub_tags & FurnitureSubTags::LIGHTING, 0);
    assert_ne!(entries[3].sub_tags & FurnitureSubTags::STAGE, 0);
    assert_ne!(entries[4].sub_tags & FurnitureSubTags::SEATING, 0);
    assert_ne!(entries[6].sub_tags & FurnitureSubTags::PARTITION, 0);
    assert!(!entries[5].allow_storeroom);
    assert!(!entries[0].destroy_on_removal);
    assert_eq!(
        entries[0].sgb_path(),
        "bgcommon/hou/indoor/general/0001/asset/fun_b0_m0001.sgb"
    );
    assert_eq!(
        entries[7].sgb_path(),
        "bgcommon/hou/outdoor/general/0008/asset/gar_b0_m0008.sgb"
    );

    let q_ext = CatalogQuery {
        domain: Some(ZoneScope::Exterior),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_ext), vec![7]);

    let q_dye = CatalogQuery {
        domain: Some(ZoneScope::Interior),
        dyeable_only: true,
        hide_npc_permits: true,
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_dye), vec![4, 3, 2, 0]);

    let q_wall_window = CatalogQuery {
        category: Some(PlacementCategory::WallMounted),
        sub_tags_mask: FurnitureSubTags::FAUX_WINDOW,
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_wall_window), vec![1]);

    let q_blank = CatalogQuery {
        special: Some(SpecialFilter::BlankPartition),
        ..CatalogQuery::default()
    };
    assert_eq!(search_furniture(&entries, &q_blank), vec![6]);
}

#[test]
fn special_filter_covers_all_special_behavior_variants() {
    assert!(!SpecialFilter::AnySpecial.matches(SpecialBehavior::None));
    assert!(SpecialFilter::InteractiveSwitch.matches(SpecialBehavior::InteractiveSwitch));
    assert!(SpecialFilter::Aquarium.matches(SpecialBehavior::Aquarium { tier: 2 }));
    assert!(SpecialFilter::MaterialSlot.matches(SpecialBehavior::MaterialSlot { vase_kind: 1 }));
    assert!(SpecialFilter::Vase.matches(SpecialBehavior::MaterialSlot { vase_kind: 1 }));
    assert!(SpecialFilter::PictureFrame.matches(SpecialBehavior::MaterialSlot { vase_kind: 2 }));
    assert!(SpecialFilter::BlankPartition.matches(SpecialBehavior::MaterialSlot { vase_kind: 3 }));
    assert!(SpecialFilter::AnglersCanvas.matches(SpecialBehavior::MaterialSlot { vase_kind: 5 }));
    assert!(SpecialFilter::Food.matches(SpecialBehavior::Food));
    assert!(SpecialFilter::NpcPermit.matches(SpecialBehavior::NpcPermit { npc_list_id: 1 }));
    assert!(SpecialFilter::Orchestrion.matches(SpecialBehavior::Orchestrion));

    for variant in [
        SpecialBehavior::CraftingFacility { class_param: 1 },
        SpecialBehavior::AetherialWheel { grade: 3 },
        SpecialBehavior::TripleTriad,
        SpecialBehavior::Flowerpot,
        SpecialBehavior::MessageBook,
        SpecialBehavior::Mannequin,
        SpecialBehavior::GardenPatch,
        SpecialBehavior::ChocoboStable,
        SpecialBehavior::StrikingDummy {
            training_doll_id: 1,
        },
    ] {
        assert!(SpecialFilter::AnySpecial.matches(variant));
    }
}

#[test]
fn stain_sorting_vase_slicing_and_preset_conversion() {
    let mk_stain = |id: u8, shade: u8, sub_order: u8, name: &str| StainEntry {
        id,
        shade,
        sub_order,
        item_id: u32::from(id) + 5700,
        srgb: [255, 255, 255],
        linear_rgb: [1.0, 1.0, 1.0],
        is_metallic: false,
        is_housing_applicable: true,
        name: name.to_owned(),
        alias_name: String::new(),
        name_folded: fold_text(name),
        alias_folded: String::new(),
        chosung: extract_hangul_chosung(name),
    };

    let mut stains = vec![
        mk_stain(31, 4, 2, "Dalamud Red"),
        mk_stain(1, 2, 1, "Snow White"),
        mk_stain(0, 0, 0, "No Color"),
        mk_stain(30, 4, 1, "Rose Pink"),
    ];
    sort_stains(&mut stains);
    let order: Vec<u8> = stains.iter().map(|s| s.id).collect();
    assert_eq!(order, vec![0, 1, 30, 31]);
    assert_eq!(stains[0].name_folded, "no color");
    assert_eq!(stains[1].chosung, "snow white");

    let mk_choice = |row_id: u16| MaterialChoiceEntry {
        vase_flower_row_id: row_id,
        sub_id: row_id,
        flower_kind: 1,
        color_idx: 0,
        item_id: u32::from(row_id) + 10_000,
        icon_id: 25_999,
        preview_picture_icon_id: (1000..2000).contains(&row_id).then_some(81_001),
        name: format!("Choice {row_id}"),
        alias_name: String::new(),
        name_folded: format!("choice {row_id}"),
        alias_folded: String::new(),
        chosung: format!("choice {row_id}"),
    };
    let choices = vec![
        mk_choice(1),
        mk_choice(244),
        mk_choice(1001),
        mk_choice(1365),
        mk_choice(2001),
    ];
    assert_eq!(slice_vase_range(&choices, 0, 244).len(), 2);
    assert_eq!(slice_vase_range(&choices, 1, 244).len(), 2);
    assert_eq!(slice_vase_range(&choices, 1001, 1365).len(), 2);
    assert_eq!(slice_vase_range(&choices, 2001, 2067).len(), 1);
    assert!(slice_vase_range(&choices, 3001, 3616).is_empty());
    assert!(slice_vase_range(&choices, 0, 0).is_empty());
    assert!(slice_vase_range(&choices, 500, 100).is_empty());

    let preset = DistrictDefaultPreset {
        preset_id: 262_195,
        place_name_id: 22,
        housing_size: 2,
        exterior_items: [1, 2, 3, 4],
        interior_items: [44_870, 44_871, 44_872, 0, 0, 0, 0, 0, 0, 0],
        exterior_fixtures: [10, 20, 2564, 516],
        interior_fixtures: [
            66_111, 65_591, 65_848, 66_111, 65_591, 65_848, 66_111, 65_591, 65_848, 65_848,
        ],
    };
    assert_eq!(preset.exterior_items[0], 1);
    let stored = preset.to_stored_interior(16);
    assert_eq!(stored.renovation_row_id, 16);
    assert_eq!(stored.window_style, 2564);
    assert_eq!(stored.door_style, 516);
    assert_eq!(stored.ground_walls, 66_111);
    assert_eq!(stored.grand_chandelier, 65_848);

    let mut loader = CatalogLoader::default();
    assert!(matches!(loader.poll(), CatalogLoadState::Idle));
}

#[test]
fn raw_tex_premul_decode_and_box_downscale() {
    assert_eq!(icon_hr1_path(52_431), "ui/icon/052000/052431_hr1.tex");
    assert_eq!(icon_sd_path(52_431), "ui/icon/052000/052431.tex");

    // Synthetic 2x2 BGRA8 (0x1450)
    let bgra_payload: [u8; 16] = [
        200, 100, 50, 128, // premul -> [25, 50, 100, 128]
        255, 128, 64, 0, // premul -> [0, 0, 0, 0]
        10, 20, 30, 255, // premul -> [30, 20, 10, 255]
        0, 255, 0, 255, // premul -> [0, 255, 0, 255]
    ];
    let bgra_bytes = synthetic_tex(0x1450, 2, 2, &bgra_payload);
    let parsed = RawTex::parse(&bgra_bytes).expect("parse synthetic BGRA8");
    assert_eq!((parsed.width, parsed.height, parsed.mip_levels), (2, 2, 1));
    let decoded = decode_tex_mip0_premul_rgba8(&bgra_bytes).expect("decode BGRA8");
    assert_eq!((decoded.width, decoded.height), (2, 2));
    assert_eq!(
        decoded.premul_rgba,
        vec![
            25, 50, 100, 128, //
            0, 0, 0, 0, //
            30, 20, 10, 255, //
            0, 255, 0, 255,
        ]
    );

    // Synthetic 2x1 B4G4R4A4 (0x1440)
    let mut b4_payload = Vec::new();
    b4_payload.extend_from_slice(&0x8F80u16.to_le_bytes());
    b4_payload.extend_from_slice(&0x0FFFu16.to_le_bytes());
    let b4_bytes = synthetic_tex(0x1440, 2, 1, &b4_payload);
    let b4_dec = decode_tex_mip0_premul_rgba8(&b4_bytes).expect("decode B4G4R4A4");
    assert_eq!((b4_dec.width, b4_dec.height), (2, 1));
    assert_eq!(b4_dec.premul_rgba, vec![136, 73, 0, 136, 0, 0, 0, 0]);

    // Box downscale 4x4 -> 2x2 across 4 distinct solid quadrants
    let mut quad_rgba = vec![0u8; 4 * 4 * 4];
    for y in 0..4usize {
        for x in 0..4usize {
            let color = match (x < 2, y < 2) {
                (true, true) => [200, 0, 0, 255],
                (false, true) => [0, 200, 0, 255],
                (true, false) => [0, 0, 200, 255],
                (false, false) => [100, 100, 100, 100],
            };
            let off = (y * 4 + x) * 4;
            quad_rgba[off..off + 4].copy_from_slice(&color);
        }
    }
    let src = DecodedRgba8 {
        width: 4,
        height: 4,
        premul_rgba: quad_rgba,
    };
    let down = downscale_box_premul(&src, 2, 2);
    assert_eq!((down.width, down.height), (2, 2));
    assert_eq!(
        down.premul_rgba,
        vec![
            200, 0, 0, 255, //
            0, 200, 0, 255, //
            0, 0, 200, 255, //
            100, 100, 100, 100,
        ]
    );
    assert_eq!(downscale_box_premul(&down, 2, 2), down);
}

#[test]
fn sub_tagger_prevents_cross_language_and_substring_false_positives() {
    let moonlit = infer_furniture_sub_tags_for_langs(
        "Imitation Moonlit Window",
        ExhLang::En,
        "イミテーション・ムーンライトウィンドウ",
        Some(ExhLang::Ja),
        SpecialBehavior::None,
    );
    assert_eq!(moonlit, FurnitureSubTags::FAUX_WINDOW);
    assert_eq!(
        infer_furniture_sub_tags(
            "Imitation Moonlit Window",
            "イミテーション・ムーンライトウィンドウ",
            SpecialBehavior::None,
        ),
        FurnitureSubTags::FAUX_WINDOW
    );

    let candlelit = infer_furniture_sub_tags_for_langs(
        "Candlelit Sundries",
        ExhLang::En,
        "サンドリーキャンドルセット",
        Some(ExhLang::Ja),
        SpecialBehavior::None,
    );
    assert_eq!(candlelit, FurnitureSubTags::LIGHTING);
    assert_eq!(
        infer_furniture_sub_tags_for_langs(
            "Candlelit Sundries",
            ExhLang::En,
            "",
            None,
            SpecialBehavior::None,
        ),
        FurnitureSubTags::LIGHTING
    );

    let broken_heart_chair = infer_furniture_sub_tags_for_langs(
        "Broken Heart Chair (Right)",
        ExhLang::En,
        "ライトハートチェア",
        Some(ExhLang::Ja),
        SpecialBehavior::InteractiveSwitch,
    );
    assert_eq!(broken_heart_chair, FurnitureSubTags::SEATING);

    let skylight = infer_furniture_sub_tags_for_langs(
        "Imitation Wooden Skylight",
        ExhLang::En,
        "イミテーション・ウッドルーフウィンドウ",
        Some(ExhLang::Ja),
        SpecialBehavior::None,
    );
    assert_eq!(skylight, FurnitureSubTags::FAUX_WINDOW);

    let platform_bed = infer_furniture_sub_tags_for_langs(
        "Everkeep Platform Bed",
        ExhLang::En,
        "エバーキープ・ローベッド",
        Some(ExhLang::Ja),
        SpecialBehavior::None,
    );
    assert_eq!(platform_bed, FurnitureSubTags::SEATING);

    let crafting_bench = infer_furniture_sub_tags_for_langs(
        "Woodworking Bench",
        ExhLang::En,
        "ウッドワークベンチ",
        Some(ExhLang::Ja),
        SpecialBehavior::CraftingFacility { class_param: 1 },
    );
    assert_eq!(crafting_bench, FurnitureSubTags::NONE);
}

#[test]
fn sub_tagger_rejects_substring_and_cross_language_traps() {
    let zero_tag_cases = [
        ("Cottage Roof Decor", ExhLang::En, "", None),
        (
            "Terracotta Pot",
            ExhLang::En,
            "素焼きの壺",
            Some(ExhLang::Ja),
        ),
        ("Monarch's Research Notes", ExhLang::En, "", None),
        ("Flowerbed Planter", ExhLang::En, "", None),
        (
            "Wildflower Bed",
            ExhLang::En,
            "ワイルドグラスガーデン",
            Some(ExhLang::Ja),
        ),
        (
            "Combed Wool Rug",
            ExhLang::En,
            "コームドウールラグ",
            Some(ExhLang::Ja),
        ),
        (
            "Archon Egg Pile",
            ExhLang::En,
            "アルコンエッグス",
            Some(ExhLang::Ja),
        ),
        (
            "Manor Marching Horn",
            ExhLang::En,
            "御用邸のホルン",
            Some(ExhLang::Ja),
        ),
        (
            "Fat Cat Bank",
            ExhLang::En,
            "ファットキャット・コインバンク",
            Some(ExhLang::Ja),
        ),
        (
            "First Chair's Trumpet",
            ExhLang::En,
            "首席奏者のトランペット",
            Some(ExhLang::Ja),
        ),
        (
            "Adventuring Pack",
            ExhLang::En,
            "アドベンチャラーバッグ",
            Some(ExhLang::Ja),
        ),
        (
            "Miniature Aetheryte",
            ExhLang::En,
            "プライベート・エーテライト",
            Some(ExhLang::Ja),
        ),
        (
            "Trophy of Light",
            ExhLang::En,
            "トロフィー・オブ・ライト",
            Some(ExhLang::Ja),
        ),
        (
            "Starlight Wreath",
            ExhLang::En,
            "スターライトリース",
            Some(ExhLang::Ja),
        ),
        (
            "Storm Trophy (Right)",
            ExhLang::En,
            "ロミンサントロフィー・ライト",
            Some(ExhLang::Ja),
        ),
        (
            "Little Ladies' Day Banner",
            ExhLang::En,
            "プリンセスデーバナー",
            Some(ExhLang::Ja),
        ),
        (
            "Cosmomodule Floor Panel",
            ExhLang::En,
            "コスモフロアパネル",
            Some(ExhLang::Ja),
        ),
        (
            "Azim Steppe Phasmascape",
            ExhLang::En,
            "マジックランドスケープ:アジムステップ",
            Some(ExhLang::Ja),
        ),
        (
            "Lavender Beds Phasmascape",
            ExhLang::En,
            "マジックランドスケープ:ラベンダーベッド",
            Some(ExhLang::Ja),
        ),
        ("Zimmerer-Werkbank", ExhLang::De, "", None),
        ("Stolperville-Regenbogen", ExhLang::De, "", None),
        ("Vitrine vide", ExhLang::Fr, "", None),
    ];
    for (name, lang, alias, alias_lang) in zero_tag_cases {
        let got = infer_furniture_sub_tags_for_langs(
            name,
            lang,
            alias,
            alias_lang,
            SpecialBehavior::None,
        );
        assert_eq!(
            got,
            FurnitureSubTags::NONE,
            "unexpected sub-tags {got:#x} for {name:?} ({lang:?}) / {alias:?}"
        );
    }
}

#[test]
fn sub_tagger_matches_genuine_furniture_across_five_languages() {
    let cases = [
        // English
        ("Wooden Loft", ExhLang::En, FurnitureSubTags::LOFT),
        ("Marble Archway", ExhLang::En, FurnitureSubTags::PARTITION),
        ("Pendant Light", ExhLang::En, FurnitureSubTags::LIGHTING),
        ("Floor Light", ExhLang::En, FurnitureSubTags::LIGHTING),
        ("Wall Light", ExhLang::En, FurnitureSubTags::LIGHTING),
        ("Ceiling Light", ExhLang::En, FurnitureSubTags::LIGHTING),
        ("Table Light", ExhLang::En, FurnitureSubTags::LIGHTING),
        ("Faux Window", ExhLang::En, FurnitureSubTags::FAUX_WINDOW),
        ("Wooden Staircase", ExhLang::En, FurnitureSubTags::STAGE),
        ("Riviera Armchair", ExhLang::En, FurnitureSubTags::SEATING),
        ("Storm Utility Cot", ExhLang::En, FurnitureSubTags::SEATING),
        // Korean
        ("나무 로프트", ExhLang::Ko, FurnitureSubTags::LOFT),
        ("화이트 파티션", ExhLang::Ko, FurnitureSubTags::PARTITION),
        ("양초 잡화", ExhLang::Ko, FurnitureSubTags::LIGHTING),
        ("모조 달빛 창문", ExhLang::Ko, FurnitureSubTags::FAUX_WINDOW),
        ("나무 계단", ExhLang::Ko, FurnitureSubTags::STAGE),
        ("라노시아 의자", ExhLang::Ko, FurnitureSubTags::SEATING),
        // Japanese
        ("ウッドロフト", ExhLang::Ja, FurnitureSubTags::LOFT),
        ("障子衝立", ExhLang::Ja, FurnitureSubTags::PARTITION),
        ("スポットライト", ExhLang::Ja, FurnitureSubTags::LIGHTING),
        ("フロアライト", ExhLang::Ja, FurnitureSubTags::LIGHTING),
        ("ペンダントライト", ExhLang::Ja, FurnitureSubTags::LIGHTING),
        ("白銀置行燈", ExhLang::Ja, FurnitureSubTags::LIGHTING),
        ("石灯篭", ExhLang::Ja, FurnitureSubTags::LIGHTING),
        ("だまし窓", ExhLang::Ja, FurnitureSubTags::FAUX_WINDOW),
        ("複製サレタ階段", ExhLang::Ja, FurnitureSubTags::STAGE),
        ("ラノシアン・ベッド", ExhLang::Ja, FurnitureSubTags::SEATING),
        // German
        ("Hölzerne Empore", ExhLang::De, FurnitureSubTags::LOFT),
        (
            "Riviera-Raumteiler",
            ExhLang::De,
            FurnitureSubTags::PARTITION,
        ),
        (
            "Schiebetür-Trennwand",
            ExhLang::De,
            FurnitureSubTags::PARTITION,
        ),
        ("Inferno-Wandlampe", ExhLang::De, FurnitureSubTags::LIGHTING),
        ("Riviera-Stehlampe", ExhLang::De, FurnitureSubTags::LIGHTING),
        (
            "Schlichtes Bogenfenster",
            ExhLang::De,
            FurnitureSubTags::FAUX_WINDOW,
        ),
        ("Holztreppe", ExhLang::De, FurnitureSubTags::STAGE),
        (
            "Ronka-Schaukelstuhl",
            ExhLang::De,
            FurnitureSubTags::SEATING,
        ),
        ("Oasen-Bank", ExhLang::De, FurnitureSubTags::SEATING),
        // French
        ("Mezzanine en bois", ExhLang::Fr, FurnitureSubTags::LOFT),
        (
            "Cloison en marbre",
            ExhLang::Fr,
            FurnitureSubTags::PARTITION,
        ),
        (
            "Lampe murale suspendue",
            ExhLang::Fr,
            FurnitureSubTags::LIGHTING,
        ),
        (
            "Imitation de fenêtre au clair de lune",
            ExhLang::Fr,
            FurnitureSubTags::FAUX_WINDOW,
        ),
        ("Escalier en bois", ExhLang::Fr, FurnitureSubTags::STAGE),
        ("Lit en acajou", ExhLang::Fr, FurnitureSubTags::SEATING),
        (
            "Chaise en bois noscéenne",
            ExhLang::Fr,
            FurnitureSubTags::SEATING,
        ),
    ];
    for (name, lang, expected) in cases {
        let got = infer_furniture_sub_tags_for_langs(name, lang, "", None, SpecialBehavior::None);
        assert_eq!(
            got, expected,
            "wrong sub-tags for {name:?} ({lang:?}): got {got:#x}, expected {expected:#x}"
        );
    }
}

fn synthetic_sgb_with_objects(
    include_light: bool,
    bgpart_path: Option<&str>,
    nested_sgb_path: Option<&str>,
) -> Vec<u8> {
    let mut buf = vec![0u8; 512];
    buf[0..4].copy_from_slice(b"SGB1");
    buf[8..12].copy_from_slice(&1u32.to_le_bytes());

    let scn = 12usize;
    buf[scn..scn + 4].copy_from_slice(b"SCN1");
    let scn_base = scn + 8;
    let lg_arr = 48usize;
    buf[scn_base..scn_base + 4].copy_from_slice(&((lg_arr - scn_base) as i32).to_le_bytes());
    buf[scn_base + 4..scn_base + 8].copy_from_slice(&1i32.to_le_bytes());

    let layer_arr = 64usize;
    buf[lg_arr + 8..lg_arr + 12].copy_from_slice(&((layer_arr - lg_arr) as i32).to_le_bytes());
    buf[lg_arr + 12..lg_arr + 16].copy_from_slice(&1i32.to_le_bytes());

    let layer_off = 80usize;
    buf[layer_arr..layer_arr + 4].copy_from_slice(&((layer_off - layer_arr) as i32).to_le_bytes());

    let obj_base = 112usize;
    let mut obj_offsets = Vec::new();
    let mut cursor = 144usize;
    let mut str_cursor = 360usize;

    let mut write_obj = |buf: &mut [u8], asset_type: i32, path: Option<&str>| {
        let obj = cursor;
        obj_offsets.push(obj);
        buf[obj..obj + 4].copy_from_slice(&asset_type.to_le_bytes());
        if let Some(p) = path {
            let rel = (str_cursor - obj) as i32;
            buf[obj + 0x30..obj + 0x34].copy_from_slice(&rel.to_le_bytes());
            buf[str_cursor..str_cursor + p.len()].copy_from_slice(p.as_bytes());
            buf[str_cursor + p.len()] = 0;
            str_cursor += p.len() + 1;
        }
        cursor += 0x40;
    };

    if include_light {
        write_obj(&mut buf, 3, None);
    }
    if let Some(p) = bgpart_path {
        write_obj(&mut buf, 1, Some(p));
    }
    if let Some(p) = nested_sgb_path {
        write_obj(&mut buf, 6, Some(p));
    }

    buf[layer_off + 8..layer_off + 12]
        .copy_from_slice(&((obj_base - layer_off) as i32).to_le_bytes());
    buf[layer_off + 12..layer_off + 16].copy_from_slice(&(obj_offsets.len() as i32).to_le_bytes());
    for (idx, obj) in obj_offsets.iter().enumerate() {
        let rel = (*obj - obj_base) as i32;
        buf[obj_base + idx * 4..obj_base + idx * 4 + 4].copy_from_slice(&rel.to_le_bytes());
    }
    let scn_len = (buf.len() - scn) as i32;
    buf[scn + 4..scn + 8].copy_from_slice(&scn_len.to_le_bytes());
    buf
}

fn synthetic_sgb_with_vfx(vfx_path: Option<&str>) -> Vec<u8> {
    let mut buf = vec![0u8; 512];
    buf[0..4].copy_from_slice(b"SGB1");
    buf[8..12].copy_from_slice(&1u32.to_le_bytes());

    let scn = 12usize;
    buf[scn..scn + 4].copy_from_slice(b"SCN1");
    let scn_base = scn + 8;
    let lg_arr = 48usize;
    buf[scn_base..scn_base + 4].copy_from_slice(&((lg_arr - scn_base) as i32).to_le_bytes());
    buf[scn_base + 4..scn_base + 8].copy_from_slice(&1i32.to_le_bytes());

    let layer_arr = 64usize;
    buf[lg_arr + 8..lg_arr + 12].copy_from_slice(&((layer_arr - lg_arr) as i32).to_le_bytes());
    buf[lg_arr + 12..lg_arr + 16].copy_from_slice(&1i32.to_le_bytes());

    let layer_off = 80usize;
    buf[layer_arr..layer_arr + 4].copy_from_slice(&((layer_off - layer_arr) as i32).to_le_bytes());

    let obj_base = 112usize;
    let obj = 144usize;
    let str_cursor = 360usize;
    buf[obj..obj + 4].copy_from_slice(&4i32.to_le_bytes());
    if let Some(p) = vfx_path {
        let rel = (str_cursor - obj) as i32;
        buf[obj + 0x30..obj + 0x34].copy_from_slice(&rel.to_le_bytes());
        buf[str_cursor..str_cursor + p.len()].copy_from_slice(p.as_bytes());
        buf[str_cursor + p.len()] = 0;
    }

    buf[layer_off + 8..layer_off + 12]
        .copy_from_slice(&((obj_base - layer_off) as i32).to_le_bytes());
    buf[layer_off + 12..layer_off + 16].copy_from_slice(&1i32.to_le_bytes());
    buf[obj_base..obj_base + 4].copy_from_slice(&((obj - obj_base) as i32).to_le_bytes());
    let scn_len = (buf.len() - scn) as i32;
    buf[scn + 4..scn + 8].copy_from_slice(&scn_len.to_le_bytes());
    buf
}

#[test]
fn role_taxonomy_sort_facets_and_sgb_scanner_contract() {
    use crate::catalog::taxonomy::{INDOOR_758_ROLES, lookup_indoor_758_role};

    assert_eq!(INDOOR_758_ROLES.len(), 1_733);
    for pair in INDOOR_758_ROLES.windows(2) {
        assert!(
            pair[0].0 < pair[1].0,
            "INDOOR_758_ROLES must stay strictly sorted: {:?} >= {:?}",
            pair[0],
            pair[1]
        );
    }
    for &(cid, mask) in INDOOR_758_ROLES {
        assert_ne!(mask, 0, "catalog_id {cid} has zero role_mask");
    }

    let moonlit = lookup_indoor_758_role(1383).expect("Imitation Moonlit Window");
    assert_ne!(moonlit & CatalogRole::WindowsDrapes.bit(), 0);
    assert_ne!(moonlit & CatalogRole::Lighting.bit(), 0);
    assert_eq!(moonlit & CatalogRole::SeatingBeds.bit(), 0);

    // Future-patch fallback (> 7.58) always produces non-zero mask + mandatory deterministic ORs
    let future_window = classify_furniture_roles(&RoleClassifyInput {
        domain: ZoneScope::Interior,
        catalog_id: 50_001,
        category: PlacementCategory::WallMounted,
        special: SpecialBehavior::None,
        has_sgb_light: false,
        has_lightshaft: true,
        name: "Future Crystal Pane",
        name_lang: ExhLang::En,
        alias_name: "",
        alias_lang: None,
    });
    assert_ne!(future_window & CatalogRole::WindowsDrapes.bit(), 0);
    assert_ne!(future_window & CatalogRole::Lighting.bit(), 0);

    let future_plain = classify_furniture_roles(&RoleClassifyInput {
        domain: ZoneScope::Interior,
        catalog_id: 50_002,
        category: PlacementCategory::Tabletop,
        special: SpecialBehavior::None,
        has_sgb_light: false,
        has_lightshaft: false,
        name: "Unknown Future Gizmo",
        name_lang: ExhLang::En,
        alias_name: "",
        alias_lang: None,
    });
    assert_eq!(future_plain, CatalogRole::FoodProps.bit());

    // Role, light, interactive, and sort filters
    let mut entries = vec![
        make_furniture(FurnitureSpec {
            catalog_id: 50_010,
            item_id: 90_010,
            name: "Alpha Wall Lamp",
            alias: "",
            category: PlacementCategory::WallMounted,
            special: SpecialBehavior::InteractiveSwitch,
            dye_count: 1,
            sort_key: 30,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 50_020,
            item_id: 90_020,
            name: "Beta Sunlit Window",
            alias: "",
            category: PlacementCategory::WallMounted,
            special: SpecialBehavior::None,
            dye_count: 0,
            sort_key: 10,
        }),
        make_furniture(FurnitureSpec {
            catalog_id: 50_015,
            item_id: 90_015,
            name: "Gamma Dining Table",
            alias: "",
            category: PlacementCategory::Table,
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 20,
        }),
    ];
    entries[0].has_sgb_light = true;
    entries[0].role_mask |= CatalogRole::Lighting.bit();
    entries[1].has_lightshaft = true;
    entries[1].role_mask |= CatalogRole::WindowsDrapes.bit() | CatalogRole::Lighting.bit();

    assert!(entries[0].has_lighting_asset() && entries[0].is_interactive());
    assert!(entries[1].has_lighting_asset() && !entries[1].is_interactive());
    assert!(!entries[2].has_lighting_asset() && !entries[2].is_interactive());

    assert_eq!(
        search_furniture(&entries, &CatalogQuery::default()),
        vec![1, 2, 0]
    );
    assert_eq!(
        search_furniture(
            &entries,
            &CatalogQuery {
                sort: CatalogSort::GameDefault,
                ..CatalogQuery::default()
            }
        ),
        vec![1, 2, 0]
    );
    assert_eq!(
        search_furniture(
            &entries,
            &CatalogQuery {
                sort: CatalogSort::PatchOldest,
                ..CatalogQuery::default()
            }
        ),
        vec![0, 2, 1]
    );
    assert_eq!(
        search_furniture(
            &entries,
            &CatalogQuery {
                has_light_only: true,
                ..CatalogQuery::default()
            }
        ),
        vec![1, 0]
    );
    assert_eq!(
        search_furniture(
            &entries,
            &CatalogQuery {
                interactive_only: true,
                ..CatalogQuery::default()
            }
        ),
        vec![0]
    );
    assert_eq!(
        search_furniture(
            &entries,
            &CatalogQuery {
                role: Some(CatalogRole::TablesStorage),
                ..CatalogQuery::default()
            }
        ),
        vec![2]
    );

    assert_outdoor_758_taxonomy_contract();
}

fn assert_outdoor_758_taxonomy_contract() {
    use crate::catalog::taxonomy::{OUTDOOR_758_ROLES, lookup_outdoor_758_role};

    assert_eq!(OUTDOOR_758_ROLES.len(), 379);
    for pair in OUTDOOR_758_ROLES.windows(2) {
        assert!(
            pair[0].0 < pair[1].0,
            "OUTDOOR_758_ROLES must stay strictly sorted: {:?} >= {:?}",
            pair[0],
            pair[1]
        );
    }
    for &(cid, mask) in OUTDOOR_758_ROLES {
        assert_ne!(mask, 0, "outdoor catalog_id {cid} has zero role_mask");
        assert_eq!(
            mask & CatalogRole::INDOOR_MASK,
            0,
            "outdoor catalog_id {cid} leaked indoor role bits: {mask:#x}"
        );
    }

    for (cid, expected_role, label) in [
        (341u16, CatalogRole::YardStructure, "Stargazing Deck"),
        (341u16, CatalogRole::YardSeatingDining, "Stargazing Deck"),
        (4u16, CatalogRole::YardUtility, "Moogle Letter Box"),
        (22u16, CatalogRole::YardUtility, "Miniature Aetheryte"),
        (257u16, CatalogRole::YardStructure, "Glade Gazebo"),
        (180u16, CatalogRole::YardWaterStone, "Hingan Hot Spring"),
        (18u16, CatalogRole::YardLighting, "Riviera Lamppost"),
        (168u16, CatalogRole::YardDecor, "Moai Statue"),
    ] {
        let mask =
            lookup_outdoor_758_role(cid).unwrap_or_else(|| panic!("missing {label} ({cid})"));
        assert_ne!(
            mask & expected_role.bit(),
            0,
            "{label} ({cid}) expected {expected_role:?}, got {mask:#x}"
        );
    }

    let classify_future = |name: &str, special: SpecialBehavior, has_light: bool| {
        classify_furniture_roles(&RoleClassifyInput {
            domain: ZoneScope::Exterior,
            catalog_id: 60_000,
            category: PlacementCategory::OutdoorFurnishing,
            special,
            has_sgb_light: has_light,
            has_lightshaft: false,
            name,
            name_lang: ExhLang::En,
            alias_name: "",
            alias_lang: None,
        })
    };

    let future_plain =
        classify_future("Unknown Future Lawn Monument", SpecialBehavior::None, false);
    assert_eq!(future_plain, CatalogRole::YardDecor.bit());
    assert_eq!(future_plain & CatalogRole::INDOOR_MASK, 0);

    let future_lamp = classify_future("Future Garden Lantern", SpecialBehavior::None, true);
    assert_ne!(future_lamp & CatalogRole::YardLighting.bit(), 0);
    assert_eq!(future_lamp & CatalogRole::INDOOR_MASK, 0);

    let future_patch = classify_future("Future Plot", SpecialBehavior::GardenPatch, false);
    assert_ne!(future_patch & CatalogRole::YardFlora.bit(), 0);
    assert_ne!(future_patch & CatalogRole::YardUtility.bit(), 0);

    let future_gazebo = classify_future("Future Oriental Gazebo", SpecialBehavior::None, false);
    assert_ne!(future_gazebo & CatalogRole::YardStructure.bit(), 0);
}

#[test]
fn sgb_scanner_detects_light_lightshaft_and_nested_sgb() {
    use crate::catalog::sgb_scan::scan_sgb_bytes;

    let sgb_both = synthetic_sgb_with_objects(
        true,
        Some("bgcommon/hou/common/lightshaft/bgparts/com_lightshaft_00.mdl"),
        None,
    );
    let mut nested = Vec::new();
    let f_both = scan_sgb_bytes(&sgb_both, &mut nested);
    assert!(f_both.has_sgb_light && f_both.has_lightshaft && !f_both.has_vfx);

    let sgb_vfx = synthetic_sgb_with_vfx(Some("vfx/common/eff/test.avfx"));
    nested.clear();
    let f_vfx = scan_sgb_bytes(&sgb_vfx, &mut nested);
    assert!(f_vfx.has_vfx && !f_vfx.has_sgb_light && !f_vfx.has_lightshaft);

    let sgb_nested = synthetic_sgb_with_objects(
        false,
        Some("bgcommon/hou/indoor/general/0001/bgparts/fun_b0_m0001.mdl"),
        Some("bgcommon/hou/indoor/common/asset/nested_light.sgb"),
    );
    nested.clear();
    let f_nested = scan_sgb_bytes(&sgb_nested, &mut nested);
    assert!(!f_nested.has_sgb_light && !f_nested.has_lightshaft && !f_nested.has_vfx);
    assert_eq!(
        nested,
        vec!["bgcommon/hou/indoor/common/asset/nested_light.sgb"]
    );
}
