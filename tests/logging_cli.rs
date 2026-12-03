use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const USERNAME: &str = "mirage-test-account";

/// The executable's portable directory and every configured fallback belong to this test.
struct Sandbox {
    root: PathBuf,
    exe: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("mirage-log-cli-{}-{n}", std::process::id()));
            match fs::create_dir(&root) {
                Ok(()) => break root,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("Creating isolated CLI workspace: {e}"),
            }
        };
        let exe = root.join("portable/mirage-prism.exe");
        let app = Self { root, exe };
        fs::create_dir(app.exe.parent().unwrap()).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_mirage-prism"), &app.exe).unwrap();
        for dir in ["presets", "local", "roaming", "tmp"] {
            fs::create_dir(app.root.join(dir)).unwrap();
        }
        fs::create_dir_all(app.home()).unwrap();
        app
    }

    fn home(&self) -> PathBuf {
        self.root.join("profiles").join(USERNAME)
    }

    fn override_dir(&self) -> PathBuf {
        self.root.join("explicit-logs")
    }

    fn portable_dir(&self) -> PathBuf {
        self.exe.parent().unwrap().join("data").join("logs")
    }

    fn user_dir(&self) -> PathBuf {
        self.root.join("local/Mirage Prism/logs")
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.exe);
        cmd.current_dir(&self.root)
            .env("MIRAGE_PRISM_LOG_DIR", self.override_dir())
            .env("MIRAGE_PRISM_PRESETS_DIR", self.root.join("presets"))
            .env_remove("MIRAGE_PRISM_DATA_DIR")
            .env_remove("MIRAGE_PRISM_LOG")
            .env("USERPROFILE", self.home())
            .env("USERNAME", USERNAME)
            .env("LOCALAPPDATA", self.root.join("local"))
            .env("APPDATA", self.root.join("roaming"))
            .env("TEMP", self.root.join("tmp"))
            .env("TMP", self.root.join("tmp"))
            .env("RUST_BACKTRACE", "0")
            .env("RUST_LIB_BACKTRACE", "0");
        cmd
    }

    fn missing_game(&self) -> PathBuf {
        self.home().join("missing-game")
    }

    fn fail_launch(&self) -> Output {
        self.command()
            .arg("--game")
            .arg(self.missing_game())
            .args(["--benchmark", "1"])
            .output()
            .unwrap()
    }

    fn expected_stderr(&self) -> String {
        let path = self.missing_game();
        let path = path.display();
        format!(
            "Error: Opening game assets at {path}\n\nCaused by:\n    Invalid FF14 game directory (missing exd/root.exl): {path}\n"
        )
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn field<'a>(record: &'a str, key: &str) -> &'a str {
    record
        .split_ascii_whitespace()
        .filter_map(|s| s.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
        .unwrap()
}

fn check_failure_files(dir: &Path, home: &Path) {
    let mut logs: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "log"))
        .collect();
    logs.sort();
    assert_eq!(
        logs.len(),
        2,
        "exactly one session and one fatal file expected"
    );
    let fatal_path = logs
        .iter()
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("mirage-prism-fatal-")
        })
        .unwrap();
    let fatal = fs::read_to_string(fatal_path).unwrap();
    let id = field(&fatal, "session_id");
    assert_eq!(
        fatal_path.file_name().unwrap().to_string_lossy(),
        format!("mirage-prism-fatal-{id}.log")
    );
    let session = fs::read_to_string(dir.join(format!("mirage-prism-{id}-001.log"))).unwrap();
    let header = session
        .lines()
        .find(|line| line.contains("phase=startup") && line.contains("level=INFO"))
        .unwrap();
    assert_eq!(field(header, "session_id"), id);
    assert_eq!(field(header, "build_id"), field(&fatal, "build_id"));
    assert_eq!(field(header, "build_id"), env!("MIRAGE_PRISM_BUILD_ID"));
    assert_eq!(field(&fatal, "operation"), "game_assets_open");
    assert_eq!(field(&fatal, "error_kind"), "missing_game_index");
    assert!(
        fatal.contains("<USER_HOME>") && fatal.contains("missing-game"),
        "{fatal}"
    );
    for content in [&session, &fatal] {
        assert!(!content.contains(USERNAME));
        assert!(!content.contains(home.to_string_lossy().as_ref()));
    }
}

#[test]
fn help_prints_before_any_file_logging() {
    let app = Sandbox::new();
    let help = app.command().arg("--help").output().unwrap();
    let short = app.command().arg("-h").output().unwrap();
    for result in [&help, &short] {
        assert_eq!(result.status.code(), Some(0));
        assert!(result.stderr.is_empty());
        assert!(String::from_utf8_lossy(&result.stdout).starts_with("Mirage Prism"));
        assert!(String::from_utf8_lossy(&result.stdout).contains("--benchmark"));
    }
    assert_eq!(short.stdout, help.stdout);
    for path in [app.override_dir(), app.portable_dir(), app.user_dir()] {
        assert!(!path.exists());
    }
}

#[test]
fn missing_game_returns_the_original_multiline_error_and_writes_redacted_fatal() {
    let app = Sandbox::new();
    let result = app.fail_launch();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert_eq!(
        String::from_utf8(result.stderr)
            .unwrap()
            .replace("\r\n", "\n"),
        app.expected_stderr()
    );
    check_failure_files(&app.override_dir(), &app.home());
    assert!(!app.portable_dir().exists());
    assert!(!app.user_dir().exists());
}

#[test]
fn only_a_valid_environment_filter_overrides_saved_verbosity() {
    for (saved_verbose, environment, expect_debug) in [
        (false, None, false),
        (false, Some("warn,mirage_prism=debug"), true),
        (true, Some("warn,mirage_prism=info"), false),
        (true, Some("mirage_prism=not_a_level"), true),
        (false, Some("mirage_prism=not_a_level"), false),
    ] {
        let app = Sandbox::new();
        fs::write(
            app.root.join("settings.json"),
            serde_json::json!({"interface": {"verbose_logging": saved_verbose}}).to_string(),
        )
        .unwrap();
        let mut cmd = app.command();
        if let Some(value) = environment {
            cmd.env("MIRAGE_PRISM_LOG", value);
        }
        let result = cmd
            .arg("--game")
            .arg(app.missing_game())
            .args(["--benchmark", "1"])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        let session = fs::read_dir(app.override_dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .find(|entry| entry.file_name().to_string_lossy().ends_with("-001.log"))
            .unwrap();
        let text = fs::read_to_string(session.path()).unwrap();
        let discovery = text
            .lines()
            .find(|line| line.contains("operation=sqpack_discovery"));
        assert_eq!(
            discovery.is_some(),
            expect_debug,
            "saved={saved_verbose}, env={environment:?}"
        );
        if let Some(line) = discovery {
            assert_eq!(field(line, "level"), "DEBUG");
            assert_eq!(field(line, "index_buckets"), "0");
            assert_eq!(field(line, "has_root_excel"), "false");
        }
    }
}

#[test]
fn uses_portable_then_user_log_directory_when_higher_candidates_cannot_open() {
    // A regular file in place of a directory is a reproducible unwritable candidate, even as admin.
    for block_portable in [false, true] {
        let app = Sandbox::new();
        fs::write(app.override_dir(), b"blocked").unwrap();
        if block_portable {
            fs::create_dir_all(app.portable_dir().parent().unwrap()).unwrap();
            fs::write(app.portable_dir(), b"blocked").unwrap();
        }
        let result = app.fail_launch();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert_eq!(
            String::from_utf8(result.stderr)
                .unwrap()
                .replace("\r\n", "\n"),
            app.expected_stderr()
        );
        if block_portable {
            check_failure_files(&app.user_dir(), &app.home());
        } else {
            check_failure_files(&app.portable_dir(), &app.home());
            assert!(!app.user_dir().exists());
        }
    }
}

#[test]
fn unavailable_logging_warns_once_and_preserves_the_original_failure() {
    let app = Sandbox::new();
    fs::write(app.override_dir(), b"blocked").unwrap();
    fs::create_dir_all(app.portable_dir().parent().unwrap()).unwrap();
    fs::write(app.portable_dir(), b"blocked").unwrap();
    fs::write(app.root.join("local/Mirage Prism"), b"blocked").unwrap();
    let result = app.fail_launch();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8(result.stderr)
        .unwrap()
        .replace("\r\n", "\n");
    let warning = stderr.strip_suffix(&app.expected_stderr()).unwrap();
    assert_eq!(warning.lines().count(), 1);
    assert!(warning.contains("File logging disabled"));
    assert!(!warning.contains(USERNAME));
}
