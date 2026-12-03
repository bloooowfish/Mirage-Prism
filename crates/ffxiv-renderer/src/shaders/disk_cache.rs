use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use sha2::{Digest, Sha256};

use super::dxbc_isgn::is_valid_dxbc_blob;

const HLSL_CACHE_VERSION: &[u8] = b"mirage-prism-hlsl-dxbc-v1-opt3\0";
const MAX_DISK_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const TRIM_TARGET_BYTES: u64 = 48 * 1024 * 1024;
const CLEANUP_INTERVAL_STORES: u64 = 16;

static HLSL_MEM_CACHE: OnceLock<Mutex<HashMap<[u8; 32], Vec<u8>>>> = OnceLock::new();
static HLSL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static HLSL_STORE_COUNT: AtomicU64 = AtomicU64::new(0);
static SHADER_CACHE_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCacheClearReport {
    pub removed_files: usize,
    pub removed_bytes: u64,
    pub failed_files: usize,
}

pub fn set_shader_cache_dir(dir: PathBuf) {
    let _ = SHADER_CACHE_DIR_OVERRIDE.set(dir);
}

pub(super) fn hlsl_cache_key(source: &str, entry: &str, target: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(HLSL_CACHE_VERSION);
    hasher.update(target.as_bytes());
    hasher.update([0u8]);
    hasher.update(entry.as_bytes());
    hasher.update([0u8]);
    hasher.update(source.as_bytes());
    hasher.finalize().into()
}

fn shader_cache_dir_from(local_app_data: Option<&OsStr>) -> PathBuf {
    if let Some(dir) = local_app_data
        && !dir.is_empty()
    {
        return PathBuf::from(dir)
            .join("Mirage Prism")
            .join("cache")
            .join("shaders");
    }
    std::env::temp_dir().join("mirage-prism-shader-cache")
}

pub fn shader_cache_dir() -> PathBuf {
    if let Some(dir) = SHADER_CACHE_DIR_OVERRIDE.get() {
        return dir.clone();
    }
    shader_cache_dir_from(std::env::var_os("LOCALAPPDATA").as_deref())
}

fn hlsl_cache_file(key: &[u8; 32]) -> PathBuf {
    let mut hex = String::with_capacity(64);
    for b in key {
        let _ = write!(hex, "{b:02x}");
    }
    shader_cache_dir().join(format!("{hex}.dxbc"))
}

fn trim_disk_cache_if_needed(dir: &std::path::Path, max_bytes: u64, target_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if !name.ends_with(".dxbc") || name.starts_with("tmp-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        total = total.saturating_add(len);
        files.push((modified, len, entry.path()));
    }
    if total <= max_bytes {
        return;
    }
    files.sort_unstable_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total <= target_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

pub(super) fn try_read_cached_dxbc(key: &[u8; 32]) -> Option<Vec<u8>> {
    let mem = HLSL_MEM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = mem.lock()
        && let Some(hit) = guard.get(key)
    {
        return Some(hit.clone());
    }
    let path = hlsl_cache_file(key);
    let bytes = fs::read(&path).ok()?;
    if !is_valid_dxbc_blob(&bytes) {
        return None;
    }
    if let Ok(mut guard) = mem.lock() {
        guard.insert(*key, bytes.clone());
    }
    Some(bytes)
}

pub(super) fn store_cached_dxbc(key: [u8; 32], bytes: &[u8]) {
    let mem = HLSL_MEM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = mem.lock() {
        guard.insert(key, bytes.to_vec());
    }
    let path = hlsl_cache_file(&key);
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let seq = HLSL_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!("tmp-{}-{seq}.dxbc", std::process::id()));
    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        } else {
            let stores = HLSL_STORE_COUNT.fetch_add(1, Ordering::Relaxed);
            if stores.is_multiple_of(CLEANUP_INTERVAL_STORES) {
                trim_disk_cache_if_needed(parent, MAX_DISK_CACHE_BYTES, TRIM_TARGET_BYTES);
            }
        }
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

fn clear_shader_cache_in_dir(dir: &Path) -> std::io::Result<ShaderCacheClearReport> {
    if !dir.exists() {
        return Ok(ShaderCacheClearReport::default());
    }
    let mut report = ShaderCacheClearReport::default();
    for entry_res in fs::read_dir(dir)? {
        let Ok(entry) = entry_res else {
            report.failed_files += 1;
            continue;
        };
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if !name.ends_with(".dxbc") {
            continue;
        }
        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
        match fs::remove_file(entry.path()) {
            Ok(()) => {
                report.removed_files += 1;
                report.removed_bytes = report.removed_bytes.saturating_add(len);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => report.failed_files += 1,
        }
    }
    Ok(report)
}

pub fn clear_shader_cache() -> std::io::Result<ShaderCacheClearReport> {
    if let Some(mem) = HLSL_MEM_CACHE.get()
        && let Ok(mut guard) = mem.lock()
    {
        guard.clear();
    }
    clear_shader_cache_in_dir(&shader_cache_dir())
}

#[cfg(test)]
mod tests {
    use super::{
        ShaderCacheClearReport, clear_shader_cache_in_dir, shader_cache_dir_from,
        trim_disk_cache_if_needed,
    };
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    #[test]
    fn disk_cache_trims_oldest_entries_when_over_limit() {
        let temp_root =
            std::env::temp_dir().join(format!("mp_shader_cache_lru_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_root);
        fs::create_dir_all(&temp_root).unwrap();

        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for i in 0..4u64 {
            let file_path = temp_root.join(format!("entry_{i}.dxbc"));
            fs::write(&file_path, vec![0x44u8; 64]).unwrap();
            let f = fs::OpenOptions::new().write(true).open(&file_path).unwrap();
            let _ = f.set_modified(base + Duration::from_secs(i * 10));
        }
        // Tmp file must be ignored by cleanup.
        fs::write(temp_root.join("tmp-99-0.dxbc"), vec![0u8; 128]).unwrap();

        trim_disk_cache_if_needed(&temp_root, 150, 128);

        assert!(!temp_root.join("entry_0.dxbc").exists());
        assert!(!temp_root.join("entry_1.dxbc").exists());
        assert!(temp_root.join("entry_2.dxbc").exists());
        assert!(temp_root.join("entry_3.dxbc").exists());
        assert!(temp_root.join("tmp-99-0.dxbc").exists());
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn shader_cache_dir_uses_mirage_prism_local_app_data_and_temp_fallback() {
        let local = OsStr::new(r"C:\Users\Test\AppData\Local");
        assert_eq!(
            shader_cache_dir_from(Some(local)),
            PathBuf::from(local)
                .join("Mirage Prism")
                .join("cache")
                .join("shaders")
        );

        let fallback = std::env::temp_dir().join("mirage-prism-shader-cache");
        assert_eq!(shader_cache_dir_from(None), fallback);
        assert_eq!(shader_cache_dir_from(Some(OsStr::new(""))), fallback);
    }

    #[test]
    fn clear_shader_cache_in_dir_removes_dxbc_and_tmp_only() {
        let temp_root =
            std::env::temp_dir().join(format!("mp_shader_cache_clear_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_root);

        assert_eq!(
            clear_shader_cache_in_dir(&temp_root).unwrap(),
            ShaderCacheClearReport::default()
        );

        fs::create_dir_all(&temp_root).unwrap();
        fs::write(temp_root.join("cached_a.dxbc"), vec![0x11u8; 32]).unwrap();
        fs::write(temp_root.join("tmp-1-0.dxbc"), vec![0x22u8; 48]).unwrap();
        fs::write(temp_root.join("keep_me.txt"), b"hello").unwrap();

        let report = clear_shader_cache_in_dir(&temp_root).unwrap();
        assert_eq!(
            report,
            ShaderCacheClearReport {
                removed_files: 2,
                removed_bytes: 80,
                failed_files: 0,
            }
        );
        assert!(!temp_root.join("cached_a.dxbc").exists());
        assert!(!temp_root.join("tmp-1-0.dxbc").exists());
        assert!(temp_root.join("keep_me.txt").exists());
        let _ = fs::remove_dir_all(&temp_root);
    }
}
