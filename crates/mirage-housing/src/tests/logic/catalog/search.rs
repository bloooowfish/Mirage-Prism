use super::helpers::{FurnitureSpec, make_furniture};
use crate::catalog::search::{
    CatalogQuery, SpecialFilter, contains_hangul_jamo, extract_hangul_chosung, fold_text,
    search_furniture, slice_vase_range, sort_stains,
};
use crate::catalog::types::{
    DistrictDefaultPreset, FurnitureSubTags, MaterialChoiceEntry, PlacementCategory,
    SpecialBehavior, StainEntry,
};
use crate::catalog::{CatalogLoadState, CatalogLoader};
use crate::housing_scene::ids::ZoneScope;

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
