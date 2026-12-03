use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result};
use physis::Platform;
use physis::repository::Category;
use physis::sqpack::SqPackData;

use crate::bytes::jamcrc_lower;

fn str_to_category(s: &str) -> Option<Category> {
    match s {
        "common" => Some(Category::Common),
        "bgcommon" => Some(Category::BackgroundCommon),
        "bg" => Some(Category::Background),
        "cut" => Some(Category::Cutscene),
        "chara" => Some(Category::Character),
        "shader" => Some(Category::Shader),
        "ui" => Some(Category::UI),
        "sound" => Some(Category::Sound),
        "vfx" => Some(Category::VFX),
        "ui_script" => Some(Category::UIScript),
        "exd" => Some(Category::EXD),
        "game_script" => Some(Category::GameScript),
        "music" => Some(Category::Music),
        "sqpack_test" => Some(Category::SqPackTest),
        "debug" => Some(Category::Debug),
        _ => None,
    }
}

fn u8_to_category(id: u8) -> Option<Category> {
    match id {
        0x00 => Some(Category::Common),
        0x01 => Some(Category::BackgroundCommon),
        0x02 => Some(Category::Background),
        0x03 => Some(Category::Cutscene),
        0x04 => Some(Category::Character),
        0x05 => Some(Category::Shader),
        0x06 => Some(Category::UI),
        0x07 => Some(Category::Sound),
        0x08 => Some(Category::VFX),
        0x09 => Some(Category::UIScript),
        0x0A => Some(Category::EXD),
        0x0B => Some(Category::GameScript),
        0x0C => Some(Category::Music),
        0x12 => Some(Category::SqPackTest),
        0x13 => Some(Category::Debug),
        _ => None,
    }
}

/// Seek-friendly buffered file reader that preserves its buffer across `SeekFrom::Start` calls
/// inside the buffered window (avoiding tiny per-block `ReadFile` syscalls in `SqPackData`).
struct CachedReader {
    file: File,
    buf: Vec<u8>,
    buf_start: u64,
    buf_len: usize,
    pos: u64,
}

impl CachedReader {
    const BUF_CAPACITY: usize = 256 * 1024;

    fn new(file: File) -> Self {
        Self {
            file,
            buf: vec![0u8; Self::BUF_CAPACITY],
            buf_start: 0,
            buf_len: 0,
            pos: 0,
        }
    }
}

impl Read for CachedReader {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        let buf_end = self.buf_start.saturating_add(self.buf_len as u64);
        if self.pos >= self.buf_start && self.pos < buf_end {
            let off = (self.pos - self.buf_start) as usize;
            let n = (self.buf_len - off).min(dst.len());
            dst[..n].copy_from_slice(&self.buf[off..off + n]);
            self.pos += n as u64;
            return Ok(n);
        }
        self.file.seek(SeekFrom::Start(self.pos))?;
        if dst.len() >= self.buf.len() {
            let n = self.file.read(dst)?;
            self.pos += n as u64;
            return Ok(n);
        }
        let n = self.file.read(&mut self.buf)?;
        self.buf_start = self.pos;
        self.buf_len = n;
        let copy = n.min(dst.len());
        dst[..copy].copy_from_slice(&self.buf[..copy]);
        self.pos += copy as u64;
        Ok(copy)
    }
}

impl Seek for CachedReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(delta) => self
                .pos
                .checked_add_signed(delta)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before 0"))?,
            SeekFrom::End(delta) => {
                let end = self.file.seek(SeekFrom::End(0))?;
                end.checked_add_signed(delta)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before 0"))?
            }
        };
        self.pos = next;
        Ok(next)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.pos)
    }
}

/// Per-thread pool of open `.dat` file handles wrapped in `CachedReader`.
#[derive(Default)]
pub struct SqPackReaderPool {
    readers: HashMap<PathBuf, (CachedReader, u64)>,
    access_clock: u64,
    max_open: Option<usize>,
}

impl SqPackReaderPool {
    pub fn cap(&mut self, max_open: usize) {
        if max_open == 0 {
            self.readers.clear();
            self.readers.shrink_to_fit();
            self.max_open = None;
            return;
        }
        self.max_open = Some(max_open);
        self.evict_to(max_open);
    }

    fn evict_to(&mut self, limit: usize) {
        while self.readers.len() > limit {
            let oldest = self
                .readers
                .iter()
                .min_by_key(|(_, (_, stamp))| *stamp)
                .map(|(k, _)| k.clone());
            let Some(key) = oldest else {
                break;
            };
            self.readers.remove(&key);
        }
    }

    fn reader_for(&mut self, dat_path: &Path) -> io::Result<&mut CachedReader> {
        self.access_clock = self.access_clock.wrapping_add(1);
        let stamp = self.access_clock;
        if !self.readers.contains_key(dat_path) {
            if let Some(limit) = self.max_open {
                self.evict_to(limit.saturating_sub(1));
            }
            let file = File::open(dat_path)?;
            self.readers
                .insert(dat_path.to_path_buf(), (CachedReader::new(file), stamp));
        }
        let (reader, last_used) = self
            .readers
            .get_mut(dat_path)
            .ok_or_else(|| io::Error::other("missing reader"))?;
        *last_used = stamp;
        Ok(reader)
    }
}

#[derive(Clone, Debug)]
pub struct SqPackLocation {
    pub dat_path: Arc<PathBuf>,
    pub offset: u64,
}

enum IndexEntries {
    Index1(Vec<(u64, u32)>),
    Index2(Vec<(u32, u32)>),
}

struct LoadedIndex {
    dat_paths: [Arc<PathBuf>; 8],
    is_big_endian: bool,
    entries: IndexEntries,
}

fn read_u32_endian(bytes: &[u8], off: usize, big_endian: bool) -> Option<u32> {
    let b: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(if big_endian {
        u32::from_be_bytes(b)
    } else {
        u32::from_le_bytes(b)
    })
}

fn decode_index_data_word(raw_data: u32, big_endian: bool) -> u32 {
    if big_endian {
        (raw_data << 4) | ((raw_data & 0x7000_0000) >> 27) | ((raw_data & 0x8000_0000) >> 31)
    } else {
        raw_data
    }
}

fn parse_index1_entries(table: &[u8], big_endian: bool) -> IndexEntries {
    let mut vec = Vec::with_capacity(table.len() / 16);
    let mut sorted = true;
    let mut prev = 0u64;
    for chunk in table.chunks_exact(16) {
        let name = read_u32_endian(chunk, 0, big_endian).unwrap_or(0);
        let path = read_u32_endian(chunk, 4, big_endian).unwrap_or(0);
        let data = decode_index_data_word(
            read_u32_endian(chunk, 8, big_endian).unwrap_or(0),
            big_endian,
        );
        let key = (u64::from(path) << 32) | u64::from(name);
        if !vec.is_empty() && key < prev {
            sorted = false;
        }
        prev = key;
        vec.push((key, data));
    }
    if !sorted {
        vec.sort_unstable_by_key(|&(k, _)| k);
    }
    IndexEntries::Index1(vec)
}

fn parse_index2_entries(table: &[u8], big_endian: bool) -> IndexEntries {
    let mut vec = Vec::with_capacity(table.len() / 8);
    let mut sorted = true;
    let mut prev = 0u32;
    for chunk in table.chunks_exact(8) {
        let full = read_u32_endian(chunk, 0, big_endian).unwrap_or(0);
        let data = decode_index_data_word(
            read_u32_endian(chunk, 4, big_endian).unwrap_or(0),
            big_endian,
        );
        if !vec.is_empty() && full < prev {
            sorted = false;
        }
        prev = full;
        vec.push((full, data));
    }
    if !sorted {
        vec.sort_unstable_by_key(|&(k, _)| k);
    }
    IndexEntries::Index2(vec)
}

impl LoadedIndex {
    fn parse(index_path: &Path) -> Option<Self> {
        let raw = fs::read(index_path).ok()?;
        if raw.len() < 1024 + 304 || &raw[0..8] != b"SqPack\0\0" {
            return None;
        }
        let is_big_endian = raw[8] == 1; // Platform::PS3
        let hdr_sz = read_u32_endian(&raw, 12, is_big_endian)? as usize;
        if raw.len() < hdr_sz + 304 {
            return None;
        }
        let f_off = read_u32_endian(&raw, hdr_sz + 8, is_big_endian)? as usize;
        let f_sz = read_u32_endian(&raw, hdr_sz + 12, is_big_endian)? as usize;
        let idx_type = read_u32_endian(&raw, hdr_sz + 300, is_big_endian)?;
        let table = raw.get(f_off..f_off.checked_add(f_sz)?)?;

        let entries = match idx_type {
            0 => parse_index1_entries(table, is_big_endian),
            2 => parse_index2_entries(table, is_big_endian),
            _ => return None,
        };

        let index_str = index_path.to_string_lossy();
        let prefix = index_str
            .strip_suffix(".index2")
            .or_else(|| index_str.strip_suffix(".index"))
            .unwrap_or(&index_str);
        let dat_paths =
            std::array::from_fn(|id| Arc::new(PathBuf::from(format!("{prefix}.dat{id}"))));

        Some(Self {
            dat_paths,
            is_big_endian,
            entries,
        })
    }

    fn lookup(
        &self,
        path: &str,
        split_hashes: Option<(u32, u32)>,
        full_hash: &mut Option<u32>,
    ) -> Option<SqPackLocation> {
        let data = match &self.entries {
            IndexEntries::Index1(entries) => {
                let (dir_crc, file_crc) = split_hashes?;
                let key = if self.is_big_endian {
                    (u64::from(file_crc) << 32) | u64::from(dir_crc)
                } else {
                    (u64::from(dir_crc) << 32) | u64::from(file_crc)
                };
                let pos = entries.partition_point(|&(k, _)| k < key);
                let &(found_k, data) = entries.get(pos)?;
                if found_k != key {
                    return None;
                }
                data
            }
            IndexEntries::Index2(entries) => {
                let key = *full_hash.get_or_insert_with(|| jamcrc_lower(path));
                let pos = entries.partition_point(|&(k, _)| k < key);
                let &(found_k, data) = entries.get(pos)?;
                if found_k != key {
                    return None;
                }
                data
            }
        };
        let data_file_id = ((data & 0b1110) >> 1) as usize;
        let offset = u64::from(data & !0xF) * 8;
        Some(SqPackLocation {
            dat_path: Arc::clone(&self.dat_paths[data_file_id]),
            offset,
        })
    }
}

type IndexBucketKey = (usize, u8);
type DiscoveredIndexMap = HashMap<IndexBucketKey, Vec<(u8, bool, PathBuf)>>;

struct IndexBucket {
    paths: Vec<PathBuf>,
    loaded: OnceLock<Vec<LoadedIndex>>,
}

/// Thread-safe, O(log N) binary-search SqPack reader with cached index discovery and buffered I/O.
pub struct FastSqPack {
    platform: Platform,
    repo_names: Vec<String>,
    buckets: HashMap<IndexBucketKey, IndexBucket>,
}

fn discover_sqpack_repos(sqpack_dir: &Path) -> Vec<(u8, String)> {
    let mut expansions: Vec<(u8, String)> = Vec::new();
    let mut has_ffxiv = false;
    if let Ok(entries) = fs::read_dir(sqpack_dir) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            if name.eq_ignore_ascii_case("ffxiv") {
                has_ffxiv = true;
            } else if let Some(rest) = name.strip_prefix("ex").or_else(|| name.strip_prefix("EX"))
                && let Ok(exp_id) = rest.parse::<u8>()
                && exp_id > 0
            {
                expansions.push((exp_id, name.to_ascii_lowercase()));
            }
        }
    }
    expansions.sort_unstable_by_key(|&(id, _)| id);
    let mut repos = Vec::with_capacity(1 + expansions.len());
    if has_ffxiv {
        repos.push((0u8, "ffxiv".to_string()));
    }
    repos.extend(expansions);
    repos
}

fn parse_win32_index_name(name: &str, expected_repo: u8) -> Option<(u8, u8, bool)> {
    let dot_pos = name.find('.')?;
    if dot_pos != 6 {
        return None;
    }
    let suffix = &name[dot_pos..];
    let is_index2 = if suffix.eq_ignore_ascii_case(".win32.index2") {
        true
    } else if suffix.eq_ignore_ascii_case(".win32.index") {
        false
    } else {
        return None;
    };
    let cat_id = u8::from_str_radix(&name[0..2], 16).ok()?;
    let _ = u8_to_category(cat_id)?;
    let repo_id = u8::from_str_radix(&name[2..4], 16).ok()?;
    if repo_id != expected_repo {
        return None;
    }
    let chunk = u8::from_str_radix(&name[4..6], 16).ok()?;
    Some((cat_id, chunk, is_index2))
}

impl FastSqPack {
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn without_repositories_for_test(&self) -> Self {
        Self {
            platform: self.platform,
            repo_names: Vec::new(),
            buckets: HashMap::new(),
        }
    }

    pub fn open_game_dir(game_dir: &Path) -> Self {
        let sqpack_dir = game_dir.join("sqpack");
        let repos = discover_sqpack_repos(&sqpack_dir);
        let mut repo_names = Vec::with_capacity(repos.len());
        let mut discovered: DiscoveredIndexMap = HashMap::new();

        for (repo_idx, (repo_id, repo_name)) in repos.into_iter().enumerate() {
            let repo_dir = sqpack_dir.join(&repo_name);
            repo_names.push(repo_name);
            let Ok(entries) = fs::read_dir(&repo_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name_os = entry.file_name();
                let Some(name) = name_os.to_str() else {
                    continue;
                };
                if let Some((cat_id, chunk, is_index2)) = parse_win32_index_name(name, repo_id) {
                    discovered.entry((repo_idx, cat_id)).or_default().push((
                        chunk,
                        is_index2,
                        entry.path(),
                    ));
                }
            }
        }

        let buckets = discovered
            .into_iter()
            .map(|(k, mut list)| {
                list.sort_by_key(|&(chunk, is_idx2, _)| (chunk, is_idx2));
                let paths = list.into_iter().map(|(_, _, p)| p).collect();
                (
                    k,
                    IndexBucket {
                        paths,
                        loaded: OnceLock::new(),
                    },
                )
            })
            .collect();

        Self {
            platform: Platform::Win32,
            repo_names,
            buckets,
        }
    }

    pub fn discovered_bucket_count(&self) -> usize {
        self.buckets.len()
    }

    pub fn repository_count(&self) -> usize {
        self.repo_names.len()
    }

    pub fn new_reader_pool(&self) -> SqPackReaderPool {
        SqPackReaderPool::default()
    }

    fn bucket_for_path(&self, path: &str) -> Option<(usize, u8)> {
        if self.repo_names.is_empty() {
            return None;
        }
        let mut parts = path.split('/');
        let cat_str = parts.next()?;
        let repo_token = parts.next()?;
        let cat = str_to_category(cat_str)? as u8;
        let repo_idx = self
            .repo_names
            .iter()
            .position(|name| name == repo_token)
            .unwrap_or(0);
        Some((repo_idx, cat))
    }

    fn get_or_load_bucket(&self, key: (usize, u8)) -> Option<&[LoadedIndex]> {
        let bucket = self.buckets.get(&key)?;
        Some(
            bucket
                .loaded
                .get_or_init(|| {
                    bucket
                        .paths
                        .iter()
                        .filter_map(|p| LoadedIndex::parse(p))
                        .collect()
                })
                .as_slice(),
        )
    }

    pub fn locate(&self, path: &str) -> Option<SqPackLocation> {
        let key = self.bucket_for_path(path)?;
        let bucket = self.get_or_load_bucket(key)?;
        let split_hashes = path
            .rfind('/')
            .map(|pos| (jamcrc_lower(&path[..pos]), jamcrc_lower(&path[pos + 1..])));
        let mut full_hash = None;
        for idx in bucket.iter() {
            if let Some(loc) = idx.lookup(path, split_hashes, &mut full_hash) {
                return Some(loc);
            }
        }
        None
    }

    pub fn exists(&self, path: &str) -> bool {
        self.locate(path).is_some()
    }

    pub fn read_location(
        &self,
        loc: &SqPackLocation,
        pool: &mut SqPackReaderPool,
    ) -> Result<Vec<u8>> {
        let reader = pool
            .reader_for(&loc.dat_path)
            .with_context(|| format!("Failed to open SqPack dat: {}", loc.dat_path.display()))?;
        SqPackData::read_from_reader(self.platform, reader, loc.offset)
            .with_context(|| format!("Failed to decompress SqPack block at 0x{:X}", loc.offset))
    }

    pub fn read_with_pool(&self, path: &str, pool: &mut SqPackReaderPool) -> Result<Vec<u8>> {
        let loc = self.locate(path).ok_or_else(|| {
            crate::diag::CoreError::new(
                "sqpack_file_not_found",
                format!("Failed to locate SqPack file: {path}"),
            )
        })?;
        self.read_location(&loc, pool)
            .with_context(|| format!("Failed to read SqPack file: {path}"))
    }
}
