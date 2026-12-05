use std::fs;

use serde_json::{Value, json};

use super::TempTestDir;
use crate::settings::{load_or_migrate_settings, resolve_settings_path, save_settings};

#[test]
fn no_edit_launch_and_exit_migrates_empty_v1_pending_ids_and_legacy_ui() {
    use std::time::Instant;

    use crate::window::settings_writer::SettingsWriter;

    for (tag, source, original, expected) in [
        (
            "empty",
            "settings.json",
            r#"{"schema_version":1}"#,
            json!([]),
        ),
        (
            "unknown",
            "settings.json",
            r#"{"schema_version":1,"interface":{"favorite_furniture":[60321]}}"#,
            json!([60321]),
        ),
        (
            "ui",
            "ui_settings.json",
            r#"{"font_size_px":17.0,"favorite_furniture":[60321]}"#,
            json!([60321]),
        ),
    ] {
        let temp = TempTestDir::new(tag);
        let input = temp.0.join(source);
        fs::write(&input, original).unwrap();
        let path = resolve_settings_path(&temp.0);
        for _ in 0..2 {
            let loaded = load_or_migrate_settings(&temp.0);
            let settings = loaded.settings;
            let mut writer = SettingsWriter::new(&settings, loaded.migration_pending);
            writer
                .flush(&settings, Instant::now(), false, true, |s| {
                    save_settings(&temp.0, s)
                })
                .unwrap();
            let persisted: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(persisted["schema_version"], 2, "{tag}");
            assert_eq!(
                persisted["interface"]["favorite_furniture"]["pending_legacy_ids"],
                expected
            );
            assert_eq!(
                fs::read_to_string(input.with_extension("json.bak")).unwrap(),
                original
            );
        }
    }
}

#[test]
fn clean_exit_retries_failed_legacy_migration_without_dropping_pending_ids() {
    use std::time::{Duration, Instant};

    use crate::window::settings_writer::SettingsWriter;

    let tmp = TempTestDir::new("no_edit_migration_retry");
    let path = resolve_settings_path(&tmp.0);
    let backup = path.with_extension("json.bak");
    let original = r#"{"schema_version":1,"interface":{"favorite_furniture":[60321]}}"#;
    fs::write(&path, original).unwrap();
    fs::create_dir(&backup).unwrap();
    let loaded = load_or_migrate_settings(&tmp.0);
    assert!(loaded.migration_pending);
    let mut writer = SettingsWriter::new(&loaded.settings, loaded.migration_pending);
    let now = Instant::now();
    assert!(
        writer
            .flush(&loaded.settings, now, true, false, |s| save_settings(
                &tmp.0, s
            ))
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    fs::remove_dir(&backup).unwrap();
    writer
        .flush(
            &loaded.settings,
            now + Duration::from_millis(10),
            false,
            true,
            |s| save_settings(&tmp.0, s),
        )
        .unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    let again = load_or_migrate_settings(&tmp.0);
    assert!(!again.migration_pending);
    assert_eq!(
        again
            .settings
            .interface
            .favorite_furniture
            .pending_legacy_ids,
        [60321]
    );
}

#[test]
fn scoped_favorites_and_unknown_ids_survive_reload_without_catalog() {
    let tmp = TempTestDir::new("scoped_pending_favorites");
    let path = resolve_settings_path(&tmp.0);
    let favorites = json!({
        "entries": [{"scope":"interior","catalog_id":1}, {"scope":"exterior","catalog_id":1}],
        "pending_legacy_ids": [60555]
    });
    let original = json!({"schema_version":2, "camera":{"move_speed":11.0},
        "interface":{"favorite_furniture":favorites}});
    fs::write(&path, original.to_string()).unwrap();
    let reloaded = load_or_migrate_settings(&tmp.0).settings;
    assert_eq!(reloaded.camera.move_speed, 11.0);
    save_settings(&tmp.0, &reloaded).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["interface"]["favorite_furniture"], favorites);
}

#[test]
fn legacy_ui_settings_keep_their_original_and_order() {
    let tmp = TempTestDir::new("legacy_ui_favorites");
    let path = tmp.0.join("ui_settings.json");
    let legacy = r#"{"font_size_px":16.0,"favorite_stains":[3,8],"favorite_furniture":[475,11]}"#;
    fs::write(&path, legacy).unwrap();
    let migrated = load_or_migrate_settings(&tmp.0).settings;
    save_settings(&tmp.0, &migrated).unwrap();
    let json: Value =
        serde_json::from_slice(&fs::read(resolve_settings_path(&tmp.0)).unwrap()).unwrap();
    assert_eq!(json["schema_version"], 2);
    assert_eq!(
        json["interface"]["favorite_furniture"]["pending_legacy_ids"],
        json!([475, 11])
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
    assert_eq!(
        fs::read_to_string(path.with_extension("json.bak")).unwrap(),
        legacy
    );
}

#[test]
fn future_and_corrupt_settings_survive_a_forced_save() {
    for (tag, original) in [
        (
            "future",
            r#"{"schema_version":345,"future_payload":[1,2,3]}"#,
        ),
        ("corrupt", "{broken json"),
    ] {
        let tmp = TempTestDir::new(tag);
        let path = resolve_settings_path(&tmp.0);
        fs::write(&path, original).unwrap();
        let settings = load_or_migrate_settings(&tmp.0).settings;
        assert!(save_settings(&tmp.0, &settings).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original, "{tag}");
    }
}

#[test]
fn legacy_256_ids_are_preserved_pending_before_catalog_and_backed_up_once() {
    let tmp = TempTestDir::new("legacy_furniture_256");
    let path = resolve_settings_path(&tmp.0);
    let ids: Vec<_> = (1..=256).collect();
    let original = json!({
        "schema_version": 1,
        "display": {"max_fps": 121},
        "interface": {"font_size_px": 17.0, "favorite_stains": [8, 4], "favorite_furniture": ids}
    })
    .to_string();
    fs::write(&path, &original).unwrap();
    let settings = load_or_migrate_settings(&tmp.0).settings;
    save_settings(&tmp.0, &settings).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["schema_version"], 2);
    assert_eq!(
        saved["interface"]["favorite_furniture"]["pending_legacy_ids"],
        json!(ids)
    );
    assert_eq!(saved["display"]["max_fps"], 121);
    assert_eq!(saved["interface"]["favorite_stains"], json!([8, 4]));
    assert_eq!(saved["interface"]["font_size_px"], 17.0);
    assert_eq!(
        fs::read_to_string(path.with_extension("json.bak")).unwrap(),
        original
    );
    let again = load_or_migrate_settings(&tmp.0).settings;
    save_settings(&tmp.0, &again).unwrap();
    let second: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(second, saved);
    assert_eq!(
        fs::read_to_string(path.with_extension("json.bak")).unwrap(),
        original
    );
}

#[test]
fn backup_failure_does_not_replace_legacy_settings() {
    let tmp = TempTestDir::new("blocked_favorites_backup");
    let path = resolve_settings_path(&tmp.0);
    let original = r#"{"schema_version":1,"interface":{"favorite_furniture":[3]}}"#;
    fs::write(&path, original).unwrap();
    fs::create_dir(path.with_extension("json.bak")).unwrap();
    let settings = load_or_migrate_settings(&tmp.0).settings;
    assert!(save_settings(&tmp.0, &settings).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn resolving_old_ids_preserves_both_scopes_order_and_unavailable_ids() {
    use crate::housing_scene::ids::ZoneScope::{Exterior, Interior};
    use crate::ui::editor::ui_prefs::{FurnitureFavorite, FurnitureFavorites};

    let key = |scope, catalog_id| FurnitureFavorite { scope, catalog_id };
    let mut favorites = FurnitureFavorites::from_legacy(vec![5, 2, 7, 6, 2, 0]);
    favorites.resolve_legacy(|_, _| false);
    assert_eq!(favorites.pending_legacy_ids, vec![5, 2, 7, 6]);
    favorites
        .resolve_legacy(|scope, id| matches!((scope, id), (Interior, 5 | 2) | (Exterior, 2 | 6)));
    assert_eq!(
        favorites.entries,
        vec![
            key(Interior, 5),
            key(Interior, 2),
            key(Exterior, 2),
            key(Exterior, 6)
        ]
    );
    assert_eq!(favorites.pending_legacy_ids, vec![7]);
    favorites.toggle(key(Interior, 2));
    assert!(favorites.entries.contains(&key(Exterior, 2)));
    favorites.resolve_legacy(|scope, id| scope == Interior && id == 7);
    assert!(favorites.pending_legacy_ids.is_empty());
    assert_eq!(favorites.entries.last(), Some(&key(Interior, 7)));
    let resolved = favorites.clone();
    favorites.resolve_legacy(|_, _| true);
    assert_eq!(favorites, resolved);
}

#[test]
fn all_256_legacy_favorites_expand_to_512_and_survive_two_restarts() {
    let tmp = TempTestDir::new("expanded_favorites");
    let path = resolve_settings_path(&tmp.0);
    let ids: Vec<_> = (1..=256).collect();
    let legacy = json!({"schema_version":1, "interface":{"favorite_furniture":ids}});
    fs::write(&path, legacy.to_string()).unwrap();
    let mut settings = load_or_migrate_settings(&tmp.0).settings;
    settings
        .interface
        .favorite_furniture
        .resolve_legacy(|_, _| true);
    let actual = &settings.interface.favorite_furniture;
    assert_eq!(actual.entries.len(), 512);
    assert!(actual.pending_legacy_ids.is_empty());
    save_settings(&tmp.0, &settings).unwrap();
    for _ in 0..2 {
        let reloaded = load_or_migrate_settings(&tmp.0).settings;
        assert_eq!(&reloaded.interface.favorite_furniture, actual);
        save_settings(&tmp.0, &reloaded).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn replace_failure_keeps_original_and_allows_retry_after_unlock() {
    use std::os::windows::fs::OpenOptionsExt;

    let tmp = TempTestDir::new("locked_legacy_target");
    let path = resolve_settings_path(&tmp.0);
    let original = r#"{"schema_version":1,"interface":{"favorite_furniture":[101]}}"#;
    fs::write(&path, original).unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let migrated = load_or_migrate_settings(&tmp.0).settings;
    assert!(save_settings(&tmp.0, &migrated).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(
        !fs::read_dir(&tmp.0)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."))
    );
    drop(locked);
    save_settings(&tmp.0, &migrated).unwrap();
    assert_eq!(load_or_migrate_settings(&tmp.0).settings, migrated);
}

#[test]
fn background_settings_writer_keeps_latest_snapshot_and_reports_refusals() {
    use crate::window::settings_worker;

    let tmp = TempTestDir::new("bg-writer");
    let mut settings = load_or_migrate_settings(&tmp.0).settings;
    for width in [800, 1024, 1600] {
        settings.display.windowed_width = width;
        settings_worker::enqueue(&tmp.0, settings.clone());
    }
    settings_worker::wait_idle().expect("background save");
    let reloaded = load_or_migrate_settings(&tmp.0).settings;
    assert_eq!(reloaded.display.windowed_width, 1600);

    // A corrupted file is never overwritten; the refusal surfaces through `wait_idle`.
    let broken = TempTestDir::new("bg-writer-corrupt");
    let path = resolve_settings_path(&broken.0);
    fs::write(&path, "{broken json").unwrap();
    settings_worker::enqueue(&broken.0, settings.clone());
    assert!(settings_worker::wait_idle().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{broken json");
    assert!(settings_worker::take_failure().is_none());
}
