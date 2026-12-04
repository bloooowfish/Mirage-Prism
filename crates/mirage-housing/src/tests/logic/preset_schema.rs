use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::db::{
    AquariumObjectState, FurnitureObjectData, StoredHouseExterior, StoredHouseInterior,
};
use crate::editor::document::{
    AtmosphereSettings, CameraBookmark, ExteriorSection, ObjectGroup, PRESET_FORMAT_TAG,
    PRESET_SCHEMA_VERSION, PlacedObject, PresetDocument, PresetId, PresetSource, Transform3D,
    normalize_yaw,
};
use crate::housing_scene::ids::{
    ExteriorFixtureKind, FixtureSlot, GroupId, HouseSize, HousingDistrict, ObjectId, SceneOwner,
    ZoneScope,
};
use crate::housing_scene::resolve_shell_territory;

fn sample_placed_object(id: u64, group_id: Option<GroupId>) -> PlacedObject {
    PlacedObject {
        id: ObjectId::new(id).expect("non-zero id"),
        catalog_id: 412,
        item_id: 17_990,
        transform: Transform3D {
            pos: [1.5, 2.25, -3.75],
            rotation_rad: FRAC_PI_2,
        },
        stain: 42,
        material_item_key: 1005,
        sgb_state: 2,
        object_data: FurnitureObjectData {
            aquarium: Some(AquariumObjectState {
                trim_item_id: 16_935,
                water_param: 3,
                fish_item_ids: [4912, 4913, 0, 0],
                fish_params: [1, 2, 0, 0],
            }),
            npc_variant: None,
            values: vec![1, 7],
            param_a: vec![2],
            param_b: vec![3],
            param_c: vec![4],
        },
        group_id,
        locked: true,
        hidden: false,
        vfx_disabled: false,
        label: "Centerpiece".to_owned(),
    }
}

#[test]
fn preset_document_v1_json_round_trip_and_exterior_omission() {
    let id = PresetId::new("cozy-loft_01").unwrap();
    let mut doc = PresetDocument::new_blank(
        id,
        "Cozy Loft".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Shirogane,
        1_700_000_000,
    );
    doc.meta.description = "Warm tatami lounge".to_owned();
    doc.meta.tags = vec!["japanese".to_owned(), "warm".to_owned()];
    doc.meta.source = Some(PresetSource::WorldDb {
        land_ident: 42,
        imported_at_unix: 1_700_000_001,
    });
    doc.shell.renovation_row_id = 11;
    doc.atmosphere = AtmosphereSettings {
        light_level: 3,
        enable_ssao: false,
        eorzea_hour: 18.5,
        weather_id: Some(2),
    };
    doc.interior.fixtures = StoredHouseInterior {
        renovation_row_id: 11,
        window_style: 4,
        window_stain: 15,
        door_style: 7,
        door_stain: 22,
        ground_walls: 101,
        ground_floor: 202,
        ground_chandelier: 303,
        ..StoredHouseInterior::default()
    };
    let gid = doc.allocate_group_id();
    doc.interior.groups.push(ObjectGroup {
        id: gid,
        name: "Aquarium Corner".to_owned(),
        parent_id: None,
        color_rgb: Some([120, 200, 255]),
        locked: false,
        hidden: false,
        collapsed: true,
    });
    let oid = doc.allocate_object_id();
    doc.interior
        .furniture
        .push(sample_placed_object(oid.0.get(), Some(gid)));
    doc.cameras.push(CameraBookmark {
        id: 1,
        name: "Entrance".to_owned(),
        pos: [0.0, 2.0, 6.0],
        yaw_rad: 0.25,
        pitch_rad: -0.15,
        hfov_deg: 75.0,
    });

    let json_no_ext = serde_json::to_string_pretty(&doc).unwrap();
    assert!(
        !json_no_ext.contains("\"exterior\""),
        "exterior: None must be omitted from JSON"
    );
    let mut parsed: PresetDocument = serde_json::from_str(&json_no_ext).unwrap();
    parsed.validate_and_sanitize().unwrap();
    assert_eq!(parsed, doc);

    let yard_oid = doc.allocate_object_id();
    let yard_gid = doc.allocate_group_id();
    doc.exterior = Some(ExteriorSection {
        fixtures: StoredHouseExterior {
            roof_id: 6501,
            walls_id: 6502,
            windows_id: 6503,
            door_id: 6504,
            roof_fixture_id: 6505,
            wall_fixture_id: 6506,
            above_door_banner_id: 6507,
            fence_id: 6508,
            roof_stain: 11,
            walls_stain: 12,
            windows_stain: 13,
            door_stain: 14,
            roof_fixture_stain: 15,
            wall_fixture_stain: 16,
            above_door_banner_stain: 17,
            fence_stain: 18,
        },
        entrance: crate::housing_scene::ids::ExteriorEntrance::FrontCenter,
        surroundings: crate::housing_scene::ids::ExteriorSurroundings::FlatStudio,
        plot_index: Some(29),
        furniture: vec![sample_placed_object(yard_oid.0.get(), Some(yard_gid))],
        groups: vec![ObjectGroup {
            id: yard_gid,
            name: "Garden".to_owned(),
            ..ObjectGroup::default()
        }],
    });

    let json_with_ext = serde_json::to_string_pretty(&doc).unwrap();
    assert!(json_with_ext.contains("\"exterior\""));
    let mut parsed_ext: PresetDocument = serde_json::from_str(&json_with_ext).unwrap();
    parsed_ext.validate_and_sanitize().unwrap();
    assert_eq!(parsed_ext, doc);
}

#[test]
fn unknown_future_fields_are_tolerated_by_serde_default() {
    let raw = r#"{
        "format": "mirage-prism-preset",
        "schema_version": 1,
        "future_root_flag": true,
        "meta": {
            "id": "future-test",
            "name": "Future Preset",
            "future_author_id": "abc-123"
        },
        "shell": {
            "size": "small",
            "district": "empyreum",
            "future_plot_tier": 9
        },
        "atmosphere": {
            "light_level": 2,
            "future_fog_density": 0.42
        },
        "interior": {
            "fixtures": {
                "renovation_row_id": 13,
                "future_stair_style": 5
            },
            "furniture": [{
                "id": 10,
                "catalog_id": 55,
                "item_id": 999,
                "transform": { "pos": [1.0, 0.0, -1.0], "rotation_rad": 0.5, "future_scale": 1.0 },
                "stain": 3,
                "future_dyes": [3, 0]
            }],
            "groups": [{
                "id": 4,
                "name": "G1",
                "future_icon": "star"
            }],
            "future_section_note": "ok"
        },
        "exterior": {
            "fixtures": { "roof_id": 123, "future_lawn": 2 },
            "furniture": [],
            "future_weather_lock": false
        },
        "cameras": [{
            "id": 1,
            "name": "Cam",
            "pos": [0.0, 1.0, 2.0],
            "future_dof": true
        }]
    }"#;

    let mut doc: PresetDocument = serde_json::from_str(raw).unwrap();
    doc.validate_and_sanitize().unwrap();
    assert_eq!(doc.meta.id.as_str(), "future-test");
    assert_eq!(doc.shell.size, HouseSize::Small);
    assert_eq!(doc.shell.district, HousingDistrict::Empyreum);
    assert_eq!(doc.interior.furniture.len(), 1);
    assert_eq!(doc.next_object_id, 11);
    assert_eq!(doc.next_group_id, 5);
    assert!(doc.exterior.is_some());
}

#[test]
fn invalid_schema_version_and_format_tag_are_rejected() {
    let mut zero_ver = PresetDocument {
        schema_version: 0,
        ..PresetDocument::default()
    };
    assert!(zero_ver.validate_and_sanitize().is_err());

    let mut future_ver = PresetDocument {
        schema_version: PRESET_SCHEMA_VERSION + 1,
        ..PresetDocument::default()
    };
    assert!(future_ver.validate_and_sanitize().is_err());

    let mut wrong_fmt = PresetDocument {
        format: "some-other-tool-format".to_owned(),
        ..PresetDocument::default()
    };
    assert!(wrong_fmt.validate_and_sanitize().is_err());

    let mut empty_fmt = PresetDocument {
        format: String::new(),
        ..PresetDocument::default()
    };
    empty_fmt.validate_and_sanitize().unwrap();
    assert_eq!(empty_fmt.format, PRESET_FORMAT_TAG);
}

#[test]
fn nan_inf_and_invalid_ranges_are_sanitized() {
    let dirty_tf = Transform3D {
        pos: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        rotation_rad: f32::NAN,
    };
    let clean_tf = dirty_tf.sanitized();
    assert_eq!(clean_tf.pos, [0.0, 0.0, 0.0]);
    assert_eq!(clean_tf.rotation_rad, 0.0);

    let mut doc = PresetDocument::default();
    doc.meta.name = "   ".to_owned();
    doc.atmosphere.light_level = 99;
    doc.atmosphere.eorzea_hour = f32::NAN;
    doc.cameras.push(CameraBookmark {
        id: 1,
        name: "BadCam".to_owned(),
        pos: [f32::INFINITY, -2.0, f32::NAN],
        yaw_rad: f32::NEG_INFINITY,
        pitch_rad: 5.0,
        hfov_deg: 200.0,
    });
    doc.interior.furniture.push(PlacedObject {
        id: ObjectId::new(7).unwrap(),
        transform: Transform3D {
            pos: [f32::NAN, 1.5, f32::INFINITY],
            rotation_rad: 3.0 * PI,
        },
        group_id: Some(GroupId::new(999).unwrap()),
        ..PlacedObject::default()
    });
    doc.exterior = Some(ExteriorSection {
        furniture: vec![PlacedObject {
            id: ObjectId::new(8).unwrap(),
            transform: Transform3D {
                pos: [f32::NEG_INFINITY, 0.0, 2.0],
                rotation_rad: f32::INFINITY,
            },
            ..PlacedObject::default()
        }],
        ..ExteriorSection::default()
    });

    doc.validate_and_sanitize().unwrap();
    assert_eq!(doc.meta.name, "untitled");
    assert_eq!(doc.atmosphere.light_level, 5);
    assert_eq!(doc.atmosphere.eorzea_hour, 12.0);
    assert_eq!(doc.cameras[0].pos, [0.0, -2.0, 0.0]);
    assert_eq!(doc.cameras[0].yaw_rad, 0.0);
    assert_eq!(doc.cameras[0].pitch_rad, 1.55);
    assert_eq!(doc.cameras[0].hfov_deg, 120.0);
    assert_eq!(doc.interior.furniture[0].transform.pos, [0.0, 1.5, 0.0]);
    assert!((doc.interior.furniture[0].transform.rotation_rad - PI).abs() < 1e-5);
    assert_eq!(doc.interior.furniture[0].group_id, None);
    assert_eq!(
        doc.exterior.as_ref().unwrap().furniture[0].transform.pos,
        [0.0, 0.0, 2.0]
    );
    assert_eq!(
        doc.exterior.as_ref().unwrap().furniture[0]
            .transform
            .rotation_rad,
        0.0
    );
    assert_eq!(doc.next_object_id, 9);

    doc.atmosphere.eorzea_hour = -3.5;
    doc.validate_and_sanitize().unwrap();
    assert!((doc.atmosphere.eorzea_hour - 20.5).abs() < 1e-5);
}

#[test]
fn duplicate_object_and_group_ids_are_rejected_on_validate() {
    let mut dup_obj = PresetDocument::default();
    let id = ObjectId::new(5).unwrap();
    dup_obj.interior.furniture.push(PlacedObject {
        id,
        ..PlacedObject::default()
    });
    dup_obj.interior.furniture.push(PlacedObject {
        id,
        ..PlacedObject::default()
    });
    assert!(dup_obj.validate_and_sanitize().is_err());

    let mut dup_grp = PresetDocument::default();
    let gid = GroupId::new(3).unwrap();
    dup_grp.interior.groups.push(ObjectGroup {
        id: gid,
        ..ObjectGroup::default()
    });
    dup_grp.exterior = Some(ExteriorSection {
        groups: vec![ObjectGroup {
            id: gid,
            ..ObjectGroup::default()
        }],
        ..ExteriorSection::default()
    });
    assert!(dup_grp.validate_and_sanitize().is_err());
}

#[test]
fn normalize_yaw_maps_into_half_open_neg_pi_to_pi() {
    assert_eq!(normalize_yaw(0.0), 0.0);
    let neg_zero = normalize_yaw(-0.0);
    assert_eq!(neg_zero, 0.0);
    assert!(neg_zero.is_sign_positive());

    assert!((normalize_yaw(PI) - PI).abs() < 1e-6);
    assert!((normalize_yaw(-PI) - PI).abs() < 1e-6);
    assert!(normalize_yaw(TAU).abs() < 1e-5);
    assert!(normalize_yaw(-TAU).abs() < 1e-5);
    assert!((normalize_yaw(3.0 * PI).abs() - PI).abs() < 1e-5);
    assert!((normalize_yaw(-3.0 * PI).abs() - PI).abs() < 1e-5);
    assert!((normalize_yaw(PI + 0.5) - (-PI + 0.5)).abs() < 1e-5);
    assert!((normalize_yaw(-PI - 0.5) - (PI - 0.5)).abs() < 1e-5);
    assert_eq!(normalize_yaw(f32::NAN), 0.0);
    assert_eq!(normalize_yaw(f32::INFINITY), 0.0);
    assert_eq!(normalize_yaw(f32::NEG_INFINITY), 0.0);

    for deg in (-720..=720).step_by(15) {
        let wrapped = normalize_yaw((deg as f32).to_radians());
        assert!(
            wrapped > -PI && wrapped <= PI,
            "deg={deg} wrapped to {wrapped}"
        );
    }
}

#[test]
fn preset_id_rejects_traversal_and_invalid_characters() {
    assert!(PresetId::new("a").is_ok());
    assert!(PresetId::new("valid-preset_09").is_ok());
    assert!(PresetId::new(&"x".repeat(64)).is_ok());

    for bad in [
        "",
        &"x".repeat(65),
        "../escape",
        "..\\escape",
        "dir/file",
        "dir\\file",
        "foo..bar",
        "UpperCase",
        "with space",
        "name.mprism.json",
        "한글프리셋",
    ] {
        assert!(
            PresetId::new(bad).is_err(),
            "expected rejection for '{bad}'"
        );
    }

    let raw_traversal = r#"{
        "format": "mirage-prism-preset",
        "schema_version": 1,
        "meta": { "id": "../outside", "name": "Evil" }
    }"#;
    let mut parsed: PresetDocument = serde_json::from_str(raw_traversal).unwrap();
    assert!(parsed.validate_and_sanitize().is_err());

    assert_eq!(
        PresetId::from_name_slug("My Cozy Estate #1!", None).as_str(),
        "my-cozy-estate-1"
    );
    assert_eq!(PresetId::from_name_slug("한글만", None).as_str(), "preset");
    let suffixed = PresetId::from_name_slug(&"a".repeat(80), Some("12345"));
    assert!(suffixed.as_str().len() <= 64);
    assert!(suffixed.as_str().ends_with("-12345"));
}

#[test]
fn house_size_and_district_metadata_match_758_caps() {
    let expected = [
        (HouseSize::Small, "small", 300, 40, false),
        (HouseSize::Medium, "medium", 450, 60, false),
        (HouseSize::Large, "large", 600, 80, false),
        (HouseSize::Apartment, "apartment", 150, 0, true),
        (HouseSize::FcRoom, "fc_room", 150, 0, true),
    ];
    for (size, dir, indoor, outdoor, single_room) in expected {
        assert_eq!(size.dir_name(), dir);
        assert_eq!(HouseSize::from_dir_name(dir), Some(size));
        assert_eq!(size.interior_slot_cap(), indoor);
        assert_eq!(size.exterior_slot_cap(), outdoor);
        assert_eq!(size.is_single_room(), single_room);
    }
    assert_eq!(HouseSize::from_dir_name("mansion"), None);
    assert_eq!(
        HouseSize::UI_ALL,
        [
            HouseSize::Small,
            HouseSize::Medium,
            HouseSize::Large,
            HouseSize::Apartment
        ]
    );
    assert_eq!(HouseSize::FcRoom.canonical_ui(), HouseSize::Apartment);

    for (district, ward) in [
        (HousingDistrict::Mist, 339),
        (HousingDistrict::LavenderBeds, 340),
        (HousingDistrict::Goblet, 341),
        (HousingDistrict::Shirogane, 641),
        (HousingDistrict::Empyreum, 979),
    ] {
        assert_eq!(district.ward_territory_id(), ward);
        assert_eq!(HousingDistrict::from_ward_territory(ward), Some(district));
    }
    assert_eq!(HousingDistrict::from_ward_territory(9999), None);

    let owner_default = SceneOwner::default();
    assert_eq!(owner_default, SceneOwner::Shell);
    let fixture_owner = SceneOwner::Fixture(FixtureSlot::Exterior(ExteriorFixtureKind::Roof));
    let placed_owner = SceneOwner::Placed(ObjectId::new(1).unwrap());
    assert_ne!(fixture_owner, placed_owner);
}

#[test]
fn resolve_shell_territory_covers_renovations_rooms_and_exterior_wards() {
    let reno_table: [(u16, u16); 21] = [
        (1, 282),
        (2, 283),
        (3, 284),
        (4, 342),
        (5, 343),
        (6, 344),
        (7, 345),
        (8, 346),
        (9, 347),
        (10, 649),
        (11, 650),
        (12, 651),
        (13, 980),
        (14, 981),
        (15, 982),
        (16, 1249),
        (17, 1250),
        (18, 1251),
        (19, 1374),
        (20, 1375),
        (21, 1376),
    ];
    for (row_id, expected_tid) in reno_table {
        assert_eq!(
            resolve_shell_territory(
                None,
                ZoneScope::Interior,
                HouseSize::Large,
                HousingDistrict::Mist,
                row_id,
            ),
            expected_tid,
            "renovation {row_id}"
        );
    }

    let district_defaults = [
        (HousingDistrict::Mist, 282, 283, 284, 608, 384, 339),
        (HousingDistrict::LavenderBeds, 342, 343, 344, 609, 385, 340),
        (HousingDistrict::Goblet, 345, 346, 347, 610, 386, 341),
        (HousingDistrict::Shirogane, 649, 650, 651, 655, 652, 641),
        (HousingDistrict::Empyreum, 980, 981, 982, 999, 983, 979),
    ];
    for (district, s, m, l, apt, fc, ward) in district_defaults {
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Interior, HouseSize::Small, district, 0),
            s
        );
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Interior, HouseSize::Medium, district, 0),
            m
        );
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Interior, HouseSize::Large, district, 0),
            l
        );
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Interior, HouseSize::Large, district, 99),
            l
        );
        assert_eq!(
            resolve_shell_territory(
                None,
                ZoneScope::Interior,
                HouseSize::Apartment,
                district,
                18
            ),
            apt
        );
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Interior, HouseSize::FcRoom, district, 18),
            fc
        );
        assert_eq!(
            resolve_shell_territory(None, ZoneScope::Exterior, HouseSize::Large, district, 18),
            ward
        );
        assert_eq!(
            resolve_shell_territory(
                Some(777),
                ZoneScope::Interior,
                HouseSize::Apartment,
                district,
                18
            ),
            777
        );
    }
}
