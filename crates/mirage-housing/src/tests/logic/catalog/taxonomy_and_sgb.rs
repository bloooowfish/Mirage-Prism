use super::helpers::{FurnitureSpec, make_furniture};
use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{
    CatalogQuery, CatalogSort, infer_furniture_sub_tags, infer_furniture_sub_tags_for_langs,
    search_furniture,
};
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{CatalogRole, FurnitureSubTags, PlacementCategory, SpecialBehavior};
use crate::housing_scene::ids::ZoneScope;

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
