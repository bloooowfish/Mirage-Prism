use std::fs;
use std::io::{self, Write};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

const CHILD: &str = "MIRAGE_TEST_LOGGING_CHILD";

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let base = std::env::temp_dir();
        let dir = base.join(format!(
            "mirage-log-test-{label}-{}-{}",
            std::process::id(),
            utc_millis()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn read(&self, prefix: &str) -> String {
        let logs = fs::read_dir(&self.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|f| {
                let name = f.file_name();
                let name = name.to_string_lossy();
                name.starts_with(prefix) && name.ends_with(".log")
            })
            .map(|file| fs::read_to_string(file.path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(logs.len(), 1, "{prefix}");
        logs.join("")
    }

    fn child(&self, label: &str) -> Output {
        let executable = self.0.join("logging-child.exe");
        fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
        let mut child = Command::new(executable)
            .args([
                "--exact",
                "logging::tests::child_entry",
                "--nocapture",
                "--quiet",
            ])
            .env(CHILD, label)
            .env("MIRAGE_PRISM_LOG_DIR", &self.0)
            .env("LOCALAPPDATA", self.0.join("local"))
            .env("MIRAGE_PRISM_PRESETS_DIR", self.0.join("presets"))
            .current_dir(&self.0)
            .env("USERPROFILE", r"D:\Profiles\alice")
            .env("USERNAME", "alice")
            .env_remove("MIRAGE_PRISM_LOG")
            .env_remove("RUST_BACKTRACE")
            .env_remove("RUST_LIB_BACKTRACE")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if child.try_wait().unwrap().is_some() {
                return child.wait_with_output().unwrap();
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child did not exit: {label}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Blocked(mpsc::SyncSender<()>);
impl Write for Blocked {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0.send(()).unwrap();
        loop {
            std::thread::park();
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn child_entry() {
    let Ok(test) = std::env::var(CHILD) else {
        return;
    };
    if test == "panic" {
        let _guard = init("interactive");
        let panic = std::thread::Builder::new()
            .name(r"D:\Profiles\alice\catalog".into())
            .spawn(|| {
                operation("catalog_load", || -> anyhow::Result<()> {
                    panic!("PRIVATE_PAYLOAD_SENTINEL")
                })
            })
            .unwrap()
            .join();
        assert!(panic.is_err());
        tracing::info!(target: "mirage_prism::startup", operation = "after_worker_panic", "Worker failure handled");
        return;
    }
    let dir = env_path("MIRAGE_PRISM_LOG_DIR").unwrap();
    let (_, files) = open_files(&[dir]).unwrap();
    let redact = Arc::new(RedactionConfig::from_env());
    let rt = Arc::new(Runtime {
        files: Arc::clone(&files),
        redact: Arc::clone(&redact),
        mode: "benchmark",
        stage: Mutex::new("startup"),
        env_filter: false,
        filter: None,
    });
    let (tx, rx) = mpsc::sync_channel(0);
    let writer = Arc::new(
        BoundedAsyncWriter::new_with_sink(Blocked(tx), redact, files.session_id().to_owned())
            .unwrap(),
    );
    writer.send("first\n".into());
    rx.recv_timeout(Duration::from_secs(2)).unwrap();
    for _ in 0..2100 {
        writer.send("fill\n".into());
    }
    let guard = LogGuard {
        runtime: Some(rt),
        writer: Some(writer),
    };
    let error = operation("game_assets_open", || {
        Err::<(), _>(anyhow::anyhow!("synthetic cause").context("Opening game assets"))
    })
    .unwrap_err();
    assert!(guard.record_fatal(&error));
    drop(guard);
    // Mirror Rust's main Result reporting while the test-only worker remains stalled.
    let _ = std::process::Termination::report(Err::<(), _>(error));
    std::process::exit(1);
}

#[test]
fn saturated_stalled_writer_allows_fatal_and_exit() {
    let scratch = TestDir::new("stalled");
    let out = scratch.child("stalled");
    assert_eq!(out.status.code(), Some(1));
    // libtest prints its own one-line preamble before invoking the child function.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "running 1 test"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Error: Opening game assets") && stderr.contains("Caused by:"),
        "{stderr}"
    );
    assert!(
        scratch
            .read("mirage-prism-fatal-")
            .contains("operation=game_assets_open")
    );
}

#[test]
fn worker_panic_leaves_a_private_record_and_session_running() {
    let scratch = TestDir::new("panic");
    let out = scratch.child("panic");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let panic = scratch.read("mirage-prism-panic-");
    assert!(panic.contains("operation=catalog_load"));
    assert!(
        !panic
            .split_once("backtrace:\n")
            .unwrap()
            .1
            .trim()
            .is_empty()
    );
    assert!(!panic.contains("alice") && !panic.contains("PRIVATE_PAYLOAD_SENTINEL"));
    let id = panic
        .split_ascii_whitespace()
        .find_map(|f| f.strip_prefix("session_id="))
        .unwrap();
    let session = scratch.read(&format!("mirage-prism-{id}-"));
    assert!(session.contains("after_worker_panic"));
    assert!(session.contains("mirage_prism::panic"));
}

#[test]
fn scoped_operation_keeps_cause_and_thread_boundaries() {
    let err = operation("outer", || {
        operation("inner", || Err::<(), _>(anyhow::anyhow!("underlying")))
            .map_err(|err| err.context("outer text"))
    })
    .unwrap_err();
    assert_eq!(operation::failure_site(&err).0, "inner");
    let original = cli_error(err);
    assert_eq!(format!("{original:#}"), "outer text: underlying");
    let err = operation("outer", || {
        let _ = operation("handled", || Err::<(), _>(anyhow::anyhow!("handled")));
        Err::<(), _>(anyhow::anyhow!("fresh"))
    })
    .unwrap_err();
    assert_eq!(operation::failure_site(&err).0, "outer");
}
