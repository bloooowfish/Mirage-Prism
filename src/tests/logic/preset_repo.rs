use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::editor::document::{PlacedObject, PresetDocument, PresetId, PresetSource};
use crate::editor::repo::{
    PresetMetadataPatch, PresetQuery, PresetRepository, PresetSort, current_unix_seconds,
    resolve_presets_root,
};
use crate::scene::ids::{HouseSize, HousingDistrict, ZoneScope};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let cand = std::env::temp_dir().join(format!(
                "mirage-prism-{prefix}-{}-{seq}",
                std::process::id()
            ));
            match fs::create_dir(&cand) {
                Ok(()) => break cand,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create temp dir {}: {e}", cand.display()),
            }
        };
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resolve_presets_root_follows_cli_env_exe_cwd_precedence() {
    let cli = Path::new("C:/cli/presets");
    let env = Path::new("C:/env/presets");
    let exe = Path::new("C:/app/bin");

    assert_eq!(resolve_presets_root(Some(cli), Some(env), Some(exe)), cli);
    assert_eq!(resolve_presets_root(None, Some(env), Some(exe)), env);
    assert_eq!(
        resolve_presets_root(None, None, Some(exe)),
        exe.join("presets")
    );
    assert_eq!(
        resolve_presets_root(None, None, None),
        PathBuf::from("presets")
    );
    assert!(current_unix_seconds() > 1_700_000_000);
}

#[test]
fn stage2_saved_body_survives_derived_index_write_failure() {
    let tmp = TempDir::new("saved-with-index-warning");
    let root = tmp.path();
    let mut repo = PresetRepository::open(root.to_owned()).unwrap();
    let mut doc = repo
        .create_blank(
            "Saved body".into(),
            HouseSize::Small,
            HousingDistrict::Mist,
            10,
        )
        .unwrap();
    doc.meta.description = "x".repeat("the last explicit save".len());
    let path = repo.save(&mut doc, 11).unwrap();
    let old_stamp = fs::metadata(&path).unwrap().modified().unwrap();
    doc.meta.description = "the last explicit save".into();
    let index = root.join("index.json");
    fs::rename(&index, root.join("old-index")).unwrap();
    fs::create_dir(&index).unwrap();
    let saved = repo.save(&mut doc, 20);
    assert_eq!(
        repo.load(&doc.meta.id).unwrap().meta.description,
        "the last explicit save"
    );
    assert!(
        saved.is_ok(),
        "a committed body must be reported as saved: {saved:?}"
    );
    assert!(
        repo.take_index_warning()
            .is_some_and(|warning| warning.contains("index.json"))
    );
    assert!(repo.take_index_warning().is_none());
    let mut blocked = PresetRepository::open(root.to_owned()).unwrap();
    assert_eq!(
        blocked.get_summary(&doc.meta.id).unwrap().description,
        doc.meta.description
    );
    assert!(blocked.take_index_warning().is_some());
    fs::remove_dir(&index).unwrap();
    fs::rename(root.join("old-index"), &index).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(old_stamp)
        .unwrap();
    let reopened = PresetRepository::open(root.to_owned()).unwrap();
    assert_eq!(
        reopened.get_summary(&doc.meta.id).unwrap().description,
        doc.meta.description
    );
}

#[test]
fn stage2_autosave_after_reopen_preserves_the_offered_snapshot() {
    let tmp = TempDir::new("two-autosave-generations");
    let root = tmp.path();
    let mut repo = PresetRepository::open(root.to_owned()).unwrap();
    let mut draft = repo
        .create_blank(
            "Recovery".into(),
            HouseSize::Small,
            HousingDistrict::Mist,
            10,
        )
        .unwrap();
    draft.meta.description = "previous unsaved session".into();
    let id = draft.meta.id.clone();
    repo.write_autosave(&draft, 20).unwrap();
    drop(repo);
    let next = PresetRepository::open(root.to_owned()).unwrap();
    let offered = next.check_recovery(&id).unwrap();
    draft.meta.description = "new edit while the banner is open".into();
    let working = next.write_autosave(&draft, 30).unwrap();
    assert_eq!(next.check_recovery(&id).unwrap(), offered);
    let stored: serde_json::Value = serde_json::from_slice(&fs::read(working).unwrap()).unwrap();
    assert_eq!(
        stored["document"]["meta"]["description"],
        draft.meta.description
    );
    drop(next);
    let reopened = PresetRepository::open(root.to_owned()).unwrap();
    assert_eq!(reopened.check_recovery(&id).unwrap(), offered);
    reopened.discard_recovery(&id).unwrap();
    assert_eq!(
        reopened
            .check_recovery(&id)
            .unwrap()
            .document
            .meta
            .description,
        draft.meta.description
    );
}

#[test]
fn stage2_failed_body_write_preserves_document_and_recovery() {
    let tmp = TempDir::new("unwritten-preset");
    let mut repo = PresetRepository::open(tmp.path().to_owned()).unwrap();
    let mut doc = repo
        .create_blank(
            "Unwritten".into(),
            HouseSize::Small,
            HousingDistrict::Mist,
            10,
        )
        .unwrap();
    doc.meta.description = "keep open edits".into();
    let autosave = repo.write_autosave(&doc, 15).unwrap();
    let before = doc.clone();
    let path = repo.preset_path_for(&doc.meta.id, doc.shell.size);
    fs::rename(&path, tmp.path().join("original")).unwrap();
    fs::create_dir(path).unwrap();
    assert!(repo.save(&mut doc, 20).is_err());
    assert!(autosave.is_file());
    assert_eq!(doc, before);
}

#[test]
fn repo_crud_size_subdirs_size_migration_save_as_duplicate_and_metadata() {
    let tmp = TempDir::new("repo-crud");
    let mut repo = PresetRepository::open(tmp.path().join("presets")).unwrap();

    // Create blank presets across all 5 HouseSize subdirectories.
    let mut created_ids = Vec::new();
    for (idx, size) in HouseSize::ALL.into_iter().enumerate() {
        let doc = repo
            .create_blank(
                format!("Suite {}", size.dir_name()),
                size,
                HousingDistrict::LavenderBeds,
                1_700_000_000 + idx as u64,
            )
            .unwrap();
        let expected_path = repo.preset_path_for(&doc.meta.id, size);
        assert!(
            expected_path.is_file(),
            "missing {}",
            expected_path.display()
        );
        assert_eq!(
            expected_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str()),
            Some(size.dir_name())
        );
        let loaded = repo.load(&doc.meta.id).unwrap();
        assert_eq!(loaded, doc);
        created_ids.push(doc.meta.id);
    }

    // Re-saving with same size keeps file intact; changing shell.size migrates file & deletes old.
    let small_id = created_ids[0].clone();
    let mut doc = repo.load(&small_id).unwrap();
    let old_path = repo.preset_path_for(&small_id, HouseSize::Small);
    repo.save(&mut doc, 1_700_000_100).unwrap();
    assert!(old_path.is_file());

    doc.shell.size = HouseSize::Large;
    let new_path = repo.save(&mut doc, 1_700_000_200).unwrap();
    assert_eq!(new_path, repo.preset_path_for(&small_id, HouseSize::Large));
    assert!(new_path.is_file());
    assert!(
        !old_path.exists(),
        "old size file must be removed on migration"
    );
    assert_eq!(
        repo.get_summary(&small_id).unwrap().relative_path,
        format!("large/{}.json", small_id.as_str())
    );

    // save_as & duplicate create distinct IDs and files.
    let saved_as = repo
        .save_as(&doc, "Grand Hall".to_owned(), 1_700_000_300)
        .unwrap();
    assert_ne!(saved_as.meta.id, doc.meta.id);
    assert!(
        repo.preset_path_for(&saved_as.meta.id, HouseSize::Large)
            .is_file()
    );

    let dup1 = repo
        .duplicate(&saved_as.meta.id, None, 1_700_000_400)
        .unwrap();
    let dup2 = repo
        .duplicate(
            &saved_as.meta.id,
            Some("Grand Hall".to_owned()),
            1_700_000_401,
        )
        .unwrap();
    assert_eq!(dup1.meta.name, "Grand Hall (Copy)");
    assert_ne!(dup1.meta.id, saved_as.meta.id);
    assert_ne!(dup2.meta.id, saved_as.meta.id);
    assert_ne!(dup2.meta.id, dup1.meta.id);

    // update_metadata persists to disk and index.
    let updated_meta = repo
        .update_metadata(
            &saved_as.meta.id,
            PresetMetadataPatch {
                name: "Grand Hall v2".to_owned(),
                description: "Marble atrium".to_owned(),
                tags: vec!["marble".to_owned(), "bright".to_owned()],
            },
            1_700_000_500,
        )
        .unwrap();
    assert_eq!(updated_meta.name, "Grand Hall v2");
    assert_eq!(
        repo.load(&saved_as.meta.id).unwrap().meta.tags,
        vec!["marble", "bright"]
    );
    assert_eq!(
        repo.get_summary(&saved_as.meta.id).unwrap().description,
        "Marble atrium"
    );
}

#[test]
fn custom_profile_metadata_is_not_indexed_as_a_preset() {
    let tmp = TempDir::new("custom-profile");
    let root = tmp.path();
    let mut repo = PresetRepository::open(root.to_owned()).unwrap();
    let saved = repo
        .create_blank(
            "Settings".into(),
            HouseSize::Small,
            HousingDistrict::Mist,
            1,
        )
        .unwrap();
    let index = root.join("index.json");
    for name in ["settings.json", "ui_settings.json", "settings.v1.json.bak"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    let file = fs::OpenOptions::new().write(true).open(&index).unwrap();
    file.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000),
    )
    .unwrap();
    let previous_time = file.metadata().unwrap().modified().unwrap();
    drop(file);
    repo.refresh_index().unwrap();
    assert_eq!(repo.load(&saved.meta.id).unwrap(), saved);
    assert_eq!(repo.list(&PresetQuery::default()).len(), 1);
    assert_eq!(
        fs::metadata(index).unwrap().modified().unwrap(),
        previous_time
    );
}

#[test]
fn repo_root_level_scan_corrupt_index_rebuild_and_orphan_tmp_cleanup() {
    let tmp = TempDir::new("repo-recovery-index");
    let root = tmp.path().join("presets");
    let mut repo = PresetRepository::open(root.clone()).unwrap();
    let normal = repo
        .create_blank(
            "Normal Medium".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Mist,
            1_700_001_000,
        )
        .unwrap();

    // Plant a legacy root-level .mprism.json preset.
    let legacy_id = PresetId::new("legacy-root").unwrap();
    let legacy_doc = PresetDocument::new_blank(
        legacy_id.clone(),
        "Legacy Root Preset".to_owned(),
        HouseSize::Apartment,
        HousingDistrict::Goblet,
        1_700_001_001,
    );
    let legacy_root_file = root.join("legacy-root.mprism.json");
    fs::write(
        &legacy_root_file,
        serde_json::to_vec_pretty(&legacy_doc).unwrap(),
    )
    .unwrap();

    // Corrupt index.json and plant orphan .tmp.* files across directories.
    fs::write(root.join("index.json"), "{corrupt json!!!").unwrap();
    let orphan_paths = [
        root.join("index.json.tmp.99999.1"),
        root.join("small").join("x.mprism.json.tmp.99999.2"),
        root.join("autosave").join("y.recovery.json.tmp.99999.3"),
        root.join("trash").join("large").join("z.tmp.99999.4"),
    ];
    for p in &orphan_paths {
        fs::write(p, b"partial").unwrap();
    }

    // Reopen repository -> cleans orphan temps, rebuilds index, discovers root-level preset.
    let mut reopened = PresetRepository::open(root.clone()).unwrap();
    for p in &orphan_paths {
        assert!(
            !p.exists(),
            "orphan temp should be removed: {}",
            p.display()
        );
    }
    assert!(reopened.get_summary(&normal.meta.id).is_some());
    assert_eq!(
        reopened.get_summary(&legacy_id).unwrap().relative_path,
        "legacy-root.mprism.json"
    );
    let mut loaded_legacy = reopened.load(&legacy_id).unwrap();
    assert_eq!(loaded_legacy.meta.name, "Legacy Root Preset");

    // Saving root-level preset migrates it into apartment/ subdir and removes root file.
    reopened.save(&mut loaded_legacy, 1_700_001_050).unwrap();
    assert!(!legacy_root_file.exists());
    assert!(
        reopened
            .preset_path_for(&legacy_id, HouseSize::Apartment)
            .is_file()
    );

    // Wrong index version also triggers rebuild cleanly.
    fs::write(root.join("index.json"), r#"{"version":999,"entries":[]}"#).unwrap();
    reopened.refresh_index().unwrap();
    assert_eq!(reopened.list(&PresetQuery::default()).len(), 2);
}

#[test]
fn repo_autosave_recovery_and_save_cleanup() {
    let tmp = TempDir::new("repo-autosave");
    let mut repo = PresetRepository::open(tmp.path().join("presets")).unwrap();
    let mut doc = repo
        .create_blank(
            "Studio".to_owned(),
            HouseSize::Small,
            HousingDistrict::Shirogane,
            1_700_002_000,
        )
        .unwrap();
    let id = doc.meta.id.clone();
    assert!(repo.check_recovery(&id).is_none());

    // Older autosave than saved updated_at_unix is ignored.
    repo.write_autosave(&doc, 1_700_001_500).unwrap();
    assert!(repo.check_recovery(&id).is_none());

    // Newer autosave is offered as recovery with unsaved edits intact.
    let mut unsaved = doc.clone();
    unsaved.meta.description = "Unsaved draft".to_owned();
    let oid = unsaved.allocate_object_id();
    unsaved.interior.furniture.push(PlacedObject {
        id: oid,
        catalog_id: 77,
        ..PlacedObject::default()
    });
    let autosave_path = repo.write_autosave(&unsaved, 1_700_002_100).unwrap();
    assert!(autosave_path.is_file());

    let recovery = repo.check_recovery(&id).expect("recovery should be found");
    assert_eq!(recovery.autosaved_at_unix, 1_700_002_100);
    assert_eq!(recovery.document.meta.description, "Unsaved draft");
    assert_eq!(recovery.document.interior.furniture.len(), 1);

    // Saving the preset removes the autosave file automatically.
    doc.meta.description = "Committed".to_owned();
    repo.save(&mut doc, 1_700_002_200).unwrap();
    assert!(!autosave_path.exists());
    assert!(repo.check_recovery(&id).is_none());
}

#[test]
fn repo_soft_delete_restore_purge_and_empty_trash() {
    let tmp = TempDir::new("repo-trash");
    let mut repo = PresetRepository::open(tmp.path().join("presets")).unwrap();

    let d1 = repo
        .create_blank(
            "Alpha".to_owned(),
            HouseSize::FcRoom,
            HousingDistrict::Empyreum,
            1_700_003_000,
        )
        .unwrap();
    let d2 = repo
        .create_blank(
            "Beta".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            1_700_003_001,
        )
        .unwrap();
    let d3 = repo
        .create_blank(
            "Gamma".to_owned(),
            HouseSize::Large,
            HousingDistrict::Goblet,
            1_700_003_002,
        )
        .unwrap();

    let t1 = repo.soft_delete(&d1.meta.id, 1_700_003_100).unwrap();
    let t2 = repo.soft_delete(&d2.meta.id, 1_700_003_200).unwrap();
    let t3 = repo.soft_delete(&d3.meta.id, 1_700_003_300).unwrap();

    assert!(
        !repo
            .preset_path_for(&d1.meta.id, HouseSize::FcRoom)
            .exists()
    );
    assert!(
        repo.root()
            .join("trash")
            .join("fc_room")
            .join(&t1.file_name)
            .is_file()
    );
    assert!(repo.get_summary(&d1.meta.id).is_none());

    // list_trash sorted by deleted_at_unix descending.
    let trash = repo.list_trash().unwrap();
    assert_eq!(trash.len(), 3);
    assert_eq!(trash[0].id, d3.meta.id);
    assert_eq!(trash[1].id, d2.meta.id);
    assert_eq!(trash[2].id, d1.meta.id);

    // Restore d1 cleanly to its original ID.
    let restored = repo
        .restore_from_trash(t1.size, &t1.file_name, 1_700_003_400)
        .unwrap();
    assert_eq!(restored.meta.id, d1.meta.id);
    assert!(
        repo.preset_path_for(&d1.meta.id, HouseSize::FcRoom)
            .is_file()
    );
    assert_eq!(repo.list_trash().unwrap().len(), 2);

    // Restore d2 after occupying its original ID -> allocates fresh unique ID.
    let _blocker = repo
        .create_blank(
            "Beta".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            1_700_003_450,
        )
        .unwrap();
    let restored_b = repo
        .restore_from_trash(t2.size, &t2.file_name, 1_700_003_460)
        .unwrap();
    assert_ne!(restored_b.meta.id, d2.meta.id);

    // Path traversal rejected in trash operations.
    assert!(
        repo.purge_trash(HouseSize::Large, "../evil.mprism.json")
            .is_err()
    );

    // purge_trash removes single item; empty_trash removes all remaining.
    let d4 = repo
        .create_blank(
            "Delta".to_owned(),
            HouseSize::Medium,
            HousingDistrict::LavenderBeds,
            1_700_003_500,
        )
        .unwrap();
    let t4 = repo.soft_delete(&d4.meta.id, 1_700_003_510).unwrap();
    repo.purge_trash(t3.size, &t3.file_name).unwrap();
    assert_eq!(repo.list_trash().unwrap().len(), 1);
    assert_eq!(repo.list_trash().unwrap()[0].file_name, t4.file_name);

    let emptied = repo.empty_trash().unwrap();
    assert_eq!(emptied, 1);
    assert!(repo.list_trash().unwrap().is_empty());
}

#[test]
fn repo_query_filtering_sorting_and_json_export_import_round_trip() {
    let tmp = TempDir::new("repo-query");
    let mut repo = PresetRepository::open(tmp.path().join("presets")).unwrap();

    let mut p1 = repo
        .create_blank(
            "Zen Garden".to_owned(),
            HouseSize::Small,
            HousingDistrict::Shirogane,
            1_700_004_001,
        )
        .unwrap();
    p1.meta.tags = vec!["Japanese".to_owned(), "cozy".to_owned()];
    p1.meta.description = "Bamboo courtyard".to_owned();
    for _ in 0..3 {
        let id = p1.allocate_object_id();
        p1.interior.furniture.push(PlacedObject {
            id,
            catalog_id: 1,
            item_id: 6601,
            ..PlacedObject::default()
        });
    }
    repo.save(&mut p1, 1_700_004_010).unwrap();

    let mut p2 = repo
        .create_blank(
            "Alpine Chalet".to_owned(),
            HouseSize::Large,
            HousingDistrict::Empyreum,
            1_700_004_002,
        )
        .unwrap();
    p2.meta.tags = vec!["Cozy".to_owned(), "winter".to_owned()];
    let id2 = p2.allocate_object_id();
    p2.interior.furniture.push(PlacedObject {
        id: id2,
        catalog_id: 1,
        item_id: 6601,
        ..PlacedObject::default()
    });
    repo.save(&mut p2, 1_700_004_020).unwrap();

    // Text, tag, size, district, scope queries.
    let by_text = repo.list(&PresetQuery {
        text: "BAMBOO".to_owned(),
        ..PresetQuery::default()
    });
    assert_eq!(by_text.len(), 1);
    assert_eq!(by_text[0].id, p1.meta.id);

    let by_tag = repo.list(&PresetQuery {
        tag: Some("cozy".to_owned()),
        sort: PresetSort::NameAsc,
        ..PresetQuery::default()
    });
    assert_eq!(by_tag.len(), 2);
    assert_eq!(by_tag[0].name, "Alpine Chalet");
    assert_eq!(by_tag[1].name, "Zen Garden");

    let by_size_district = repo.list(&PresetQuery {
        size: Some(HouseSize::Large),
        district: Some(HousingDistrict::Empyreum),
        scope: Some(ZoneScope::Interior),
        ..PresetQuery::default()
    });
    assert_eq!(by_size_district.len(), 1);
    assert_eq!(by_size_district[0].id, p2.meta.id);

    // Sort modes: UpdatedDesc, SizeAsc, ObjectCountDesc.
    let updated_desc = repo.list(&PresetQuery {
        sort: PresetSort::UpdatedDesc,
        ..PresetQuery::default()
    });
    assert_eq!(updated_desc[0].id, p2.meta.id);

    let size_asc = repo.list(&PresetQuery {
        sort: PresetSort::SizeAsc,
        ..PresetQuery::default()
    });
    assert_eq!(size_asc[0].size, HouseSize::Small);
    assert_eq!(size_asc[1].size, HouseSize::Large);

    let count_desc = repo.list(&PresetQuery {
        sort: PresetSort::ObjectCountDesc,
        ..PresetQuery::default()
    });
    assert_eq!(count_desc[0].id, p1.meta.id);
    assert_eq!(count_desc[0].interior_count, 3);

    // Export & import JSON round-trip (allocates fresh ID on collision, sets ImportedFile source).
    let export_path = tmp.path().join("exported.json");
    repo.export_json_file(&p1, &export_path).unwrap();
    assert!(export_path.is_file());

    let imported = repo.import_json_file(&export_path, 1_700_004_100).unwrap();
    assert_ne!(imported.meta.id, p1.meta.id);
    assert_eq!(imported.meta.source, Some(PresetSource::ImportedFile));
    assert_eq!(imported.interior.furniture.len(), 3);
    assert_eq!(imported.interior.furniture, p1.interior.furniture);
    assert_eq!(imported.shell, p1.shell);
}

#[test]
fn standard_makeplace_index_keeps_unresolved_files_but_import_never_publishes_partial_rows() {
    let temp = TempDir::new("external-index");
    let mut repo = PresetRepository::open(temp.path().join("profiles")).unwrap();
    let id = PresetId::new("yard").unwrap();
    let source = repo.preset_path_for(&id, HouseSize::Small);
    let raw = br#"{"houseSize":"Small","exteriorFurniture":[{"itemId":987456,"attachments":[{"itemId":54321}]}]}"#;
    fs::write(&source, raw).unwrap();
    repo.refresh_index().unwrap();
    let before = fs::read(repo.root().join("index.json")).unwrap();
    let summary = repo.get_summary(&id).unwrap();
    assert_eq!(summary.active_scope, ZoneScope::Exterior);
    assert_eq!(summary.exterior_count, 2);
    assert!(repo.load(&id).is_err());
    let cat = crate::catalog::HousingCatalog::from_furniture_and_pile_limits(vec![], vec![]);
    let err = repo
        .import_json_file_with_catalog(&source, Some(&cat), 5)
        .unwrap_err();
    assert!(format!("{err:#}").contains("987456"));
    assert_eq!(repo.list(&PresetQuery::default()).len(), 1);
    assert_eq!(fs::read(repo.root().join("index.json")).unwrap(), before);
    assert_eq!(fs::read(&source).unwrap(), raw);
    assert_eq!(fs::read_dir(source.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn makeplace_import_index_write_failure_rolls_back_new_file_and_in_memory_entry() {
    let temp = TempDir::new("external-index-rollback");
    let mut repo = PresetRepository::open(temp.path().join("profiles")).unwrap();
    let doc = PresetDocument::new_blank(
        PresetId::new("source").unwrap(),
        "Source".into(),
        HouseSize::Small,
        HousingDistrict::Mist,
        1,
    );
    let source = temp.path().join("original.json");
    let raw = crate::editor::interchange::encode_preset_json(&doc, None).unwrap();
    fs::write(&source, &raw).unwrap();
    fs::create_dir(repo.root().join("index.json")).unwrap();
    assert!(repo.import_json_file(&source, 99).is_err());
    assert!(repo.get_summary(&doc.meta.id).is_none());
    assert!(!repo.preset_path_for(&doc.meta.id, doc.shell.size).exists());
    assert_eq!(fs::read_to_string(&source).unwrap(), raw);
}
