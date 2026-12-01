use super::{FurnitureSpec, PlacementCategory, SpecialBehavior, make_furniture};
use crate::catalog::HousingCatalog;
use crate::editor::interchange::{decode_preset_json, encode_preset_json};
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};
use std::f32::consts::PI;

use serde_json::{Value, json};

fn catalog() -> HousingCatalog {
    let furniture = [
        (1, 101, "Chair", PlacementCategory::Floor),
        (2, 102, "Tree", PlacementCategory::OutdoorFurnishing),
        (3, 28901, "Wooden Loft", PlacementCategory::Floor),
        (4, 31002, "Mounted Vase", PlacementCategory::Floor),
        (5, 6600, "Aetheryte", PlacementCategory::OutdoorFurnishing),
    ]
    .map(|(catalog_id, item_id, name, category)| {
        make_furniture(FurnitureSpec {
            catalog_id,
            item_id,
            name,
            category,
            alias: "",
            special: SpecialBehavior::None,
            dye_count: 1,
            sort_key: 1,
        })
    });
    HousingCatalog::from_furniture_and_pile_limits(furniture.to_vec(), vec![])
}

#[test]
fn standard_layout_scope_follows_furniture_and_room_kind() {
    let cat = catalog();
    for (house, inside, outside, expected) in [
        ("Small", false, true, ZoneScope::Exterior),
        ("Apartment", false, true, ZoneScope::Interior),
        ("Small", true, true, ZoneScope::Interior),
        ("Small", false, false, ZoneScope::Interior),
    ] {
        let mut layout =
            json!({"houseSize": house, "exteriorFixture":[{"type":"District", "name":"Mist"}]});
        if inside {
            layout["interiorFurniture"] = json!([{"itemId":101}]);
        }
        if outside {
            layout["exteriorFurniture"] = json!([{"itemId":102}]);
        }
        let doc = decode_preset_json(&layout.to_string(), Some("Imported"), Some(&cat)).unwrap();
        assert_eq!(
            doc.shell.active_scope, expected,
            "{house}/{inside}/{outside}"
        );
        assert_eq!(
            doc.scope_objects(ZoneScope::Interior).len(),
            usize::from(inside)
        );
        assert_eq!(
            doc.scope_objects(ZoneScope::Exterior).len(),
            usize::from(outside)
        );
    }
}

#[test]
fn external_item_without_catalog_fails_while_missing_client_itemid_is_preserved_as_placeholder() {
    let raw =
        json!({"houseSize":"Small","interiorFurniture":[{"itemId":99999,"name":"Future Chair"}]})
            .to_string();
    assert!(decode_preset_json(&raw, None, None).is_err());

    let cat = catalog();
    let doc = decode_preset_json(&raw, None, Some(&cat)).unwrap();
    assert_eq!(doc.interior.furniture.len(), 1);
    let obj = &doc.interior.furniture[0];
    assert_eq!(obj.catalog_id, 0);
    assert_eq!(obj.item_id, 99999);
    assert_eq!(obj.label, "Future Chair");

    let exported = encode_preset_json(&doc, Some(&cat)).unwrap();
    let roundtrip = decode_preset_json(&exported, None, Some(&cat)).unwrap();
    assert_eq!(roundtrip.interior.furniture[0].item_id, 99999);
    assert_eq!(roundtrip.interior.furniture[0].label, "Future Chair");
}

#[test]
fn unresolved_attachment_color_and_material_report_original_values() {
    let cat = catalog();
    for (child, original) in [
        (
            json!({"itemId":0,"name":"Unknown Widget"}),
            "Unknown Widget",
        ),
        (
            json!({"itemId":101,"properties":{"color":"unknown-red"}}),
            "unknown-red",
        ),
        (
            json!({"itemId":101,"properties":{"material":{"itemId":77777, "name":"Weave"}}}),
            "77777",
        ),
    ] {
        let raw =
            json!({"houseSize":"Small","interiorFurniture":[{"itemId":101,"attachments":[child]}]})
                .to_string();
        let err = decode_preset_json(&raw, None, Some(&cat)).unwrap_err();
        let reason = format!("{err:#}");
        assert!(
            reason.contains(original) && reason.contains("attachments"),
            "{reason}"
        );
    }
}

fn private_input_error(case: &str, marker: &str) -> anyhow::Error {
    if case == "clipboard" {
        let raw =
            json!({"format": marker, "source_scope":"interior", "pivot":[0,0,0], "objects":[]});
        return crate::editor::clipboard::decode_clipboard_json(&raw.to_string()).unwrap_err();
    }
    let item = match case {
        "color" => json!({"itemId":101,"properties":{"color":marker}}),
        "material" => json!({"itemId":101,"properties":{"material":{"itemId":marker}}}),
        "name" => json!({"name":marker}),
        "serde" => json!({"itemId":marker}),
        _ => panic!("unknown test case"),
    };
    let raw = json!({"houseSize":"Small","interiorFurniture":[item]}).to_string();
    decode_preset_json(&raw, None, Some(&catalog())).unwrap_err()
}

#[test]
fn private_input_values_are_absent_from_session_and_fatal_files() {
    use mirage_housing::test_fixtures::TempDir;
    use std::fs;
    use std::process::Command;

    const CASE_ENV: &str = "MIRAGE_TEST_PRIVATE_INPUT_CASE";
    if let Ok(case) = std::env::var(CASE_ENV) {
        let marker = format!("private-value-sentinel-{case}");
        let err = private_input_error(&case, &marker);
        assert!(
            format!("{err:#}").contains(&marker),
            "CLI retains the original cause"
        );
        let operation = if case == "clipboard" {
            "clipboard_decode"
        } else {
            "preset_read"
        };
        let guard = crate::logging::init("test");
        let err = crate::logging::operation(operation, || Err::<(), _>(err)).unwrap_err();
        crate::logging::report_input_error(operation, &err);
        assert!(guard.record_fatal(&err));
        return;
    }

    let temp = TempDir::new("input-privacy");
    let child = temp.path().join("input-privacy-test.exe");
    let current = std::env::current_exe().unwrap();
    if fs::hard_link(&current, &child).is_err() {
        fs::copy(&current, &child).unwrap();
    }
    for (case, kind, field) in [
        ("color", "invalid_furniture", Some("color")),
        ("material", "invalid_furniture", Some("material")),
        ("name", "invalid_furniture", Some("name")),
        ("clipboard", "unsupported_format", Some("format")),
        ("serde", "json_data", None),
    ] {
        let log_dir = temp.path().join(case);
        let output = Command::new(&child)
            .args(["--exact", "tests::logic::catalog::makeplace_import::private_input_values_are_absent_from_session_and_fatal_files"])
            .env(CASE_ENV, case)
            .env("MIRAGE_PRISM_LOG_DIR", &log_dir)
            .env("LOCALAPPDATA", temp.path().join("local"))
            .env_remove("MIRAGE_PRISM_LOG")
            .output().unwrap();
        assert!(
            output.status.success(),
            "{case}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let mut files = Vec::new();
        for path in fs::read_dir(log_dir).unwrap().map(|e| e.unwrap().path()) {
            if path.extension().is_none_or(|ext| ext != "log") {
                continue;
            }
            let data = fs::read_to_string(&path).unwrap();
            assert!(
                !data.contains("private-value-sentinel"),
                "{case}: {}",
                path.display()
            );
            assert!(data.contains(kind), "{case}: {data}");
            if let Some(field) = field {
                assert!(data.contains(&format!("field={field}")), "{case}: {data}");
            }
            if matches!(case, "color" | "material" | "name") {
                assert!(data.contains("index=0"));
                let item = if case == "name" {
                    "item_id=0"
                } else {
                    "item_id=101"
                };
                assert!(data.contains(item), "{case}: {data}");
            }
            files.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        assert_eq!(files.len(), 2, "{case}: {files:?}");
        assert_eq!(
            files
                .iter()
                .filter(|f| f.starts_with("mirage-prism-fatal-"))
                .count(),
            1
        );
    }
}

#[test]
fn external_standard_transform_edits_override_stale_precise_extension() {
    let cat = catalog();
    let raw = json!({"houseSize":"Small","interiorFurniture":[{"itemId":101}]}).to_string();
    let mut doc = decode_preset_json(&raw, Some("Imported"), Some(&cat)).unwrap();
    doc.interior.furniture[0].transform.rotation_rad = 0.32;
    doc.interior.furniture[0].label = "kept".into();
    let mut encoded: Value =
        serde_json::from_str(&encode_preset_json(&doc, Some(&cat)).unwrap()).unwrap();
    let standard = &mut encoded["interiorFurniture"][0]["transform"];
    standard["location"] = json!([3.0, 4.0, 5.0]);
    standard["rotation"] = json!([
        0.0,
        0.0,
        -std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2
    ]);
    let result = decode_preset_json(&encoded.to_string(), None, None).unwrap();
    let item = &result.interior.furniture[0];
    assert_eq!(item.transform.pos, [3.0, 5.0, 4.0]);
    assert!((item.transform.rotation_rad - std::f32::consts::FRAC_PI_2).abs() < 0.00001);
    assert_eq!(item.label, "kept");
}

#[test]
fn imports_external_makeplace_json_with_cm_scale_and_attachments() {
    let external_json = r#"{
      "playerTransform": { "location": [0,0,0], "rotation": [0,0,0,1], "scale": [1,1,1] },
      "houseSize": "Small",
      "interiorScale": 100.0,
      "interiorFixture": [
        { "type": "District", "name": "Lavender Beds", "level": "", "itemId": 0 }
      ],
      "interiorFurniture": [
        {
          "name": "Wooden Loft",
          "itemId": 28901,
          "transform": {
            "location": [150.0, -250.0, 300.0],
            "rotation": [0.0, 0.0, 0.70710677, 0.70710677],
            "scale": [1.0, 1.0, 1.0]
          },
          "properties": {},
          "attachments": [
            {
              "name": "Mounted Vase",
              "itemId": 31002,
              "transform": {
                "location": [-100.0, 200.0, 50.0],
                "rotation": [0.0, 0.0, 0.0, 1.0],
                "scale": [1.0, 1.0, 1.0]
              },
              "properties": {},
              "attachments": []
            }
          ]
        }
      ],
      "exteriorScale": 1.0,
      "exteriorFixture": [],
      "exteriorFurniture": [],
      "properties": {}
    }"#;

    let doc = decode_preset_json(external_json, Some("Cozy Cottage"), Some(&catalog())).unwrap();
    assert_eq!(doc.meta.id.as_str(), "cozy-cottage");
    assert_eq!(doc.meta.name, "Cozy Cottage");
    assert_eq!(doc.shell.size, HouseSize::Small);
    assert_eq!(doc.shell.district, HousingDistrict::LavenderBeds);
    assert_eq!(doc.interior.furniture.len(), 2);
    assert_eq!(doc.interior.groups.len(), 1);
    let gid = doc.interior.groups[0].id;
    assert_eq!(doc.interior.groups[0].name, format!("Group {}", gid.0));
    assert_eq!(doc.next_group_id, gid.0.get() + 1);

    let f0 = &doc.interior.furniture[0];
    assert_eq!(f0.item_id, 28901);
    assert_eq!(f0.group_id, Some(gid));
    assert!((f0.transform.pos[0] - 1.5).abs() < 1e-4);
    assert!((f0.transform.pos[1] - 3.0).abs() < 1e-4);
    assert!((f0.transform.pos[2] - (-2.5)).abs() < 1e-4);
    assert!((f0.transform.rotation_rad - (-PI * 0.5)).abs() < 1e-3);

    let f1 = &doc.interior.furniture[1];
    assert_eq!(f1.item_id, 31002);
    assert_eq!(f1.group_id, Some(gid));
    assert!((f1.transform.pos[0] - (-1.0)).abs() < 1e-4);
    assert!((f1.transform.pos[1] - 0.5).abs() < 1e-4);
    assert!((f1.transform.pos[2] - 2.0).abs() < 1e-4);
}

#[test]
fn external_makeplace_attachments_preserve_groups_and_ignore_singleton_design_names() {
    let raw = json!({
        "houseSize": "Medium",
        "interiorScale": 100.0,
        "exteriorScale": 1.0,
        "interiorFurniture": [
            {
                "itemId": 28901,
                "properties": { "designName": "Cafe Corner" },
                "attachments": [
                    {
                        "itemId": 101,
                        "attachments": [
                            { "itemId": 31002, "attachments": [] }
                        ]
                    }
                ]
            },
            {
                "itemId": 101,
                "properties": { "designName": "Design" },
                "attachments": [
                    { "itemId": 31002, "attachments": [] }
                ]
            },
            {
                "itemId": 28901,
                "properties": { "designName": "Design" },
                "attachments": [
                    { "itemId": 101, "attachments": [] }
                ]
            },
            {
                "itemId": 101,
                "properties": { "designName": "barstuhl" },
                "attachments": []
            }
        ],
        "exteriorFurniture": [
            {
                "itemId": 102,
                "properties": { "designName": "Yard Cluster" },
                "attachments": [
                    { "itemId": 6600, "attachments": [] }
                ]
            }
        ]
    })
    .to_string();

    let doc = decode_preset_json(&raw, Some("RmpGroups"), Some(&catalog())).unwrap();
    assert_eq!(doc.interior.furniture.len(), 8);
    assert_eq!(doc.interior.groups.len(), 3);
    assert_eq!(doc.interior.groups[0].name, "Cafe Corner");
    assert_eq!(doc.interior.groups[1].name, "Design");
    assert_eq!(doc.interior.groups[2].name, "Design");

    let [g0, g1, g2] = [
        doc.interior.groups[0].id,
        doc.interior.groups[1].id,
        doc.interior.groups[2].id,
    ];
    assert_ne!(g0, g1);
    assert_ne!(g1, g2);
    // Nested attachment inherits the same group as its parent/root attachment.
    assert_eq!(doc.interior.furniture[0].group_id, Some(g0));
    assert_eq!(doc.interior.furniture[1].group_id, Some(g0));
    assert_eq!(doc.interior.furniture[2].group_id, Some(g0));
    // Two separate "Design" blocks produce two distinct groups.
    assert_eq!(doc.interior.furniture[3].group_id, Some(g1));
    assert_eq!(doc.interior.furniture[4].group_id, Some(g1));
    assert_eq!(doc.interior.furniture[5].group_id, Some(g2));
    assert_eq!(doc.interior.furniture[6].group_id, Some(g2));
    // Single item with designName but empty attachments stays ungrouped.
    assert_eq!(doc.interior.furniture[7].group_id, None);

    let ext = doc.exterior.as_ref().expect("exterior present");
    assert_eq!(ext.groups.len(), 1);
    assert_eq!(ext.groups[0].name, "Yard Cluster");
    let g_ext = ext.groups[0].id;
    assert!(g_ext != g0 && g_ext != g1 && g_ext != g2);
    assert_eq!(ext.furniture[0].group_id, Some(g_ext));
    assert_eq!(ext.furniture[1].group_id, Some(g_ext));
    assert_eq!(doc.next_group_id, g_ext.0.get() + 1);

    let encoded = encode_preset_json(&doc, Some(&catalog())).unwrap();
    let roundtrip = decode_preset_json(&encoded, None, Some(&catalog())).unwrap();
    assert_eq!(roundtrip.interior.groups, doc.interior.groups);
    assert_eq!(
        roundtrip.exterior.as_ref().unwrap().groups,
        doc.exterior.as_ref().unwrap().groups
    );
    assert_eq!(roundtrip.interior.furniture, doc.interior.furniture);
    assert_eq!(roundtrip.next_group_id, doc.next_group_id);
}

#[test]
fn decodes_utf16le_utf16be_and_utf8_bom_json_with_remakeplace_metadata() {
    use crate::editor::interchange::decode_json_text_bytes;

    let sample = "{\n  \"lightLevel\": 2,\n  \"houseSize\": \"Medium\",\n  \"interiorScale\": 100,\n  \"exteriorScale\": 1,\n  \"interiorFixture\": [{\"type\": \"District\", \"name\": \"Mist\", \"level\": \"\", \"itemId\": 0}],\n  \"exteriorFixture\": [{\"type\": \"Door\", \"name\": \"Hingan Door\", \"level\": \"\", \"itemId\": 20701, \"color\": \"\"}],\n  \"interiorFurniture\": [],\n  \"exteriorFurniture\": [{\"name\": \"プライベート・エーテライト\", \"itemId\": 6600, \"transform\": {\"location\": [14.94, 13.65, 0], \"rotation\": [0,0,0,1], \"scale\": [1,1,1]}, \"properties\": {}, \"attachments\": []}],\n  \"properties\": {\"entranceLayout\": \"Left\"}\n}";

    let mut utf16_le = vec![0xFFu8, 0xFEu8];
    for u in sample.encode_utf16() {
        utf16_le.extend_from_slice(&u.to_le_bytes());
    }
    let mut utf16_be = vec![0xFEu8, 0xFFu8];
    for u in sample.encode_utf16() {
        utf16_be.extend_from_slice(&u.to_be_bytes());
    }
    let mut utf8_bom = vec![0xEFu8, 0xBBu8, 0xBFu8];
    utf8_bom.extend_from_slice(sample.as_bytes());

    for raw_bytes in [sample.as_bytes().to_vec(), utf8_bom, utf16_le, utf16_be] {
        let text = decode_json_text_bytes(&raw_bytes).expect("decode json text bytes");
        let doc =
            decode_preset_json(&text, Some("MyMediumSave"), Some(&catalog())).expect("decode doc");
        assert_eq!(doc.shell.size, HouseSize::Medium);
        assert_eq!(doc.shell.district, HousingDistrict::Mist);
        assert_eq!(doc.atmosphere.light_level, 2);
        let ext = doc.exterior.as_ref().expect("exterior");
        assert_eq!(ext.entrance, ExteriorEntrance::FrontLeft);
        assert_eq!(ext.furniture.len(), 1);
        assert!((ext.furniture[0].transform.pos[0] - 14.94).abs() < 1e-3);
        assert!((ext.furniture[0].transform.pos[2] - 13.65).abs() < 1e-3);
    }
}

#[test]
fn external_name_only_resolves_nfd_alias_and_rejects_multiple_matching_items() {
    use unicode_normalization::UnicodeNormalization;
    let mut cat = catalog();
    let name = "나무 의자";
    let old = &mut cat.furniture[0];
    old.alias_name = name.into();
    old.alias_folded = super::fold_text(name);
    let layout =
        json!({"houseSize":"Small","interiorFurniture":[{"name":name.nfd().collect::<String>()}]})
            .to_string();
    let doc = decode_preset_json(&layout, None, Some(&cat)).unwrap();
    assert_eq!(
        (
            doc.interior.furniture[0].catalog_id,
            doc.interior.furniture[0].item_id
        ),
        (1, 101)
    );
    let other = &mut cat.furniture[2];
    other.name = name.into();
    other.name_folded = super::fold_text(name);
    let error = decode_preset_json(&layout, None, Some(&cat)).unwrap_err();
    assert!(format!("{error:#}").contains("Ambiguous furniture name"));
}

#[test]
fn explicit_native_scope_and_single_room_are_preserved_while_loading_without_catalog() {
    use crate::editor::makeplace::PresetInput;
    let cat = catalog();
    let raw = json!({"houseSize":"Small","exteriorFurniture":[{"itemId":102}]}).to_string();
    let mut doc = decode_preset_json(&raw, None, Some(&cat)).unwrap();
    doc.shell.active_scope = ZoneScope::Interior;
    let native = encode_preset_json(&doc, Some(&cat)).unwrap();
    let legacy = serde_json::to_string(&doc).unwrap();
    for input in [native, legacy] {
        let source = PresetInput::parse(&input, None).unwrap();
        assert!(!source.requires_catalog());
        assert_eq!(source.resolve(None).unwrap(), doc);
    }
    doc.shell.size = HouseSize::Apartment;
    doc.shell.active_scope = ZoneScope::Exterior;
    let legacy = serde_json::to_string(&doc).unwrap();
    let recovered = PresetInput::parse(&legacy, None)
        .unwrap()
        .resolve(None)
        .unwrap();
    assert_eq!(recovered.shell.active_scope, ZoneScope::Interior);
    assert_eq!(recovered.scope_objects(ZoneScope::Exterior).len(), 1);
}

#[test]
fn cross_size_united_exterior_resolves_and_syncs_interior_window_door() {
    use crate::catalog::search::fold_text;
    use crate::catalog::types::{FixtureEntry, FixtureSlotKind};

    let mut cat = catalog();
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::UnitedExterior,
        fixture_id: 0x50010,
        item_id: 38954,
        plot_size: Some(1),
        united_part_ids: Some([201, 202, 103, 104, 205, 206, 207, 208]),
        dye_count: 1,
        icon_id: 0,
        name: "Sukiya-zukuri House Walls".to_owned(),
        alias_name: "数寄屋造屋敷壁".to_owned(),
        name_folded: fold_text("Sukiya-zukuri House Walls"),
        alias_folded: fold_text("数寄屋造屋敷壁"),
        chosung: String::new(),
    });
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::UnitedExterior,
        fixture_id: 0x50011,
        item_id: 38955,
        plot_size: Some(2),
        united_part_ids: Some([301, 302, 103, 104, 305, 306, 307, 308]),
        dye_count: 1,
        icon_id: 0,
        name: "Sukiya-zukuri Mansion Walls".to_owned(),
        alias_name: "数寄屋造御殿壁".to_owned(),
        name_folded: fold_text("Sukiya-zukuri Mansion Walls"),
        alias_folded: fold_text("数寄屋造御殿壁"),
        chosung: String::new(),
    });

    // Case A: Medium exterior has 38954 while RMP wrote Large 38955 in interior Window/Door.
    let raw_with_ext = json!({
        "houseSize": "Medium",
        "interiorFixture": [
            {"type": "District", "name": "Mist", "level": "", "itemId": 0},
            {"type": "Window", "name": "数寄屋造御殿壁", "level": "Main", "itemId": 38955},
            {"type": "Door", "name": "数寄屋造御殿壁", "level": "Main", "itemId": 38955}
        ],
        "exteriorFixture": [
            {"type": "Exterior Wall", "name": "数寄屋造屋敷壁", "level": "", "itemId": 38954}
        ]
    })
    .to_string();
    let doc_a = decode_preset_json(&raw_with_ext, Some("SukiyaMed"), Some(&cat)).unwrap();
    let ext_a = doc_a.exterior.as_ref().expect("medium exterior");
    assert_eq!(
        (
            ext_a.fixtures.roof_id,
            ext_a.fixtures.walls_id,
            ext_a.fixtures.windows_id,
            ext_a.fixtures.door_id,
            ext_a.fixtures.fence_id,
        ),
        (201, 202, 103, 104, 208)
    );
    assert_eq!(doc_a.interior.fixtures.window_style, 103);
    assert_eq!(doc_a.interior.fixtures.door_style, 104);

    // Case B: Empty exteriorFixture with only Large 38955 in interior Window/Door resolves uniquely to Medium 38954.
    let raw_int_only = json!({
        "houseSize": "Medium",
        "interiorFixture": [
            {"type": "District", "name": "Mist", "level": "", "itemId": 0},
            {"type": "Window", "name": "数寄屋造御殿壁", "level": "Main", "itemId": 38955},
            {"type": "Door", "name": "数寄屋造御殿壁", "level": "Main", "itemId": 38955}
        ],
        "exteriorFixture": []
    })
    .to_string();
    let doc_b = decode_preset_json(&raw_int_only, Some("SukiyaFallback"), Some(&cat)).unwrap();
    let ext_b = doc_b.exterior.as_ref().expect("medium fallback exterior");
    assert_eq!(
        (
            ext_b.fixtures.roof_id,
            ext_b.fixtures.walls_id,
            ext_b.fixtures.windows_id,
            ext_b.fixtures.door_id,
        ),
        (201, 202, 103, 104)
    );
    assert_eq!(doc_b.interior.fixtures.window_style, 103);
    assert_eq!(doc_b.interior.fixtures.door_style, 104);
}

fn encode_utf16_le_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFFu8, 0xFEu8];
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mirage_prism_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn custom_design_catalog() -> HousingCatalog {
    use super::fold_text;
    use crate::catalog::types::{MaterialChoiceEntry, StainEntry};
    let mut cat = catalog();
    cat.stains.push(StainEntry {
        id: 12,
        shade: 1,
        sub_order: 1,
        item_id: 5729,
        srgb: [0x2B, 0x29, 0x23],
        linear_rgb: [0.02, 0.02, 0.015],
        is_metallic: false,
        is_housing_applicable: true,
        name: "Soot Black".to_owned(),
        alias_name: String::new(),
        name_folded: fold_text("Soot Black"),
        alias_folded: String::new(),
        chosung: String::new(),
    });
    cat.material_choices.push(MaterialChoiceEntry {
        vase_flower_row_id: 77,
        sub_id: 0,
        flower_kind: 0,
        color_idx: 0,
        item_id: 22530,
        icon_id: 0,
        preview_picture_icon_id: None,
        name: "Solid-brick Interior Wall".to_owned(),
        alias_name: String::new(),
        name_folded: fold_text("Solid-brick Interior Wall"),
        alias_folded: String::new(),
        chosung: String::new(),
    });
    cat
}

#[test]
fn rmp_custom_design_import_handles_utf16le_legacy_props_exterior_and_native() {
    use crate::editor::designs::DesignRepository;
    use crate::editor::document::PresetId;

    let cat = custom_design_catalog();
    let dir = unique_temp_dir("rmp_custom_import");
    let repo = DesignRepository::open(&dir);

    // 1. UTF-16 LE BOM + scale 100 + designName + color + material + nested attachments.
    let utf16_src = dir.join("Cafe Counter.json");
    let rmp_json = json!({
        "name": "Wooden Loft",
        "itemId": 28901,
        "transform": { "location": [100.0, 200.0, 300.0], "rotation": [0.0, 0.0, 0.70710677, 0.70710677], "scale": [1.0, 1.0, 1.0] },
        "properties": { "designName": "Cafe Counter", "scale": 100, "color": "2B292300", "material": { "name": "Solid-brick Interior Wall", "itemId": 22530 } },
        "attachments": [{
            "name": "Mounted Vase",
            "itemId": 31002,
            "transform": { "location": [300.0, 400.0, 50.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
            "properties": { "color": "2B2923FF" },
            "attachments": [{
                "name": "Chair",
                "itemId": 101,
                "transform": { "location": [200.0, 300.0, 150.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
                "properties": {},
                "attachments": []
            }]
        }]
    })
    .to_string();
    std::fs::write(&utf16_src, encode_utf16_le_bom(&rmp_json)).unwrap();
    let d1 = repo.import_design_file(&utf16_src, &cat, 5_000).unwrap();
    assert_eq!(d1.name, "Cafe Counter");
    assert_eq!(d1.scope, ZoneScope::Interior);
    assert_eq!(d1.items.len(), 3);
    assert_eq!(d1.items[0].stain, 12);
    assert_eq!(d1.items[0].material_item_key, 77);
    assert_eq!(d1.items[1].stain, 12);
    // Relative anchor is avg_x=2.0, min_y=0.5, avg_z=3.0 -> root rel_pos = [-1.0, 2.5, -1.0].
    assert!((d1.items[0].rel_pos[0] - (-1.0)).abs() < 1e-4);
    assert!((d1.items[0].rel_pos[1] - 2.5).abs() < 1e-4);
    assert!((d1.items[0].rel_pos[2] - (-1.0)).abs() < 1e-4);

    // 2. Legacy array properties (Open_Window.json style) + exterior auto-detection + house rejection.
    let legacy_src = dir.join("Open_Window.json");
    let legacy_json = json!({
        "itemId": 102,
        "transform": { "location": [100.0, 200.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
        "properties": [{"key": "DesignName", "value": "Yard Feature"}, {"key": "Scale", "value": "100"}, {"key": "Color", "value": "2B2923FF"}],
        "attachments": [{
            "itemId": 6600,
            "transform": { "location": [300.0, 200.0, 100.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
            "properties": []
        }]
    })
    .to_string();
    std::fs::write(&legacy_src, legacy_json).unwrap();
    let d2 = repo.import_design_file(&legacy_src, &cat, 6_000).unwrap();
    assert_eq!(d2.name, "Yard Feature");
    assert_eq!(d2.scope, ZoneScope::Exterior);
    assert_eq!(d2.items[0].stain, 12);

    // 3. Re-importing native design allocates new unique ID; house layout is rejected.
    let native_path = repo.root().join(format!("{}.json", d1.id.as_str()));
    let d3 = repo.import_design_file(&native_path, &cat, 7_000).unwrap();
    assert_ne!(d3.id, d1.id);
    assert_ne!(d3.id, PresetId::default());
    let house_src = dir.join("house.json");
    std::fs::write(
        &house_src,
        r#"{"houseSize":"Small","interiorFurniture":[]}"#,
    )
    .unwrap();
    assert!(repo.import_design_file(&house_src, &cat, 8_000).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rmp_custom_design_drop_in_auto_recognizes_without_mutating_source() {
    use crate::editor::designs::DesignRepository;

    let cat = custom_design_catalog();
    let dir = unique_temp_dir("rmp_custom_dropin");
    let repo = DesignRepository::open(&dir);
    std::fs::create_dir_all(repo.root()).unwrap();

    let drop_a = repo.root().join("Garden upon stair.json");
    let raw_a = encode_utf16_le_bom(
        &json!({
            "itemId": 28901,
            "transform": { "location": [100.0, 100.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
            "properties": { "designName": "Garden upon stair", "scale": 100 },
            "attachments": []
        })
        .to_string(),
    );
    std::fs::write(&drop_a, &raw_a).unwrap();

    let drop_b = repo.root().join("Open_Window.json");
    let raw_b = json!({
        "itemId": 31002,
        "transform": { "location": [50.0, 50.0, 100.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
        "properties": [{"key": "DesignName", "value": "Vanzel Open Window"}, {"key": "Scale", "value": "100"}],
        "attachments": []
    })
    .to_string()
    .into_bytes();
    std::fs::write(&drop_b, &raw_b).unwrap();

    let list = repo.list_with_catalog(Some(ZoneScope::Interior), Some(&cat));
    assert_eq!(list.len(), 2);
    let a_summary = list
        .iter()
        .find(|s| s.name == "Garden upon stair")
        .expect("dropped UTF-16LE RMP design listed");
    let b_summary = list
        .iter()
        .find(|s| s.name == "Vanzel Open Window")
        .expect("dropped legacy RMP design listed");

    // Source files stay byte-identical when listed or loaded.
    let loaded_a = repo.load_with_catalog(&a_summary.id, Some(&cat)).unwrap();
    assert_eq!(loaded_a.items.len(), 1);
    assert_eq!(std::fs::read(&drop_a).unwrap(), raw_a);
    assert_eq!(std::fs::read(&drop_b).unwrap(), raw_b);

    // Renaming migrates dropped file into native `<id>.json` and removes old filename; delete cleans up.
    repo.rename_with_catalog(&a_summary.id, "Renamed Garden", Some(&cat), 90)
        .unwrap();
    assert!(!drop_a.exists());
    assert!(
        repo.root()
            .join(format!("{}.json", a_summary.id.as_str()))
            .exists()
    );
    repo.delete(&b_summary.id).unwrap();
    assert!(!drop_b.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remakeplace_reexport_overrides_stale_root_mirage_prism_metadata() {
    use super::fold_text;
    use crate::catalog::types::{FixtureEntry, FixtureSlotKind, StainEntry};
    use crate::editor::document::{
        ExteriorSection, ObjectGroup, PlacedObject, PresetDocument, PresetId, Transform3D,
    };
    use crate::housing_scene::ids::GroupId;

    let mut cat = catalog();
    cat.stains.push(StainEntry {
        id: 5,
        shade: 1,
        sub_order: 1,
        item_id: 5729,
        srgb: [0x11, 0x22, 0x33],
        linear_rgb: [0.01, 0.02, 0.03],
        is_metallic: false,
        is_housing_applicable: true,
        name: "Test Blue".to_owned(),
        alias_name: String::new(),
        name_folded: fold_text("Test Blue"),
        alias_folded: String::new(),
        chosung: String::new(),
    });
    for (domain, kind, id, item_id, name) in [
        (
            ZoneScope::Interior,
            FixtureSlotKind::InteriorWall,
            10,
            1001,
            "Old Wall",
        ),
        (
            ZoneScope::Interior,
            FixtureSlotKind::InteriorWall,
            11,
            1002,
            "New Wall",
        ),
        (
            ZoneScope::Exterior,
            FixtureSlotKind::Roof,
            20,
            2001,
            "Old Roof",
        ),
        (
            ZoneScope::Exterior,
            FixtureSlotKind::Roof,
            21,
            2002,
            "New Roof",
        ),
    ] {
        cat.fixtures.push(FixtureEntry {
            domain,
            kind,
            fixture_id: id,
            item_id,
            plot_size: None,
            united_part_ids: None,
            dye_count: 1,
            icon_id: 0,
            name: name.to_owned(),
            alias_name: String::new(),
            name_folded: fold_text(name),
            alias_folded: String::new(),
            chosung: String::new(),
        });
    }

    let mut doc = PresetDocument::new_blank(
        PresetId::new("rmp-reconcile").unwrap(),
        "Rmp Reconcile".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        1_700_000_000,
    );
    doc.shell.renovation_row_id = 5;
    doc.atmosphere.light_level = 1;
    doc.interior.fixtures.ground_walls = 10;
    doc.interior.groups.push(ObjectGroup {
        id: GroupId::new(1).unwrap(),
        name: "Group 1".to_owned(),
        ..ObjectGroup::default()
    });
    doc.next_group_id = 2;
    let gid = doc.interior.groups[0].id;
    let oid = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: oid,
        catalog_id: 1,
        item_id: 101,
        transform: Transform3D {
            pos: [1.0, 0.0, 2.0],
            rotation_rad: 0.0,
        },
        stain: 5,
        group_id: Some(gid),
        ..PlacedObject::default()
    });
    let mut ext = ExteriorSection::default();
    ext.fixtures.roof_id = 20;
    doc.exterior = Some(ext);

    // 1. Native round-trip stays 100% lossless with or without catalog.
    let encoded_native = encode_preset_json(&doc, Some(&cat)).unwrap();
    assert_eq!(
        decode_preset_json(&encoded_native, None, Some(&cat)).unwrap(),
        doc
    );
    assert_eq!(
        decode_preset_json(&encoded_native, None, None).unwrap(),
        doc
    );

    // 2. Simulate ReMakePlacePlugin ExportLayout: keeps root properties.miragePrism, strips item miragePrism, edits layout.
    let mut val: Value = serde_json::from_str(&encoded_native).unwrap();
    val["houseSize"] = json!("Medium");
    val["lightLevel"] = json!(0.2);
    val["properties"]["entranceLayout"] = json!("Right");
    val["interiorFixture"] = json!([
        {"type": "District", "name": "Shirogane", "level": "", "itemId": 0},
        {"type": "Wall", "name": "New Wall", "level": "Ground Floor", "itemId": 1002}
    ]);
    val["exteriorFixture"] = json!([
        {"type": "Roof", "name": "New Roof", "level": "", "itemId": 2002}
    ]);
    let item_obj = val["interiorFurniture"][0].as_object_mut().unwrap();
    item_obj["transform"]["location"] = json!([4.0, 5.0, 1.0]);
    let props = item_obj["properties"].as_object_mut().unwrap();
    props.remove("miragePrism");
    props.insert("color".to_owned(), json!(""));

    let imported = decode_preset_json(&val.to_string(), None, Some(&cat)).unwrap();
    assert_eq!(imported.shell.size, HouseSize::Medium);
    assert_eq!(imported.shell.district, HousingDistrict::Shirogane);
    assert_eq!(imported.shell.renovation_row_id, 0);
    assert_eq!(imported.atmosphere.light_level, 4);
    assert_eq!(imported.interior.fixtures.ground_walls, 11);
    assert!(imported.interior.groups.is_empty());
    assert_eq!(imported.exterior.as_ref().unwrap().fixtures.roof_id, 21);
    assert_eq!(
        imported.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::FrontRight
    );
    assert_eq!(
        imported.interior.furniture[0].transform.pos,
        [4.0, 1.0, 5.0]
    );
    assert_eq!(imported.interior.furniture[0].stain, 0);
}

#[test]
fn is_open_property_roundtrips_for_doors_and_consumed_is_ignored() {
    use crate::catalog::types::{SgbSwitchSpec, SwitchPolarity};
    use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};

    let mut door = make_furniture(FurnitureSpec {
        catalog_id: 20,
        item_id: 20739,
        name: "Paper Partition",
        category: PlacementCategory::Floor,
        alias: "",
        special: SpecialBehavior::None,
        dye_count: 1,
        sort_key: 1,
    });
    door.sgb_switch = SgbSwitchSpec {
        alt_count: 1,
        alt_states: [1, 0, 0, 0, 0, 0, 0, 0],
        polarity: SwitchPolarity::ClosedToOpen,
    };
    let cat = HousingCatalog::from_furniture_and_pile_limits(vec![door], vec![]);

    let mut doc = PresetDocument::new_blank(
        PresetId::new("door-open-test").unwrap(),
        "Door Test".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        0,
    );
    let open_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: open_id,
        catalog_id: 20,
        item_id: 20739,
        transform: Transform3D::default(),
        sgb_state: 1,
        ..PlacedObject::default()
    });
    let closed_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: closed_id,
        catalog_id: 20,
        item_id: 20739,
        transform: Transform3D::default(),
        sgb_state: 0,
        ..PlacedObject::default()
    });

    let exported = encode_preset_json(&doc, Some(&cat)).unwrap();
    let val: Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(
        val["interiorFurniture"][0]["properties"]["isOpen"],
        json!(true)
    );
    assert!(
        val["interiorFurniture"][1]["properties"]
            .get("isOpen")
            .is_none()
    );
    assert!(
        val["interiorFurniture"][0]["properties"]
            .get("consumed")
            .is_none()
    );

    // External MakePlace item with isOpen=true and consumed=true: isOpen opens door, consumed is ignored.
    let ext_raw = json!({
        "houseSize": "Small",
        "interiorFurniture": [
            {"itemId": 20739, "properties": {"isOpen": true, "consumed": true}},
            {"itemId": 20739, "properties": {"consumed": true}}
        ]
    })
    .to_string();
    let ext_doc = decode_preset_json(&ext_raw, None, Some(&cat)).unwrap();
    assert_eq!(ext_doc.interior.furniture[0].sgb_state, 1);
    assert_eq!(ext_doc.interior.furniture[1].sgb_state, 0);

    // External override sets isOpen=false over stale miragePrism.sgb_state=1.
    let mut overridden = val.clone();
    overridden["interiorFurniture"][0]["properties"]["isOpen"] = json!(false);
    let overridden_doc = decode_preset_json(&overridden.to_string(), None, Some(&cat)).unwrap();
    assert_eq!(overridden_doc.interior.furniture[0].sgb_state, 0);
}
