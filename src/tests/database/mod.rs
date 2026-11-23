use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::db::load_estate;
use libsqlite3_sys as sqlite;

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new() -> Self {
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
        let sql = CString::new(include_str!("fixture.sql")).unwrap();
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
    use crate::scene::resolve_estate_territory;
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
