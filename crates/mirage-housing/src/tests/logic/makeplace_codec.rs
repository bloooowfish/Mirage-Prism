use std::f32::consts::PI;

use serde_json::Value;

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{FixtureEntry, FixtureSlotKind};
use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D, normalize_yaw};
use crate::editor::makeplace::{
    decode_preset_json, encode_makeplace_json, export_interior_fixtures, makeplace_quat_to_yaw,
    mp_house_size_label, parse_mp_renovation_row, yaw_to_makeplace_quat,
};
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};

#[test]
fn makeplace_quaternion_and_coordinate_roundtrip_match_plugin_convention() {
    for yaw in [0.0f32, 0.35, -0.75, PI * 0.5, -PI * 0.5, PI, -2.35] {
        let q = yaw_to_makeplace_quat(yaw);
        let recovered = makeplace_quat_to_yaw(q);
        let expected = normalize_yaw(yaw);
        let diff = normalize_yaw(recovered - expected).abs();
        assert!(
            diff < 1e-4,
            "yaw roundtrip mismatch for {yaw}: expected={expected}, got={recovered}"
        );
    }
}

#[test]
fn encode_makeplace_contains_plugin_fields_and_roundtrips_losslessly() {
    let id = PresetId::new("mp-test").unwrap();
    let mut doc = PresetDocument::new_blank(
        id,
        "Sample MakePlace".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Shirogane,
        1_700_000_000,
    );
    doc.shell.renovation_row_id = 5;
    doc.atmosphere.weather_id = Some(7);
    doc.atmosphere.eorzea_hour = 17.5;
    let obj_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: obj_id,
        catalog_id: 255,
        item_id: 20255,
        transform: Transform3D {
            pos: [1.5, 2.25, -3.5],
            rotation_rad: 1.25,
        },
        stain: 42,
        sgb_state: 2,
        label: "Reading Lamp".to_owned(),
        ..PlacedObject::default()
    });

    let json = encode_makeplace_json(&doc, None).unwrap();
    let val: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["houseSize"], "Medium");
    assert_eq!(val["interiorScale"], 1.0);
    assert_eq!(val["exteriorScale"], 1.0);
    assert!(val["playerTransform"].is_object());
    assert!(val["interiorFixture"].is_array());
    assert!(val["exteriorFixture"].is_array());
    assert!(val["exteriorFurniture"].is_array());
    assert_eq!(val["interiorFurniture"][0]["itemId"], 20255);
    assert_eq!(val["interiorFurniture"][0]["transform"]["location"][0], 1.5);
    assert_eq!(
        val["interiorFurniture"][0]["transform"]["location"][1],
        -3.5
    );
    assert_eq!(
        val["interiorFurniture"][0]["transform"]["location"][2],
        2.25
    );

    let decoded = decode_preset_json(&json, None, None).unwrap();
    assert_eq!(decoded, doc);
}

#[test]
fn minimalist_and_dark_minimalist_district_map_to_renovation_rows() {
    for (size, expected_min, expected_dark) in [
        (HouseSize::Small, 16u16, 19u16),
        (HouseSize::Medium, 17u16, 20u16),
        (HouseSize::Large, 18u16, 21u16),
    ] {
        let size_label = mp_house_size_label(size);
        for (district_name, expected_row) in [
            ("Minimalist", expected_min),
            ("Dark Minimalist", expected_dark),
        ] {
            let raw = format!(
                r#"{{"houseSize":"{size_label}","interiorFixture":[{{"type":"District","name":"{district_name}","level":"","itemId":0}}]}}"#
            );
            let doc = decode_preset_json(
                &raw,
                Some("RenTest"),
                Some(&HousingCatalog::from_furniture_and_pile_limits(
                    vec![],
                    vec![],
                )),
            )
            .unwrap();
            assert_eq!(doc.shell.renovation_row_id, expected_row);
            assert_eq!(doc.interior.fixtures.renovation_row_id, expected_row);
        }
    }
    assert_eq!(
        parse_mp_renovation_row("Minimalist", HouseSize::Apartment),
        None
    );
}

#[test]
fn light_level_and_entrance_layout_roundtrip_with_rmp_float_scale() {
    let raw_rmp = r#"{
        "lightLevel": 0.6,
        "houseSize": "Medium",
        "interiorFixture": [{"type": "District", "name": "Minimalist", "level": "", "itemId": 0}],
        "exteriorFixture": [],
        "interiorFurniture": [],
        "exteriorFurniture": [],
        "properties": {"entranceLayout": "Far Right"}
    }"#;
    let doc = decode_preset_json(
        raw_rmp,
        Some("RmpScale"),
        Some(&HousingCatalog::from_furniture_and_pile_limits(
            vec![],
            vec![],
        )),
    )
    .expect("decode float light");
    assert_eq!(doc.atmosphere.light_level, 2);
    assert_eq!(doc.shell.renovation_row_id, 17);
    assert_eq!(
        doc.exterior.as_ref().map(|e| e.entrance),
        Some(ExteriorEntrance::FrontFarRight)
    );

    let exported = encode_makeplace_json(&doc, None).expect("encode MP JSON");
    let val: Value = serde_json::from_str(&exported).expect("parse exported JSON");
    let light = val["lightLevel"].as_f64().expect("float lightLevel");
    assert!((light - 0.6).abs() < 1e-3);
    assert_eq!(
        val["properties"]["entranceLayout"].as_str(),
        Some("Far Right")
    );
    let district = val["interiorFixture"]
        .as_array()
        .and_then(|arr| arr.iter().find(|f| f["type"] == "District"))
        .and_then(|f| f["name"].as_str());
    assert_eq!(district, Some("Minimalist"));
}

#[test]
fn yaw_to_makeplace_quat_eliminates_negative_zero() {
    for yaw in [0.0f32, -0.0, PI, -PI] {
        let q = yaw_to_makeplace_quat(yaw);
        for c in q {
            if c == 0.0 {
                assert!(
                    !c.is_sign_negative(),
                    "negative zero in {q:?} for yaw={yaw}"
                );
            }
        }
    }
    let doc = PresetDocument::new_blank(
        PresetId::new("zero-quat").unwrap(),
        "Zero Quat".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        0,
    );
    let mut doc = doc;
    let obj_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: obj_id,
        catalog_id: 1,
        item_id: 101,
        transform: Transform3D {
            pos: [0.0; 3],
            rotation_rad: PI,
        },
        ..PlacedObject::default()
    });
    let json = encode_makeplace_json(&doc, None).unwrap();
    assert!(!json.contains("-0.0,"), "unexpected -0.0 in JSON:\n{json}");
    assert!(!json.contains("-0.0\n"), "unexpected -0.0 in JSON:\n{json}");
}

#[test]
fn interior_fixtures_emit_expected_rmp_levels() {
    let mut cat = HousingCatalog::from_furniture_and_pile_limits(vec![], vec![]);
    for (kind, id, item_id, name) in [
        (FixtureSlotKind::InteriorWall, 10, 1001, "Test Wall"),
        (FixtureSlotKind::InteriorFloor, 20, 1002, "Test Floor"),
        (FixtureSlotKind::Chandelier, 30, 1003, "Test Light"),
        (FixtureSlotKind::InteriorWindow, 40, 1004, "Test Window"),
        (FixtureSlotKind::InteriorDoor, 50, 1005, "Test Door"),
    ] {
        cat.fixtures.push(FixtureEntry {
            domain: ZoneScope::Interior,
            kind,
            fixture_id: id,
            item_id,
            plot_size: None,
            united_part_ids: None,
            dye_count: 0,
            icon_id: 0,
            name: name.to_owned(),
            alias_name: String::new(),
            name_folded: fold_text(name),
            alias_folded: String::new(),
            chosung: String::new(),
        });
    }

    let mut apt = PresetDocument::new_blank(
        PresetId::new("apt-fix").unwrap(),
        "Apt".to_owned(),
        HouseSize::Apartment,
        HousingDistrict::Mist,
        0,
    );
    apt.interior.fixtures.ground_walls = 10;
    apt.interior.fixtures.ground_floor = 20;
    apt.interior.fixtures.ground_chandelier = 30;
    let apt_fx = export_interior_fixtures(&apt, Some(&cat));
    for kind in ["Wall", "Floor", "Light"] {
        let f = apt_fx.iter().find(|x| x.kind == kind).expect(kind);
        assert_eq!(f.level, "Ground Floor", "Apartment {kind}");
    }

    let mut med = PresetDocument::new_blank(
        PresetId::new("med-fix").unwrap(),
        "Med".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        0,
    );
    med.interior.fixtures.window_style = 40;
    med.interior.fixtures.door_style = 50;
    let med_fx = export_interior_fixtures(&med, Some(&cat));
    for kind in ["Window", "Door"] {
        let f = med_fx.iter().find(|x| x.kind == kind).expect(kind);
        assert_eq!(f.level, "Main", "Medium {kind}");
    }
}
