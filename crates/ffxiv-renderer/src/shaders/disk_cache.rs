use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use sha2::{Digest, Sha256};

use super::dxbc_isgn::is_valid_dxbc_blob;

const HLSL_CACHE_VERSION: &[u8] = b"mirage-prism-hlsl-dxbc-v1-opt3\0";

static HLSL_MEM_CACHE: OnceLock<Mutex<HashMap<[u8; 32], Vec<u8>>>> = OnceLock::new();
static HLSL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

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

fn hlsl_cache_file(key: &[u8; 32]) -> PathBuf {
    let mut hex = String::with_capacity(64);
    for b in key {
        let _ = write!(hex, "{b:02x}");
    }
    std::env::temp_dir()
        .join("mirage-prism-shader-cache")
        .join(format!("{hex}.dxbc"))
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
        }
    } else {
        let _ = fs::remove_file(&tmp);
    }
}
