use super::{FurnitureSpec, PlacementCategory, SpecialBehavior, make_furniture};
use crate::catalog::HousingCatalog;
use crate::editor::interchange::{decode_preset_json, encode_preset_json};
use crate::scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};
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
    use crate::tests::logic::preset_repo::TempDir;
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

    let f0 = &doc.interior.furniture[0];
    assert_eq!(f0.item_id, 28901);
    assert!((f0.transform.pos[0] - 1.5).abs() < 1e-4);
    assert!((f0.transform.pos[1] - 3.0).abs() < 1e-4);
    assert!((f0.transform.pos[2] - (-2.5)).abs() < 1e-4);
    assert!((f0.transform.rotation_rad - (-PI * 0.5)).abs() < 1e-3);

    let f1 = &doc.interior.furniture[1];
    assert_eq!(f1.item_id, 31002);
    assert!((f1.transform.pos[0] - (-1.0)).abs() < 1e-4);
    assert!((f1.transform.pos[1] - 0.5).abs() < 1e-4);
    assert!((f1.transform.pos[2] - 2.0).abs() < 1e-4);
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
