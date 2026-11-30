use std::env;
use std::path::Path;
use std::process::Command;

// Watch and check the same inputs. An untracked Rust module can be part of the binary, and
// workspace library crates under `crates/` are linked into it as well.
const SOURCE_INPUTS: &[&str] = &[
    "build.rs",
    "Cargo.toml",
    "Cargo.lock",
    "crates",
    "locales",
    "src",
];

fn git(args: &[&str]) -> Option<Vec<u8>> {
    let result = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .ok()?;
    result.status.success().then_some(result.stdout)
}

fn watch(path: &Path) {
    // Cargo recursively scans watched directories. In particular, never watch .git or target.
    if path.exists() {
        println!("cargo::rerun-if-changed={}", path.display());
    }
}

fn git_build_id() -> Option<String> {
    let marker = Path::new(".git");
    if !marker.exists() {
        return None; // A source archive may itself be unpacked inside an unrelated repository.
    }
    let metadata = String::from_utf8(git(&[
        "rev-parse",
        "--path-format=relative",
        "--git-dir",
        "--git-common-dir",
        "--show-prefix",
    ])?)
    .ok()?;
    let mut lines = metadata.lines();
    let worktree = Path::new(lines.next()?);
    let common = Path::new(lines.next()?);
    if lines.next().is_some_and(|prefix| !prefix.is_empty()) {
        return None;
    }
    if marker.is_file() {
        watch(marker); // A linked worktree or submodule's gitfile can point to a new gitdir.
    }
    watch(&worktree.join("HEAD"));
    watch(&worktree.join("index"));
    watch(&common.join("refs/heads"));
    watch(&common.join("packed-refs"));
    watch(&common.join("reftable/tables.list"));
    watch(&common.join("info/exclude"));
    watch(Path::new(".gitignore"));

    let revision = String::from_utf8(git(&[
        "rev-parse",
        "--verify",
        "--short=12",
        "HEAD^{commit}",
    ])?)
    .ok()?;
    let revision = revision.trim();
    if !(12..=64).contains(&revision.len()) || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut args = vec![
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=normal",
        "--",
    ];
    args.extend_from_slice(SOURCE_INPUTS);
    let changed = !git(&args)?.is_empty();
    Some(if changed {
        format!("{revision}-dirty")
    } else {
        revision.to_owned()
    })
}

fn main() {
    println!("cargo::rerun-if-env-changed=MIRAGE_PRISM_BUILD_ID");
    for input in SOURCE_INPUTS {
        watch(Path::new(input));
    }
    let id = env::var("MIRAGE_PRISM_BUILD_ID")
        .ok()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        })
        .or_else(git_build_id)
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=MIRAGE_PRISM_BUILD_ID={id}");
}
