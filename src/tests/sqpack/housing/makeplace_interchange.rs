use super::helpers::open_retail_assets;
use crate::assets::GameAssets;
use crate::scene::Scene;

#[test]
fn sqpack_makeplace_json_roundtrip_with_real_catalog() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::FixtureSlotKind;
    use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
    use crate::editor::interchange::{decode_preset_json, encode_preset_json};
    use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

    let assets = open_retail_assets();
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let indoor_entry = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Interior && f.item_id > 0 && f.dye_count > 0)
        .expect("dyeable indoor item");
    let stain_entry = catalog
        .stains
        .iter()
        .find(|s| s.id > 0 && s.is_housing_applicable)
        .expect("housing stain");
    let mat_choice = catalog
        .material_choices
        .iter()
        .find(|m| m.item_id > 0)
        .expect("material choice");
    let roof_fix = catalog
        .fixtures_by_kind(FixtureSlotKind::Roof)
        .find(|f| f.item_id > 0)
        .expect("roof fixture");

    let mut doc = PresetDocument::new_blank(
        PresetId::new("sqpack-mp-rt").unwrap(),
        "SqPack MP Roundtrip".to_owned(),
        HouseSize::Large,
        HousingDistrict::Shirogane,
        1_700_500_000,
    );
    let obj_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: obj_id,
        catalog_id: indoor_entry.catalog_id,
        item_id: indoor_entry.item_id,
        transform: Transform3D {
            pos: [2.5, 1.25, -4.0],
            rotation_rad: -0.9,
        },
        stain: stain_entry.id,
        material_item_key: mat_choice.vase_flower_row_id,
        ..PlacedObject::default()
    });
    let ext = doc.exterior.get_or_insert_with(Default::default);
    ext.fixtures.roof_id = roof_fix.fixture_id;

    let encoded = encode_preset_json(&doc, Some(&catalog)).expect("encode MP JSON");
    let mut stripped: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    stripped["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");
    stripped["interiorFurniture"][0]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");

    let reimported = decode_preset_json(
        &stripped.to_string(),
        Some("SqPack MP Stripped"),
        Some(&catalog),
    )
    .expect("reimport stripped MP JSON");

    assert_eq!(reimported.shell.size, HouseSize::Large);
    assert_eq!(reimported.shell.district, HousingDistrict::Shirogane);
    assert_eq!(reimported.interior.furniture.len(), 1);
    let recovered = &reimported.interior.furniture[0];
    assert_eq!(recovered.catalog_id, indoor_entry.catalog_id);
    assert_eq!(recovered.item_id, indoor_entry.item_id);
    assert_eq!(recovered.stain, stain_entry.id);
    assert_eq!(recovered.material_item_key, mat_choice.vase_flower_row_id);
    assert!(
        (recovered.transform.pos[0] - 2.5).abs() < 1e-4
            && (recovered.transform.pos[1] - 1.25).abs() < 1e-4
            && (recovered.transform.pos[2] - (-4.0)).abs() < 1e-4
    );
    assert!((recovered.transform.rotation_rad - (-0.9)).abs() < 1e-3);
    assert_eq!(
        reimported.exterior.as_ref().unwrap().fixtures.roof_id,
        roof_fix.fixture_id
    );
}

#[test]
fn sqpack_remakeplace_partial_exterior_and_stargazing_deck_diagnostics() {
    use crate::catalog::HousingCatalog;
    use crate::editor::interchange::decode_preset_json;
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorFixtureKind, FixtureSlot, HouseSize, SceneOwner, ZoneScope,
    };

    let mut assets = open_retail_assets();
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let partial_json = r#"{
        "houseSize": "Medium",
        "interiorScale": 100.0,
        "exteriorScale": 1.0,
        "interiorFixture": [{ "type": "District", "name": "Mist", "level": "", "itemId": 0 }],
        "exteriorFixture": [
            { "type": "Door", "name": "Hingan Door (Mokuzo)", "level": "", "itemId": 20701, "color": "" },
            { "type": "Window", "name": "Hingan Oblong Window", "level": "", "itemId": 20698, "color": "" }
        ],
        "interiorFurniture": [],
        "exteriorFurniture": [
            { "name": "Stargazing Deck", "itemId": 41832, "transform": { "location": [-15.68, 12.21, -0.56], "rotation": [0, 0, -0.7071067, 0.7071068], "scale": [1, 1, 1] }, "properties": {}, "attachments": [] }
        ],
        "properties": { "entranceLayout": "Center" }
    }"#;
    let mut partial_doc =
        decode_preset_json(partial_json, Some("PartialExt"), Some(&catalog)).expect("decode");
    let ext = partial_doc.exterior.as_ref().expect("exterior");
    assert!(ext.fixtures.roof_id > 0, "default Mist roof missing");
    assert!(ext.fixtures.walls_id > 0, "default Mist walls missing");
    assert!(ext.fixtures.door_id > 0, "Hingan Door missing");
    assert!(ext.fixtures.windows_id > 0, "Hingan Window missing");

    partial_doc.shell.active_scope = ZoneScope::Exterior;
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&partial_doc))
            .expect("build exterior scene");
    for expected_kind in [
        ExteriorFixtureKind::Roof,
        ExteriorFixtureKind::Wall,
        ExteriorFixtureKind::Fence,
    ] {
        let slot = SceneOwner::Fixture(FixtureSlot::Exterior(expected_kind)).to_owner_tag();
        assert!(scene.draw_items.iter().any(|d| d.owner == slot));
    }

    let united_json = r#"{
        "houseSize": "Large",
        "interiorFixture": [{ "type": "District", "name": "Minimalist", "level": "", "itemId": 0 }],
        "exteriorFixture": [{ "type": "Exterior Wall", "name": "Large Cafe Walls", "level": "", "itemId": 35814, "color": "AC5F58FF" }],
        "interiorFurniture": [],
        "exteriorFurniture": []
    }"#;
    let united_doc = decode_preset_json(united_json, Some("United"), Some(&catalog)).unwrap();
    let united_ext = &united_doc.exterior.as_ref().unwrap().fixtures;
    assert!(
        catalog
            .active_united_exterior(united_ext, HouseSize::Large)
            .is_some()
    );
    assert!(
        ExteriorFixtureKind::ALL
            .iter()
            .all(|&k| united_ext.part_stain(k) == united_ext.walls_stain
                && united_ext.walls_stain > 0)
    );

    let empty_ext_united = r#"{
        "houseSize": "Large",
        "interiorFixture": [
            { "type": "Door", "name": "", "level": "Ground Floor", "itemId": 41812 },
            { "type": "Window", "name": "", "level": "Ground Floor", "itemId": 41812 }
        ],
        "exteriorFixture": [],
        "interiorFurniture": [],
        "exteriorFurniture": []
    }"#;
    let fallback_doc =
        decode_preset_json(empty_ext_united, Some("FallbackUnited"), Some(&catalog)).unwrap();
    assert!(
        catalog
            .active_united_exterior(
                &fallback_doc.exterior.as_ref().unwrap().fixtures,
                HouseSize::Large
            )
            .is_some()
    );

    assert_stargazing_deck_exterior_collision(&mut assets, &catalog, &scene);
}

fn assert_stargazing_deck_exterior_collision(
    assets: &mut GameAssets,
    catalog: &crate::catalog::HousingCatalog,
    scene: &Scene,
) {
    use crate::catalog::types::PlacementCategory;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{HouseSize, ZoneScope};
    use glam::Vec3;
    use std::collections::HashMap;

    let housing =
        crate::housing_assets::HousingAssetTables::load(assets).expect("load housing asset tables");
    let mut cache: HashMap<String, crate::scene::MdlQuickMeta> = HashMap::new();
    let cid = catalog
        .furniture_by_item_id(ZoneScope::Exterior, 41832)
        .unwrap()
        .catalog_id;
    let stargazing_r = crate::housing_scene::resolve_retail_collision_radius(
        assets,
        &housing,
        &mut cache,
        ZoneScope::Exterior,
        cid,
    )
    .expect("Stargazing Deck collision radius");
    assert!((stargazing_r - 2.5).abs() < 1e-3);
    assert!(
        scene
            .shell_collision
            .contains_in_plot_range(Vec3::new(-15.68, -0.56, 12.21))
    );
    let inside_deck = ShellCollisionCheckInput {
        pos: Vec3::new(-15.68, -0.56, 12.21),
        yaw_rad: 0.0,
        scope: ZoneScope::Exterior,
        size: HouseSize::Medium,
        category: PlacementCategory::OutdoorFurnishing,
        radius: stargazing_r,
    };
    assert_eq!(
        check_shell_fixture_collision(inside_deck, &scene.shell_collision),
        ShellCollisionStatus::Ok
    );

    let oob_deck = ShellCollisionCheckInput {
        pos: Vec3::new(-17.0, -0.56, 12.21),
        ..inside_deck
    };
    assert_eq!(
        check_shell_fixture_collision(oob_deck, &scene.shell_collision),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped = resolve_forced_shell_snap(oob_deck, &scene.shell_collision, None)
        .expect("out-of-bounds Stargazing Deck should snap to MapRange edge");
    assert!((snapped.pos[1] - (-0.56)).abs() < 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped.pos),
                ..oob_deck
            },
            &scene.shell_collision
        ),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn sqpack_mirage_prism_export_is_rmp_compatible_without_extension_metadata() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::FixtureSlotKind;
    use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
    use crate::editor::interchange::decode_preset_json;
    use crate::editor::repo::{PresetMetadataPatch, PresetRepository};
    use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};

    let assets = open_retail_assets();
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let indoor = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Interior && f.item_id > 0 && f.dye_count > 0)
        .expect("indoor dyeable furniture");
    let outdoor = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Exterior && f.item_id > 0 && f.dye_count > 0)
        .expect("outdoor dyeable furniture");
    let stain = catalog
        .stains
        .iter()
        .find(|s| s.id > 0 && s.is_housing_applicable)
        .expect("housing stain");
    let united = catalog
        .fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| u.plot_size == Some(1) && u.united_part_ids.is_some_and(|p| p[2] > 0 && p[3] > 0))
        .expect("medium united exterior");
    let united_parts = united.united_part_ids.unwrap();

    let mut doc = PresetDocument::new_blank(
        PresetId::new("rmp-compat-src").unwrap(),
        "RMP Compat Source".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        1_700_600_000,
    );
    doc.atmosphere.light_level = 2;
    doc.shell.renovation_row_id = 17;
    doc.interior.fixtures.renovation_row_id = 17;
    doc.interior.fixtures.window_style = united_parts[2] as u16;
    doc.interior.fixtures.door_style = united_parts[3] as u16;
    let oid_in = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: oid_in,
        catalog_id: indoor.catalog_id,
        item_id: indoor.item_id,
        transform: Transform3D {
            pos: [1.5, 0.5, -2.0],
            rotation_rad: 0.75,
        },
        stain: stain.id,
        ..PlacedObject::default()
    });
    let oid_out = doc.allocate_object_id();
    let ext = doc.exterior.get_or_insert_with(Default::default);
    ext.entrance = ExteriorEntrance::FrontLeft;
    ext.fixtures.apply_united_parts(united_parts);
    ext.furniture.push(PlacedObject {
        id: oid_out,
        catalog_id: outdoor.catalog_id,
        item_id: outdoor.item_id,
        transform: Transform3D {
            pos: [4.0, 0.0, 3.0],
            rotation_rad: -0.5,
        },
        stain: stain.id,
        ..PlacedObject::default()
    });

    let tmp_root = std::env::temp_dir().join(format!("mprism_rmp_compat_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    let mut repo = PresetRepository::open(tmp_root.clone()).expect("open temp repo");
    repo.save_with_catalog(&mut doc, Some(&catalog), 1_700_600_001)
        .expect("save preset");
    let dup = repo
        .duplicate_with_catalog(&doc.meta.id, None, Some(&catalog), 1_700_600_002)
        .expect("duplicate with catalog");
    let patch = PresetMetadataPatch {
        name: "RMP Compat Renamed".to_owned(),
        description: String::new(),
        tags: Vec::new(),
    };
    repo.update_metadata_with_catalog(&dup.meta.id, patch, Some(&catalog), 1_700_600_003)
        .expect("rename with catalog");

    let saved_path = tmp_root
        .join("medium")
        .join(format!("{}.json", dup.meta.id.as_str()));
    let raw = std::fs::read_to_string(&saved_path).expect("read saved preset JSON");
    let mut val: serde_json::Value = serde_json::from_str(&raw).expect("parse saved JSON");
    assert!((val["lightLevel"].as_f64().unwrap() - 0.6).abs() < 1e-3);
    assert_eq!(val["properties"]["entranceLayout"].as_str(), Some("Left"));
    val["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");
    for key in ["interiorFurniture", "exteriorFurniture"] {
        for item in val[key].as_array_mut().unwrap() {
            item["properties"]
                .as_object_mut()
                .unwrap()
                .remove("miragePrism");
        }
    }
    for key in ["interiorFixture", "exteriorFixture"] {
        for fix in val[key].as_array().unwrap() {
            assert!(
                !(fix["name"].as_str().unwrap_or("").is_empty() && fix["itemId"] == 0),
                "empty ghost fixture in {key}: {fix}"
            );
        }
    }

    let recovered = decode_preset_json(&val.to_string(), Some("StrippedRMP"), Some(&catalog))
        .expect("decode stripped RMP JSON");
    let _ = std::fs::remove_dir_all(&tmp_root);

    assert_eq!(recovered.atmosphere.light_level, 2);
    assert_eq!(recovered.shell.renovation_row_id, 17);
    assert_eq!(
        recovered.interior.fixtures.window_style,
        united_parts[2] as u16
    );
    assert_eq!(
        recovered.interior.fixtures.door_style,
        united_parts[3] as u16
    );
    assert_eq!(
        recovered.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::FrontLeft
    );
    assert_eq!(recovered.interior.furniture.len(), 1);
    assert_eq!(recovered.exterior.as_ref().unwrap().furniture.len(), 1);
    assert_eq!(
        recovered.interior.furniture[0].catalog_id,
        indoor.catalog_id
    );
    assert_eq!(recovered.interior.furniture[0].stain, stain.id);
    assert_eq!(
        recovered.exterior.as_ref().unwrap().furniture[0].catalog_id,
        outdoor.catalog_id
    );
}
