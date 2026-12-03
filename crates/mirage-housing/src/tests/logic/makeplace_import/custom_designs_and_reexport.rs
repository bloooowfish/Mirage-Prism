use serde_json::{Value, json};

use super::{FurnitureSpec, PlacementCategory, SpecialBehavior, catalog, make_furniture};
use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::editor::interchange::{decode_preset_json, encode_preset_json};
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};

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
