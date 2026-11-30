//! Temporary SQLite estate fixture and RAII temp-directory helpers shared between
//! `mirage-housing`'s unit tests and downstream shell test suites (`test-hooks` feature).

use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use libsqlite3_sys as sqlite;

pub struct Fixture(pub PathBuf);

impl Fixture {
    pub fn new() -> Self {
        Self::from_sql(include_str!("tests/database/fixture.sql"))
    }

    pub fn from_sql(script: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("mirage-estate-{}-{serial}.db", std::process::id()));
            match fs::File::create_new(&path) {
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

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> Self {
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

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
