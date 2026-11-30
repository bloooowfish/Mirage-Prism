use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::db::{list_estates, load_estate, load_estate_full};
use crate::editor::document::PresetId;
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::{SceneInput, preset_from_full_estate};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
use libsqlite3_sys as sqlite;

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new() -> Self {
        Self::from_sql(include_str!("fixture.sql"))
    }

    pub(super) fn from_sql(script: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("mirage-estate-{}-{serial}.db", std::process::id()));
            match std::fs::File::create_new(&path) {
                Ok(_) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create fixture: {e}"),
            }
        };
        let fixture = Self(path);
        let name = CString::new(fixture.0.to_str().unwrap()).unwrap();
        let mut raw = std::ptr::null_mut();
        // SAFETY: name is live and NUL-terminated, and raw points to writable handle storage.
        let rc = unsafe { sqlite::sqlite3_open(name.as_ptr(), &mut raw) };
        let sql = CString::new(script).unwrap();
        let exec = if rc == sqlite::SQLITE_OK {
            // SAFETY: Successful open yields a live connection, and the complete SQL script is NUL-terminated.
            unsafe {
                sqlite::sqlite3_exec(
                    raw,
                    sql.as_ptr(),
                    None,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            }
        } else {
            rc
        };
        if !raw.is_null() {
            // SAFETY: This code owns the open handle, and sqlite3_exec finalized the script's statements.
            unsafe { sqlite::sqlite3_close(raw) };
        }
        assert_eq!(exec, sqlite::SQLITE_OK, "initializing housing fixture");
        fixture
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn estate_json_fixture(changes: &str) -> Fixture {
    Fixture::from_sql(&format!(
        "{}\nDELETE FROM stored WHERE land_ident <> 1; DELETE FROM estates WHERE land_ident <> 1; {changes}",
        include_str!("fixture.sql")
    ))
}

#[test]
fn sqlite_diagnostics_distinguish_invalid_file_schema_and_missing_database() {
    let fixture = Fixture::from_sql("CREATE TABLE unrelated(value TEXT)");
    let err = load_estate(&fixture.0, 42).unwrap_err();
    assert_eq!(crate::logging::error_kind(&err), "sqlite_prepare_error");
    assert!(err.to_string().contains("no such table"));
    std::fs::write(&fixture.0, b"this is not a SQLite database").unwrap();
    let err = load_estate(&fixture.0, 42).unwrap_err();
    assert_eq!(crate::logging::error_kind(&err), "sqlite_not_database");
    assert!(err.to_string().contains("rc=26"));
    std::fs::remove_file(&fixture.0).unwrap();
    let err = load_estate(&fixture.0, 42).unwrap_err();
    assert_eq!(crate::logging::error_kind(&err), "sqlite_cannot_open");
    assert_eq!(
        err.to_string(),
        format!(
            "Failed to open world.db read-only (rc=14): {}",
            fixture.0.display()
        )
    );
}

#[test]
fn estate_json_empty_forms_preserve_field_defaults() {
    for value in [
        "NULL", "''", "' \t '", "'null'", "'{}'", "' { } '", "'\"\"'",
    ] {
        let fixture = estate_json_fixture(&format!(
            "UPDATE estates SET interior_json={value}, exterior_json={value};
             UPDATE stored SET object_data_json={value};"
        ));
        let full = load_estate_full(&fixture.0, 1).unwrap();
        assert_eq!(full.estate.interior, Default::default(), "{value}");
        assert_eq!(full.exterior, None, "{value}");
        assert!(
            full.indoor_furniture
                .iter()
                .all(|r| r.object_data.is_empty())
        );
        assert_eq!(list_estates(&fixture.0).unwrap()[0].renovation_row_id, 0);
    }
}

#[test]
fn estate_json_rejects_corruption_with_row_context() {
    for (column, table, selection) in [
        ("interior_json", "estates", "land_ident=1"),
        ("exterior_json", "estates", "land_ident=1"),
        (
            "object_data_json",
            "stored",
            "container_type=25014 AND slot=0",
        ),
    ] {
        for invalid in [
            "'{'",
            "'[]'",
            "'17'",
            "'\"not an object\"'",
            "'{}' || char(0) || 'broken'",
            "CAST(X'80' AS TEXT)",
        ] {
            let fixture = estate_json_fixture(&format!(
                "UPDATE {table} SET {column}={invalid} WHERE {selection};"
            ));
            let error = load_estate_full(&fixture.0, 1).unwrap_err().to_string();
            assert!(
                error.contains(column) && error.contains("land_ident=1"),
                "{error}"
            );
            if column == "object_data_json" {
                assert!(
                    error.contains("slot=0") && error.contains("25014"),
                    "{error}"
                );
            }
            if column == "interior_json" {
                let list_error = list_estates(&fixture.0).unwrap_err().to_string();
                assert!(list_error.contains(column) && list_error.contains("land_ident=1"));
            }
        }
    }
}

#[test]
fn estate_json_keeps_legacy_aliases_and_rejects_invalid_field_types() {
    let fixture =
        estate_json_fixture(r#"UPDATE estates SET exterior_json='{"roof":17,"future_style":4}';"#);
    assert_eq!(
        load_estate_full(&fixture.0, 1)
            .unwrap()
            .exterior
            .unwrap()
            .roof_id,
        17
    );
    let fixture = estate_json_fixture(
        r#"UPDATE estates SET exterior_json='{"roof":"private_fixture_text"}';"#,
    );
    let error = format!("{:#}", load_estate_full(&fixture.0, 1).unwrap_err());
    assert!(
        error.contains("exterior_json") && !error.contains("private_fixture_text"),
        "{error}"
    );
}

#[test]
fn estate_reads_distinguish_missing_empty_and_complete() {
    let fixture = Fixture::new();
    assert!(load_estate(&fixture.0, 3).unwrap().furniture.is_empty());
    assert!(!load_estate(&fixture.0, 1).unwrap().furniture.is_empty());
    assert!(
        load_estate(&fixture.0, 999)
            .unwrap_err()
            .to_string()
            .contains("not found")
    );
    assert!(
        load_estate(&fixture.0.with_extension("missing"), 1)
            .unwrap_err()
            .to_string()
            .contains("open world.db read-only")
    );
}

#[test]
fn failure_while_stepping_returns_the_sqlite_error_without_partial_rows() {
    let fixture = Fixture::new();
    for (land, query) in [(4, "furniture"), (5, "estate"), (6, "furniture")] {
        let err = load_estate(&fixture.0, land).unwrap_err().to_string();
        assert!(
            err.contains(&format!("{query} step failed for land_ident={land}")),
            "{err}"
        );
        assert!(err.contains("integer overflow"), "{err}");
    }
}

#[test]
fn indoor_scope_keeps_both_extreme_placed_pages() {
    let fixture = Fixture::new();
    let rows = load_estate(&fixture.0, 1).unwrap().furniture;
    assert_eq!(
        rows.iter()
            .map(|r| (r.slot, r.catalog_id))
            .collect::<Vec<_>>(),
        [(0, 1), (0, 1)]
    );
    assert!(load_estate(&fixture.0, 2).unwrap().furniture.is_empty());
}

#[test]
fn indoor_territories_follow_apartment_district_and_house_renovation() {
    use crate::housing_scene::resolve_estate_territory;
    let fixture = Fixture::new();
    let mut row = load_estate(&fixture.0, 2).unwrap().estate;
    row.interior.renovation_row_id = 18;
    for (district, id) in [
        (339, 608),
        (340, 609),
        (341, 610),
        (641, 655),
        (979, 999),
        (0, 609),
    ] {
        row.territory_type_id = district;
        assert_eq!(resolve_estate_territory(None, Some(&row)), id);
    }
    assert_eq!(resolve_estate_territory(Some(777), Some(&row)), 777);
    row.is_apartment = false;
    assert_eq!(resolve_estate_territory(None, Some(&row)), 1251);
    row.interior.renovation_row_id = 0;
    for (district, size, id) in [
        (340, 1, 343),
        (339, -3, 282),
        (341, 2, 347),
        (641, 0, 649),
        (979, 2, 982),
        (0, 7, 1251),
    ] {
        row.territory_type_id = district;
        row.plot_size = size;
        assert_eq!(resolve_estate_territory(None, Some(&row)), id);
    }
    row.interior.renovation_row_id = u16::MAX;
    assert_eq!(resolve_estate_territory(None, Some(&row)), 1251);
    assert_eq!(resolve_estate_territory(None, None), 1251);
}

#[test]
fn load_estate_full_and_list_estates_on_fixture_schema() {
    let fixture = Fixture::new();

    // Land 1 has 2 placed indoor items (25003, 25014) + 2 placed outdoor items (25001, 25200);
    // unplaced 25003 slot 1 and storeroom 27001 are excluded.
    let full1 = load_estate_full(&fixture.0, 1).unwrap();
    assert_eq!(full1.estate.interior.renovation_row_id, 18);
    assert_eq!(full1.indoor_furniture.len(), 2);
    assert_eq!(full1.outdoor_furniture.len(), 2);
    assert!(full1.exterior.is_none());
    assert!(!full1.is_fc_room);

    let full2 = load_estate_full(&fixture.0, 2).unwrap();
    assert!(full2.estate.is_apartment);
    assert!(!full2.is_fc_room);
    assert!(full2.indoor_furniture.is_empty());
    assert_eq!(full2.outdoor_furniture.len(), 1);

    // fixture.sql injects an integer overflow fault on land_ident=5 in housing_estates view.
    let err = list_estates(&fixture.0).unwrap_err().to_string();
    assert!(err.contains("list_estates step failed"), "{err}");

    // Same minimal fixture schema without the fault-injected rows verifies dynamic PRAGMA fallback.
    let minimal = Fixture::from_sql(
        r#"
        CREATE TABLE housing_estates(
            land_ident INTEGER PRIMARY KEY, territory_type_id, plot_size, is_apartment,
            light_level DEFAULT 0, interior_json DEFAULT '{}', enable_ssao DEFAULT 1, exterior_json DEFAULT '{}'
        );
        INSERT INTO housing_estates(land_ident, territory_type_id, plot_size, is_apartment, interior_json) VALUES
            (1, 340, 2, 0, '{"renovation_row_id":18}'),
            (2, 340, 0, 1, '{}'),
            (3, 340, 1, 0, '{}');
        CREATE TABLE housing_furniture(
            land_ident INTEGER, container_type INTEGER, slot INTEGER, placed INTEGER, catalog_id INTEGER,
            item_id DEFAULT 1, material_item_key DEFAULT 0, stain DEFAULT 0,
            pos_x DEFAULT 0, pos_y DEFAULT 0, pos_z DEFAULT 0, rotation DEFAULT 0, object_data_json DEFAULT '{}'
        );
        INSERT INTO housing_furniture(land_ident, container_type, slot, placed, catalog_id) VALUES
            (1, 25003, 0, 1, 1), (1, 25014, 0, 1, 1), (1, 25003, 1, 0, 1),
            (1, 25001, 0, 1, 1), (1, 25200, 0, 1, 1), (1, 27001, 0, 1, 1),
            (2, 25001, 0, 1, 1);
        "#,
    );
    let summaries = list_estates(&minimal.0).unwrap();
    assert_eq!(summaries.len(), 3);
    assert_eq!(summaries[0].land_ident, 1);
    assert_eq!(summaries[0].indoor_count, 2);
    assert_eq!(summaries[0].outdoor_count, 2);
    assert_eq!(summaries[0].renovation_row_id, 18);
    assert!(summaries[0].estate_name.is_empty());
    assert_eq!(summaries[0].ward_index, None);
    assert!(!summaries[0].is_fc_room);
    assert_eq!(summaries[1].indoor_count, 0);
    assert_eq!(summaries[1].outdoor_count, 1);
    assert!(summaries[1].is_apartment);
    assert_eq!(summaries[2].indoor_count, 0);
    assert_eq!(summaries[2].outdoor_count, 0);
}

fn rich_world_db_fixture() -> Fixture {
    Fixture::from_sql(
        r#"
        CREATE TABLE housing_estates(
            land_ident INTEGER PRIMARY KEY,
            territory_type_id INTEGER,
            plot_size INTEGER,
            is_apartment INTEGER,
            light_level INTEGER DEFAULT 0,
            interior_json TEXT DEFAULT '{}',
            enable_ssao INTEGER DEFAULT 1,
            exterior_json TEXT DEFAULT '{}',
            estate_name TEXT,
            owner_name TEXT,
            ward_index INTEGER,
            plot_index INTEGER,
            room_number INTEGER
        );
        INSERT INTO housing_estates VALUES
            (10, 339, 2, 0, 2, '{"renovation_row_id":18,"window_style":4,"window_stain":15}', 1,
             '{"roof_id":6501,"walls_id":6502,"windows_id":6503,"door_id":6504,"roof_fixture_id":6505,"wall_fixture_id":6506,"above_door_banner_id":6507,"fence_id":6508,"roof_stain":11,"walls_stain":12,"fence_stain":18}',
             'Mist Villa', 'Yshtola', 3, 15, 0),
            (20, 641, 0, 0, 1, '{}', 1, '{}', 'FC Study', 'Cid', 5, 30, 7),
            (30, 979, 0, 1, 0, '{}', 0, '{}', 'Apt 12', 'Estinien', 2, 0, 12);

        CREATE TABLE housing_furniture(
            land_ident INTEGER, container_type INTEGER, slot INTEGER, placed INTEGER, catalog_id INTEGER,
            item_id INTEGER, material_item_key INTEGER, stain INTEGER,
            pos_x REAL, pos_y REAL, pos_z REAL, rotation REAL, object_data_json TEXT
        );
        INSERT INTO housing_furniture VALUES
            (10, 25003, 0, 1, 412, 17990, 5, 42, 1.5, 0.25, -2.0, 1.25, '{"values":[1]}'),
            (10, 25014, 1, 1, 500, 20001, 0, 0, -1.0, 0.0, 3.0, 0.0, '{}'),
            (10, 25001, 0, 1, 701, 30001, 0, 7, 4.0, 0.0, -5.0, 0.5, '{}'),
            (10, 25200, 1, 1, 702, 30002, 0, 9, -4.0, 0.0, 5.0, -0.5, '{}'),
            (20, 25003, 0, 1, 111, 11111, 0, 3, 0.0, 0.0, 0.0, 0.0, '{}');
        "#,
    )
}

#[test]
fn rich_world_db_list_estates_and_exterior_json() {
    let rich = rich_world_db_fixture();
    let list = list_estates(&rich.0).unwrap();
    assert_eq!(list.len(), 3);

    assert_eq!(list[0].estate_name, "Mist Villa");
    assert_eq!(list[0].owner_name, "Yshtola");
    assert_eq!(list[0].territory_type_id, 339);
    assert_eq!(list[0].plot_size, 2);
    assert_eq!(list[0].ward_index, Some(3));
    assert_eq!(list[0].plot_index, Some(15));
    assert_eq!(list[0].room_number, Some(0));
    assert!(!list[0].is_fc_room);
    assert_eq!((list[0].indoor_count, list[0].outdoor_count), (2, 2));

    assert_eq!(list[1].estate_name, "FC Study");
    assert_eq!(list[1].territory_type_id, 641);
    assert_eq!(list[1].room_number, Some(7));
    assert!(list[1].is_fc_room);
    assert!(!list[1].is_apartment);

    assert_eq!(list[2].estate_name, "Apt 12");
    assert!(list[2].is_apartment);
    assert!(!list[2].is_fc_room);

    let full_mansion = load_estate_full(&rich.0, 10).unwrap();
    let ext = full_mansion
        .exterior
        .as_ref()
        .expect("exterior_json parsed");
    assert_eq!(ext.roof_id, 6501);
    assert_eq!(ext.walls_id, 6502);
    assert_eq!(ext.fence_id, 6508);
    assert_eq!(ext.roof_stain, 11);
    assert_eq!(ext.fence_stain, 18);
}

struct TempRepoDir(PathBuf);

impl Drop for TempRepoDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn corrupt_estate_never_becomes_a_blank_launch_or_saved_import() {
    let fixture = estate_json_fixture("UPDATE estates SET interior_json='{' WHERE land_ident=1;");
    let dir = TempRepoDir(fixture.0.with_extension("presets"));
    let mut repo = PresetRepository::open(dir.0.clone()).unwrap();

    let error = crate::initial_estate_or_blank(&repo, Some(&fixture.0), 1, 42)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("interior_json") && error.contains("land_ident=1"),
        "{error}"
    );
    assert!(load_estate(&fixture.0, 1).is_err());
    assert!(repo.import_world_db(&fixture.0, 1, None, 42).is_err());
    assert!(repo.list(&Default::default()).is_empty());

    for db in [Some(fixture.0.as_path()), None] {
        let blank = crate::initial_estate_or_blank(&repo, db, 999, 42).unwrap();
        assert_eq!(blank.meta.name, "Untitled Preset");
    }
}

#[test]
fn rich_world_db_preset_scene_input_and_repo_import() {
    let rich = rich_world_db_fixture();
    let full_mansion = load_estate_full(&rich.0, 10).unwrap();
    let mut preset = preset_from_full_estate(
        &full_mansion,
        PresetId::new("mist-villa").unwrap(),
        None,
        1_700_005_000,
    );
    assert_eq!(preset.meta.name, "Mist Villa");
    assert_eq!(preset.shell.size, HouseSize::Large);
    assert_eq!(preset.shell.district, HousingDistrict::Mist);
    assert_eq!(preset.interior.furniture.len(), 2);
    assert_eq!(preset.exterior.as_ref().unwrap().furniture.len(), 2);

    let indoor_scene = SceneInput::from_preset(&preset);
    assert_eq!(indoor_scene.territory_id, 1251);
    assert_eq!(indoor_scene.scope, ZoneScope::Interior);
    assert!(!indoor_scene.is_single_room);
    assert_eq!(indoor_scene.light_level, 2);
    assert_eq!(indoor_scene.objects.len(), 2);
    assert_eq!(indoor_scene.objects[0].catalog_id, 412);
    assert_eq!(indoor_scene.objects[0].stain, 42);

    preset.shell.active_scope = ZoneScope::Exterior;
    let outdoor_scene = SceneInput::from_preset(&preset);
    assert_eq!(outdoor_scene.territory_id, 339);
    assert_eq!(outdoor_scene.objects.len(), 2);

    let fc_preset = preset_from_full_estate(
        &load_estate_full(&rich.0, 20).unwrap(),
        PresetId::new("fc-study").unwrap(),
        None,
        1,
    );
    let fc_scene = SceneInput::from_preset(&fc_preset);
    assert_eq!(fc_preset.shell.size, HouseSize::FcRoom);
    assert_eq!(fc_scene.territory_id, 652);
    assert!(fc_scene.is_single_room);

    let apt_preset = preset_from_full_estate(
        &load_estate_full(&rich.0, 30).unwrap(),
        PresetId::new("apt-12").unwrap(),
        None,
        1,
    );
    let apt_scene = SceneInput::from_preset(&apt_preset);
    assert_eq!(apt_preset.shell.size, HouseSize::Apartment);
    assert_eq!(apt_scene.territory_id, 999);
    assert!(apt_scene.is_single_room);
    assert!(!apt_scene.enable_ssao);

    // End-to-end PresetRepository::import_world_db into isolated temp dir.
    let dir =
        TempRepoDir(std::env::temp_dir().join(format!("mirage-db-import-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let mut repo = PresetRepository::open(dir.0.clone()).unwrap();
    let imported = repo
        .import_world_db(&rich.0, 10, None, 1_700_005_100)
        .unwrap();
    assert_eq!(imported.shell.size, HouseSize::Large);
    assert!(
        repo.preset_path_for(&imported.meta.id, HouseSize::Large)
            .is_file()
    );
}
