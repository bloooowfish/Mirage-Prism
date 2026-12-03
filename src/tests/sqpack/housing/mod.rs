mod collision;
mod exterior_and_ward;
mod fixtures_and_aquarium;
mod helpers;
mod lighting_and_estate;
mod makeplace_interchange;

#[test]
#[ignore = "requires MIRAGE_MAKEPLACE_SAVES and an installed game catalog"]
fn sqpack_installed_makeplace_library_resolves_without_writes() {
    use crate::assets::GameAssets;
    use crate::catalog::HousingCatalog;
    use crate::editor::makeplace::PresetInput;
    use crate::housing_scene::ids::ZoneScope;
    use std::{fs, path::PathBuf};
    let dir = PathBuf::from(
        std::env::var_os("MIRAGE_MAKEPLACE_SAVES").expect("set MIRAGE_MAKEPLACE_SAVES"),
    );
    let assets = GameAssets::open(crate::tests::fixtures::game_dir()).unwrap();
    let cat = HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).unwrap();
    let mut paths = vec![dir];
    let mut counts = [0; 2];
    let mut objects = [0; 2];
    let mut failures = Vec::new();
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(fs::read_dir(path).unwrap().map(|p| p.unwrap().path()));
            continue;
        }
        let index = match path.extension().and_then(|ext| ext.to_str()) {
            Some("json") => 0,
            Some("backup") => 1,
            _ => continue,
        };
        counts[index] += 1;
        let input = PresetInput::read(&path).unwrap();
        let (_, _, inside, outside) = input.metadata().unwrap();
        match input.resolve(Some(&cat)) {
            Ok(doc) => {
                let furnishings = doc
                    .scope_objects(ZoneScope::Interior)
                    .iter()
                    .chain(doc.scope_objects(ZoneScope::Exterior));
                assert!(
                    furnishings.clone().all(|item| item.catalog_id != 0),
                    "{}",
                    path.display()
                );
                assert_eq!(furnishings.count(), inside + outside, "{}", path.display());
                objects[index] += inside + outside;
            }
            Err(err) => failures.push(format!("{}: {err:#}", path.display())),
        }
    }
    eprintln!("MakePlace library: JSON/backups {counts:?}, resolved objects {objects:?}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(counts[0] > 0);
}

#[test]
#[ignore = "requires MIRAGE_MAKEPLACE_CUSTOM and an installed game catalog"]
fn sqpack_installed_makeplace_custom_designs_resolve_without_writes() {
    use crate::assets::GameAssets;
    use crate::catalog::HousingCatalog;
    use crate::editor::document::PresetId;
    use crate::editor::interchange::read_preset_json_file;
    use crate::editor::makeplace::{decode_rmp_custom_design_value, is_rmp_custom_design_root};
    use std::{fs, path::PathBuf};

    let dir = PathBuf::from(
        std::env::var_os("MIRAGE_MAKEPLACE_CUSTOM").expect("set MIRAGE_MAKEPLACE_CUSTOM"),
    );
    let assets = GameAssets::open(crate::tests::fixtures::game_dir()).unwrap();
    let cat = HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).unwrap();
    let mut count = 0usize;
    let mut total_items = 0usize;
    let mut failures = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        count += 1;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design");
        let parsed = read_preset_json_file(&path)
            .and_then(|raw| Ok(serde_json::from_str::<serde_json::Value>(&raw)?));
        match parsed {
            Ok(root) if root.as_object().is_some_and(is_rmp_custom_design_root) => {
                match decode_rmp_custom_design_value(
                    &root,
                    PresetId::from_name_slug(stem, None),
                    stem,
                    1,
                    &cat,
                ) {
                    Ok(design) => total_items += design.items.len(),
                    Err(err) => failures.push(format!("{}: {err:#}", path.display())),
                }
            }
            Ok(_) => failures.push(format!(
                "{}: not recognized as RMP custom design",
                path.display()
            )),
            Err(err) => failures.push(format!("{}: {err:#}", path.display())),
        }
    }
    eprintln!("MakePlace Custom designs: files={count}, resolved items={total_items}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(count > 0);
}
