use super::{FurnitureSpec, PlacementCategory, SpecialBehavior, make_furniture};
use crate::catalog::HousingCatalog;
use crate::editor::interchange::decode_preset_json;
use serde_json::json;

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
