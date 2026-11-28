use std::collections::{BTreeMap, HashMap};
use std::ffi::CStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use physis::excel::{Field, Sheet};
use physis::repository::{Category, Repository};
use physis::resource::{Resource, SqPackResource};
use physis::sqpack::{IndexType, SqPackData};
use physis::{Language, Platform};

use crate::scene::ids::ExteriorFixtureKind;

pub mod anim;
pub mod avfx;
pub mod chara;
pub mod env;
pub mod exd_fast;
pub mod housing_npc;
pub mod icon_loader;
pub mod light_clip;
pub mod mdl;
pub mod mtrl;
pub mod pcb;
pub(crate) mod sgb_directory;
pub mod shcd;
pub mod shpk;
pub mod skeleton;
pub mod spm;
pub mod tera;
pub mod tex;

pub fn read_u8(data: &[u8], off: usize) -> Result<u8> {
    data.get(off).copied().context("unexpected EOF (u8)")
}

pub fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .context("unexpected EOF (u16)")?
        .try_into()?;
    Ok(u16::from_le_bytes(bytes))
}

pub fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (u32)")?
        .try_into()?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_i32(data: &[u8], off: usize) -> Result<i32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (i32)")?
        .try_into()?;
    Ok(i32::from_le_bytes(bytes))
}

pub fn read_f32(data: &[u8], off: usize) -> Result<f32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (f32)")?
        .try_into()?;
    Ok(f32::from_le_bytes(bytes))
}

pub fn read_cstr(table: &[u8], off: usize) -> String {
    let Some(slice) = table.get(off..) else {
        return String::new();
    };
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

pub fn normalize_path(path: &str) -> String {
    path.trim().trim_start_matches('/').to_string()
}

/// FFXIV JamCRC/XivCrc32 (`!crc32(0xFFFFFFFF, s)`). Matches `physis::shpk::ShaderPackage::crc`.
pub fn xiv_crc(s: &str) -> u32 {
    physis::shpk::ShaderPackage::crc(s)
}

#[derive(Clone, Debug)]
pub struct InteriorFixtureEntry {
    pub model_key: u8,
    pub category: u8,
}

#[derive(Clone, Debug)]
pub struct ExteriorFixtureEntry {
    pub category: u8,
    pub path: String,
}

impl ExteriorFixtureEntry {
    fn from_columns(columns: &[Field]) -> Option<Self> {
        let category = field_u8(columns.get(1))?;
        if category == 0 {
            return None;
        }
        let path = columns.get(4)?.into_string()?.to_string();
        if !path.is_empty() {
            return Some(Self {
                category,
                path: normalize_path(&path),
            });
        }

        // HousingExterior procedural SGB paths (retail `sub_140E26D50`) when ModelPath is empty.
        let district = match field_u16(columns.get(2))? {
            20 => "com",
            22 => "s1h0",
            23 => "f1h0",
            24 => "w1h0",
            2402 => "e1h0",
            25 | 3712 => "r1h0",
            _ => return None,
        };
        let size = match field_u8(columns.get(3))? {
            0 => "s",
            1 => "m",
            2 => "l",
            254 => "co",
            _ => return None,
        };
        let model = field_u8(columns.first())?;
        let path = match category {
            1 => format!(
                "bgcommon/hou/dyna/{district}/{size}_rof/{model:04}/asset/{district}_{size}_rof{model:04}.sgb"
            ),
            2 => format!(
                "bgcommon/hou/dyna/{district}/{size}_wal/{model:04}/asset/{district}_{size}_wal{model:04}.sgb"
            ),
            3 => format!(
                "bgcommon/hou/dyna/{district}/wid/{model:04}/asset/{district}_{size}_wid{model:04}.sgb"
            ),
            4 => format!(
                "bgcommon/hou/dyna/{district}/dor/{model:04}/asset/{district}_{size}_dor{model:04}.sgb"
            ),
            5 => format!("bgcommon/hou/dyna/opt/rf/{model:04}/asset/opt_rf_m{model:04}.sgb"),
            6 => format!("bgcommon/hou/dyna/opt/wl/{model:04}/asset/opt_wl_m{model:04}.sgb"),
            7 => format!("bgcommon/hou/dyna/opt/sg/{model:04}/asset/opt_sg_m{model:04}.sgb"),
            8 => format!(
                "bgcommon/hou/dyna/{district}/c_fnc/{model:04}/asset/{district}_f_fnc{model:04}a.sgb"
            ),
            _ => return None,
        };
        Some(Self { category, path })
    }
}

/// Computes the candidate variant SGB path for an exterior part replacement (`sub_1406F61D0`):
/// preserves fence piece suffix (`a`/`b`/`c`/`d`) and swaps `_co` -> `_ca` for 2F balcony doors.
pub fn resolve_exterior_part_sgb_variant(
    base_path: &str,
    kind: ExteriorFixtureKind,
    default_slot_sgb: &str,
) -> Option<String> {
    let base = normalize_path(base_path);
    match kind {
        ExteriorFixtureKind::Fence => {
            let slot_stem = normalize_path(default_slot_sgb);
            let suffix = slot_stem.strip_suffix(".sgb")?.chars().next_back()?;
            if !matches!(suffix, 'a' | 'b' | 'c' | 'd') {
                return None;
            }
            let base_stem = base.strip_suffix(".sgb")?;
            let base_suffix = base_stem.chars().next_back()?;
            if !matches!(base_suffix, 'a' | 'b' | 'c' | 'd') || base_suffix == suffix {
                return None;
            }
            let prefix = &base_stem[..base_stem.len() - 1];
            Some(format!("{prefix}{suffix}.sgb"))
        }
        ExteriorFixtureKind::Door => {
            if default_slot_sgb.contains("_ca") && base.contains("_co") {
                Some(base.replace("_co", "_ca"))
            } else {
                None
            }
        }
        ExteriorFixtureKind::Roof
        | ExteriorFixtureKind::Wall
        | ExteriorFixtureKind::Window
        | ExteriorFixtureKind::RoofDecor
        | ExteriorFixtureKind::WallDecor
        | ExteriorFixtureKind::Signboard => None,
    }
}

#[derive(Clone, Debug)]
pub struct AquariumFishEntry {
    pub water_kind: u8,
    pub size: u8,
    pub item_id: u32,
    pub model_key: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct VaseFlowerEntry {
    pub sub_id: u16,
    pub flower_kind: u8,
    #[expect(
        dead_code,
        reason = "Keep the flower color column with the material selection row."
    )]
    pub color_idx: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct YardCatalogEntry {
    pub model_key: u16,
    pub item_id: u32,
}

#[derive(Clone, Debug)]
pub struct FurnitureCatalogEntry {
    pub model_key: u16,
    pub usage_type: u8,
    pub usage_parameter: u32,
    pub item_id: u32,
}

impl FurnitureCatalogEntry {
    pub fn employment_npc_list_id(&self) -> Option<u32> {
        (self.usage_type == 3).then_some(self.usage_parameter)
    }

    pub fn sgb_path(&self) -> String {
        format!(
            "bgcommon/hou/indoor/general/{0:04}/asset/fun_b0_m{0:04}.sgb",
            self.model_key
        )
    }
}

pub fn yard_sgb_path(model_key: u16) -> String {
    format!("bgcommon/hou/outdoor/general/{model_key:04}/asset/gar_b0_m{model_key:04}.sgb")
}

const JAMCRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let polynomial: u32 = 0xEDB8_8320;
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0usize;
        while j < 8 {
            if (c & 1) == 1 {
                c = polynomial ^ (c >> 1);
            } else {
                c >>= 1;
            }
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// Allocation-free lowercase JamCRC matching `physis::sqpack::SqPackIndex::calculate_partial_hash`
/// for ASCII paths (falls back to `to_lowercase()` for non-ASCII).
fn jamcrc_lower(s: &str) -> u32 {
    if s.is_ascii() {
        let mut c: u32 = 0xFFFF_FFFF;
        for &b in s.as_bytes() {
            let lb = b.to_ascii_lowercase();
            c = JAMCRC_TABLE[((c ^ u32::from(lb)) & 0xFF) as usize] ^ (c >> 8);
        }
        c
    } else {
        let lower = s.to_lowercase();
        let mut c: u32 = 0xFFFF_FFFF;
        for &b in lower.as_bytes() {
            c = JAMCRC_TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
        }
        c
    }
}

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
type LoadedIndexCache = HashMap<IndexBucketKey, Arc<Vec<LoadedIndex>>>;
type DiscoveredIndexMap = HashMap<IndexBucketKey, Vec<(u8, bool, PathBuf)>>;

/// Thread-safe, O(log N) binary-search SqPack reader with cached index discovery and buffered I/O.
pub struct FastSqPack {
    platform: Platform,
    repo_names: Vec<String>,
    discovered: HashMap<IndexBucketKey, Vec<PathBuf>>,
    loaded: RwLock<LoadedIndexCache>,
}

impl FastSqPack {
    #[cfg(test)]
    pub(crate) fn without_repositories_for_test(&self) -> Self {
        Self::new(Path::new("."), &[], self.platform)
    }

    pub(crate) fn new(game_dir: &Path, repositories: &[Repository], platform: Platform) -> Self {
        let repo_names: Vec<String> = repositories.iter().map(|r| r.name.clone()).collect();
        let mut discovered: DiscoveredIndexMap = HashMap::new();

        for (repo_idx, repo) in repositories.iter().enumerate() {
            let repo_dir = game_dir.join("sqpack").join(&repo.name);
            let Ok(entries) = fs::read_dir(&repo_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name_os = entry.file_name();
                let Some(name) = name_os.to_str() else {
                    continue;
                };
                let (is_index2, index_type) = if name.ends_with(".index2") {
                    (true, IndexType::Index2)
                } else if name.ends_with(".index") {
                    (false, IndexType::Index1)
                } else {
                    continue;
                };
                let Some(dot_pos) = name.find('.') else {
                    continue;
                };
                if dot_pos < 6 {
                    continue;
                }
                let Ok(cat_id) = u8::from_str_radix(&name[0..2], 16) else {
                    continue;
                };
                let Some(cat) = u8_to_category(cat_id) else {
                    continue;
                };
                let Ok(chunk) = name[4..dot_pos].parse::<u8>() else {
                    continue;
                };
                let expected = repo.index_filename(chunk, cat, index_type);
                if name.eq_ignore_ascii_case(&expected) {
                    discovered.entry((repo_idx, cat_id)).or_default().push((
                        chunk,
                        is_index2,
                        entry.path(),
                    ));
                }
            }
        }

        let discovered_paths = discovered
            .into_iter()
            .map(|(k, mut list)| {
                list.sort_by_key(|&(chunk, is_idx2, _)| (chunk, is_idx2));
                (k, list.into_iter().map(|(_, _, p)| p).collect())
            })
            .collect();

        Self {
            platform,
            repo_names,
            discovered: discovered_paths,
            loaded: RwLock::new(HashMap::new()),
        }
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

    fn get_or_load_bucket(&self, key: (usize, u8)) -> Option<Arc<Vec<LoadedIndex>>> {
        if let Ok(guard) = self.loaded.read()
            && let Some(bucket) = guard.get(&key)
        {
            return Some(Arc::clone(bucket));
        }
        let paths = self.discovered.get(&key)?;
        let parsed: Vec<LoadedIndex> = paths.iter().filter_map(|p| LoadedIndex::parse(p)).collect();
        let arc = Arc::new(parsed);
        if let Ok(mut guard) = self.loaded.write() {
            return Some(Arc::clone(guard.entry(key).or_insert(arc)));
        }
        Some(arc)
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
            crate::logging::ClassifiedError::new(
                "sqpack_file_not_found",
                format!("Failed to locate SqPack file: {path}"),
            )
        })?;
        self.read_location(&loc, pool)
            .with_context(|| format!("Failed to read SqPack file: {path}"))
    }
}

fn ends_with_ignore_ascii_case(haystack: &[u8], suffix: &[u8]) -> bool {
    haystack.len() >= suffix.len()
        && haystack[haystack.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn should_cache_raw(norm: &str) -> bool {
    let b = norm.as_bytes();
    !(ends_with_ignore_ascii_case(b, b".tex")
        || ends_with_ignore_ascii_case(b, b".shpk")
        || ends_with_ignore_ascii_case(b, b".shcd")
        || ends_with_ignore_ascii_case(b, b".mdl")
        || ends_with_ignore_ascii_case(b, b".pcb")
        || ends_with_ignore_ascii_case(b, b".avfx"))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SceneMtrlManifestEntry {
    pub path: String,
    pub any_clip: bool,
    pub bounded_dither: bool,
    pub movable: bool,
}

pub struct GameAssets {
    pub resource: Option<SqPackResource>,
    fast: Arc<FastSqPack>,
    reader_pool: SqPackReaderPool,
    raw_cache: HashMap<String, (Arc<[u8]>, u64)>,
    raw_cache_clock: u64,
    pcb_cache: HashMap<String, Option<Arc<pcb::PcbMesh>>>,
    scene_mdl_manifest: Vec<String>,
    scene_mtrl_manifest: Vec<SceneMtrlManifestEntry>,
    pub territory_bg: HashMap<u16, String>,
    pub furniture: HashMap<u16, FurnitureCatalogEntry>,
    pub yard_objects: HashMap<u16, YardCatalogEntry>,
    pub interior_fixtures: HashMap<u32, InteriorFixtureEntry>,
    pub exterior_fixtures: HashMap<u32, ExteriorFixtureEntry>,
    pub aquarium_fish: HashMap<u32, AquariumFishEntry>,
    pub vase_flowers: HashMap<u16, VaseFlowerEntry>,
    pub stain_linear_rgb: HashMap<u8, [f32; 3]>,
    pub weather_names: BTreeMap<u16, String>,
}

impl GameAssets {
    pub fn open(game_dir: &Path) -> Result<Self> {
        let dir_str = game_dir.to_string_lossy().into_owned();
        let resource = SqPackResource::from_existing(&dir_str);
        let fast = Arc::new(FastSqPack::new(
            game_dir,
            &resource.repositories,
            resource.platform(),
        ));
        let has_root_excel = fast.exists("exd/root.exl");
        tracing::debug!(target: "mirage_prism::assets::sqpack",
            operation = "sqpack_discovery", repositories = resource.repositories.len(),
            index_buckets = fast.discovered.len(), has_root_excel, "Checked game data indexes");
        if !has_root_excel {
            let detail = crate::logging::InputDiagnostic {
                operation: "game_assets_open",
                kind: "missing_game_index",
                field: None,
                index: None,
                item_id: None,
            };
            return Err(anyhow::Error::msg(crate::logging::InputContext::new(
                format!("Invalid FF14 game directory (missing exd/root.exl): {dir_str}"),
                detail,
            )));
        }

        let mut assets = Self {
            resource: Some(resource),
            fast,
            reader_pool: SqPackReaderPool::default(),
            raw_cache: HashMap::new(),
            raw_cache_clock: 0,
            pcb_cache: HashMap::new(),
            scene_mdl_manifest: Vec::new(),
            scene_mtrl_manifest: Vec::new(),
            territory_bg: HashMap::new(),
            furniture: HashMap::new(),
            yard_objects: HashMap::new(),
            interior_fixtures: HashMap::new(),
            exterior_fixtures: HashMap::new(),
            aquarium_fish: HashMap::new(),
            vase_flowers: HashMap::new(),
            stain_linear_rgb: HashMap::new(),
            weather_names: BTreeMap::new(),
        };
        assets.load_excel_tables()?;
        Ok(assets)
    }

    pub fn fast_sqpack(&self) -> Arc<FastSqPack> {
        Arc::clone(&self.fast)
    }

    pub fn log_opened(&mut self, game_dir: &Path) {
        crate::logging::mark_stage("assets_ready");
        if !tracing::enabled!(target: "mirage_prism::assets::sqpack", tracing::Level::INFO) {
            return;
        }
        let languages = exd_fast::detect_available_languages(&self.fast, &mut self.reader_pool);
        let mut version = String::new();
        let valid_version = File::open(game_dir.join("ffxivgame.ver"))
            .and_then(|file| file.take(65).read_to_string(&mut version))
            .is_ok_and(|bytes| bytes < 65)
            && !version.trim().is_empty()
            && version
                .trim()
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'.');
        tracing::info!(
            target: "mirage_prism::assets::sqpack",
            stage = "assets_ready", path = %game_dir.display(),
            game_version = valid_version.then(|| version.trim()),
            languages = (!languages.is_empty()).then(|| crate::game_path::format_languages_summary(&languages)).as_deref(),
            "Primary game assets opened"
        );
    }

    /// Drops the `physis::SqPackResource` Excel reader after startup tables finish loading,
    /// freeing ~15-30 MiB of redundant index buffers while `FastSqPack` handles runtime reads.
    pub fn drop_excel_reader(&mut self) {
        self.resource = None;
    }

    pub fn cap_reader_pool(&mut self, max_open: usize) {
        self.reader_pool.cap(max_open);
    }

    pub fn trim_raw_cache(&mut self, max_entries: usize) {
        if max_entries == 0 {
            self.clear_raw_cache();
            return;
        }
        if self.raw_cache.len() <= max_entries {
            return;
        }
        let mut entries: Vec<(u64, String)> = self
            .raw_cache
            .iter()
            .map(|(k, (_, stamp))| (*stamp, k.clone()))
            .collect();
        entries.sort_unstable_by_key(|(stamp, _)| *stamp);
        let to_remove = self.raw_cache.len().saturating_sub(max_entries);
        for (_, key) in entries.into_iter().take(to_remove) {
            self.raw_cache.remove(&key);
        }
        self.raw_cache.shrink_to_fit();
    }

    fn next_raw_stamp(&mut self) -> u64 {
        self.raw_cache_clock = self.raw_cache_clock.wrapping_add(1);
        self.raw_cache_clock
    }

    fn raw_cache_get(&mut self, norm: &str) -> Option<Arc<[u8]>> {
        let stamp = self.next_raw_stamp();
        let (bytes, last_used) = self.raw_cache.get_mut(norm)?;
        *last_used = stamp;
        Some(Arc::clone(bytes))
    }

    fn raw_cache_insert(&mut self, norm: String, bytes: Arc<[u8]>) {
        let stamp = self.next_raw_stamp();
        self.raw_cache.insert(norm, (bytes, stamp));
    }

    pub fn exists(&self, path: &str) -> bool {
        let norm = normalize_path(path);
        self.raw_cache.contains_key(&norm) || self.fast.exists(&norm)
    }

    pub fn read_shared(&mut self, path: &str) -> Result<Arc<[u8]>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache_get(&norm) {
            return Ok(cached);
        }
        let data = self.fast.read_with_pool(&norm, &mut self.reader_pool)?;
        let arc: Arc<[u8]> = Arc::from(data);
        if should_cache_raw(&norm) {
            self.raw_cache_insert(norm, Arc::clone(&arc));
        }
        Ok(arc)
    }

    pub fn read_uncached(&mut self, path: &str) -> Result<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache_get(&norm) {
            return Ok(cached.to_vec());
        }
        self.fast.read_with_pool(&norm, &mut self.reader_pool)
    }

    pub fn try_read_uncached(&mut self, path: &str) -> Option<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache_get(&norm) {
            return Some(cached.to_vec());
        }
        self.fast.read_with_pool(&norm, &mut self.reader_pool).ok()
    }

    pub fn clear_raw_cache(&mut self) {
        self.raw_cache.clear();
        self.raw_cache.shrink_to_fit();
    }

    pub fn load_pcb(&mut self, path: &str) -> Option<Arc<pcb::PcbMesh>> {
        let norm = normalize_path(path);
        if norm.is_empty() {
            return None;
        }
        if let Some(cached) = self.pcb_cache.get(&norm) {
            return cached.clone();
        }
        let parsed = self
            .try_read_uncached(&norm)
            .and_then(|bytes| pcb::PcbMesh::parse(&bytes))
            .map(Arc::new);
        self.pcb_cache.insert(norm, parsed.clone());
        parsed
    }

    pub fn set_scene_prefetch_manifest(
        &mut self,
        mdls: Vec<String>,
        mtrls: Vec<SceneMtrlManifestEntry>,
    ) {
        self.scene_mdl_manifest = mdls;
        self.scene_mtrl_manifest = mtrls;
    }

    pub fn take_scene_mdl_manifest(&mut self) -> Vec<String> {
        std::mem::take(&mut self.scene_mdl_manifest)
    }

    pub fn take_scene_mtrl_manifest(&mut self) -> Vec<SceneMtrlManifestEntry> {
        std::mem::take(&mut self.scene_mtrl_manifest)
    }

    pub fn read_bytes(&mut self, path: &str) -> Result<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache_get(&norm) {
            return Ok(cached.to_vec());
        }
        let data = self.fast.read_with_pool(&norm, &mut self.reader_pool)?;
        if should_cache_raw(&norm) {
            self.raw_cache_insert(norm, Arc::from(data.as_slice()));
        }
        Ok(data)
    }

    pub fn try_read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache_get(&norm) {
            return Some(cached.to_vec());
        }
        let data = self
            .fast
            .read_with_pool(&norm, &mut self.reader_pool)
            .ok()?;
        if should_cache_raw(&norm) {
            self.raw_cache_insert(norm, Arc::from(data.as_slice()));
        }
        Some(data)
    }

    fn read_sheet_any(&mut self, name: &str) -> Result<Sheet> {
        let resource = self
            .resource
            .as_mut()
            .context("Excel reader has been dropped via drop_excel_reader()")?;
        let exh = resource
            .read_excel_sheet_header(name)
            .with_context(|| format!("Missing EXH for {name}"))?;
        for lang in [Language::None, Language::English, Language::Japanese] {
            if exh.languages.contains(&lang)
                && let Ok(sheet) = resource.read_excel_sheet(&exh, name, lang)
            {
                return Ok(sheet);
            }
        }
        if let Some(&lang) = exh.languages.first() {
            return resource
                .read_excel_sheet(&exh, name, lang)
                .with_context(|| format!("Failed reading Excel sheet {name}"));
        }
        Err(crate::logging::ClassifiedError::new(
            "missing_sheet_languages",
            format!("No language pages in Excel sheet {name}"),
        )
        .into())
    }

    fn load_excel_tables(&mut self) -> Result<()> {
        let tt = self.read_sheet_any("TerritoryType")?;
        for (row_id, row) in iter_sheet_rows(&tt) {
            if let Ok(id) = u16::try_from(row_id)
                && let Some(bg) = row.columns.get(1).and_then(Field::into_string)
            {
                let bg_s = bg.to_string();
                if !bg_s.is_empty() {
                    self.territory_bg.insert(id, bg_s);
                }
            }
        }

        let hf = self.read_sheet_any("HousingFurniture")?;
        for (row_id, row) in iter_sheet_rows(&hf) {
            let model_key = field_u16(row.columns.first()).unwrap_or(0);
            let item_id = field_u32(row.columns.get(7)).unwrap_or(0);
            if model_key > 0 {
                let catalog_id = (row_id & 0xFFFF) as u16;
                self.furniture.insert(
                    catalog_id,
                    FurnitureCatalogEntry {
                        model_key,
                        usage_type: field_u8(row.columns.get(2)).unwrap_or(0),
                        usage_parameter: field_u32(row.columns.get(3)).unwrap_or(0),
                        item_id,
                    },
                );
            }
        }

        let hi = self.read_sheet_any("HousingInterior")?;
        for (row_id, row) in iter_sheet_rows(&hi) {
            let model_key = field_u8(row.columns.first()).unwrap_or(0);
            let category = field_u8(row.columns.get(1)).unwrap_or(0);
            if model_key > 0 {
                self.interior_fixtures.insert(
                    row_id,
                    InteriorFixtureEntry {
                        model_key,
                        category,
                    },
                );
            }
        }

        let he = self.read_sheet_any("HousingExterior")?;
        for (row_id, row) in iter_sheet_rows(&he) {
            if let Some(entry) = ExteriorFixtureEntry::from_columns(&row.columns) {
                self.exterior_fixtures.insert(row_id, entry);
            }
        }

        let af = self.read_sheet_any("AquariumFish")?;
        for (row_id, row) in iter_sheet_rows(&af) {
            let water_kind = field_u8(row.columns.first()).unwrap_or(0);
            let size = field_u8(row.columns.get(1)).unwrap_or(0);
            let item_id = field_u32(row.columns.get(2)).unwrap_or(0);
            let model_key = field_u16(row.columns.get(3)).unwrap_or(0);
            if model_key > 0 && size > 0 {
                self.aquarium_fish.insert(
                    row_id,
                    AquariumFishEntry {
                        water_kind,
                        size,
                        item_id,
                        model_key,
                    },
                );
            }
        }

        let vf = self.read_sheet_any("VaseFlower")?;
        for (row_id, row) in iter_sheet_rows(&vf) {
            if let Ok(key) = u16::try_from(row_id)
                && let Some(sub_id) = field_u16(row.columns.first())
                && sub_id > 0
            {
                let flower_kind = field_u8(row.columns.get(1)).unwrap_or(0);
                let color_idx = field_u8(row.columns.get(2)).unwrap_or(0);
                self.vase_flowers.insert(
                    key,
                    VaseFlowerEntry {
                        sub_id,
                        flower_kind,
                        color_idx,
                    },
                );
            }
        }

        let st = self.read_sheet_any("Stain")?;
        for (row_id, row) in iter_sheet_rows(&st) {
            if let Ok(id) = u8::try_from(row_id)
                && id > 0
                && let Some(argb) = field_u32(row.columns.first())
            {
                let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
                let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
                let b = (argb & 0xFF) as f32 / 255.0;
                // Matches Client::Graphics::Scene::BgObject::TrySetStainColor ((c / 255)^2)
                self.stain_linear_rgb.insert(id, [r * r, g * g, b * b]);
            }
        }

        self.load_yard_objects()?;
        self.load_weather_names()?;
        Ok(())
    }

    fn load_yard_objects(&mut self) -> Result<()> {
        let Ok(hy) = self.read_sheet_any("HousingYardObject") else {
            return Ok(());
        };
        for (row_id, row) in iter_sheet_rows(&hy) {
            let model_key = field_u16(row.columns.first()).unwrap_or(0);
            if model_key > 0 {
                let catalog_id = (row_id & 0xFFFF) as u16;
                self.yard_objects.insert(
                    catalog_id,
                    YardCatalogEntry {
                        model_key,
                        item_id: field_u32(row.columns.get(6)).unwrap_or(0),
                    },
                );
            }
        }
        Ok(())
    }

    fn load_weather_names(&mut self) -> Result<()> {
        let weather = self.read_sheet_any("Weather")?;
        for (row_id, row) in iter_sheet_rows(&weather) {
            if let Ok(id) = u16::try_from(row_id)
                && id > 0
                && let Some(name) = row.columns.get(1).and_then(Field::into_string)
            {
                let text = name.to_string();
                if !text.is_empty() {
                    self.weather_names.insert(id, text);
                }
            }
        }
        Ok(())
    }

    pub fn interior_fixture_mtrl(&self, fixture_id: u32, expected_cat: u8) -> Option<String> {
        let entry = self.interior_fixtures.get(&fixture_id)?;
        if entry.category != expected_cat {
            return None;
        }
        match expected_cat {
            9 => Some(format!(
                "bgcommon/hou/dyna/mat/wl/{0:04}/material/rom_wl_2{0:04}a.mtrl",
                entry.model_key
            )),
            10 => Some(format!(
                "bgcommon/hou/dyna/mat/fl/{0:04}/material/rom_fl_2{0:04}a.mtrl",
                entry.model_key
            )),
            _ => None,
        }
    }

    pub fn interior_chandelier_sgb(&self, fixture_id: u32) -> Option<String> {
        let entry = self.interior_fixtures.get(&fixture_id)?;
        if entry.category != 11 {
            return None;
        }
        Some(format!(
            "bgcommon/hou/dyna/lmp/lp/{0:04}/asset/lmp_s0_m{0:04}.sgb",
            entry.model_key
        ))
    }

    pub fn interior_window_sgb(&mut self, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?.clone();
        if entry.category != 3 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_ci_"));
        self.exists(&cand).then_some(cand)
    }

    pub fn interior_door_sgb(&mut self, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?.clone();
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_ci_"));
        self.exists(&cand).then_some(cand)
    }

    pub fn interior_door_back_sgb(&mut self, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?.clone();
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_cb_"));
        self.exists(&cand).then_some(cand)
    }

    pub fn exterior_part_sgb(
        &self,
        fixture_id: u32,
        kind: ExteriorFixtureKind,
        default_slot_sgb: &str,
    ) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?;
        if entry.category != kind.exd_category() {
            return None;
        }
        if let Some(variant) =
            resolve_exterior_part_sgb_variant(&entry.path, kind, default_slot_sgb)
            && self.exists(&variant)
        {
            return Some(variant);
        }
        self.exists(&entry.path).then(|| entry.path.clone())
    }

    pub fn housing_item_id(
        &self,
        scope: crate::scene::ids::ZoneScope,
        catalog_id: u16,
    ) -> Option<u32> {
        match scope {
            crate::scene::ids::ZoneScope::Interior => {
                self.furniture.get(&catalog_id).map(|f| f.item_id)
            }
            crate::scene::ids::ZoneScope::Exterior => self
                .yard_objects
                .get(&catalog_id)
                .map(|entry| entry.item_id),
        }
    }

    pub fn furniture_sgb_path(&self, catalog_id: u16) -> Option<String> {
        self.furniture
            .get(&catalog_id)
            .map(FurnitureCatalogEntry::sgb_path)
    }

    pub fn yard_object_sgb_path(&self, catalog_id: u16) -> Option<String> {
        self.yard_objects
            .get(&catalog_id)
            .map(|entry| yard_sgb_path(entry.model_key))
    }

    pub fn resolve_custom_material(
        &mut self,
        default_mtrl: &str,
        material_item_key: u16,
    ) -> Option<String> {
        if material_item_key == 0 || !default_mtrl.contains("/0000/") {
            return None;
        }
        let sub_id = self.vase_flowers.get(&material_item_key)?.sub_id;
        let replacement = format!("{sub_id:04}");
        let cand = default_mtrl.replace("0000", &replacement);
        if self.exists(&cand) {
            return Some(cand);
        }
        let dir_only = default_mtrl.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != cand && self.exists(&dir_only) {
            return Some(dir_only);
        }
        None
    }

    pub fn resolve_custom_sgb(
        &mut self,
        default_sgb: &str,
        material_item_key: u16,
    ) -> Option<String> {
        if material_item_key == 0 || !default_sgb.contains("0000") {
            return None;
        }
        let entry = *self.vase_flowers.get(&material_item_key)?;
        let replacement = format!("{:04}", entry.sub_id);
        if entry.flower_kind > 0 && default_sgb.contains("_f0_m0000") {
            let flower_cand = default_sgb
                .replace("/0000/", &format!("/{replacement}/"))
                .replace(
                    "_f0_m0000",
                    &format!("_f{}_m{replacement}", entry.flower_kind),
                );
            if flower_cand != default_sgb && self.exists(&flower_cand) {
                return Some(flower_cand);
            }
        }
        let cand = default_sgb.replace("0000", &replacement);
        if cand != default_sgb && self.exists(&cand) {
            return Some(cand);
        }
        let dir_only = default_sgb.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != default_sgb && dir_only != cand && self.exists(&dir_only) {
            return Some(dir_only);
        }
        None
    }

    fn resolve_aquarium_sub_sgb(
        &mut self,
        default_sgb: &str,
        sub_marker: &str,
        id: u8,
    ) -> Option<String> {
        if id == 0 || !default_sgb.contains(sub_marker) {
            return None;
        }
        let rep = format!("{id:04}");
        [
            default_sgb.replace("0000", &rep),
            default_sgb.replace("m0000", &format!("m{rep}")),
        ]
        .into_iter()
        .find(|cand| cand != default_sgb && self.exists(cand))
    }

    pub fn resolve_aquarium_trim_sgb(&mut self, default_sgb: &str, trim_id: u8) -> Option<String> {
        self.resolve_aquarium_sub_sgb(default_sgb, "/aqa/", trim_id)
    }

    pub fn resolve_aquarium_water_sgb(
        &mut self,
        default_sgb: &str,
        water_id: u8,
    ) -> Option<String> {
        self.resolve_aquarium_sub_sgb(default_sgb, "/wat/", water_id)
    }

    pub fn resolve_aquarium_fish_sgb(&mut self, fish_id: u32) -> Option<String> {
        if fish_id == 0 {
            return None;
        }
        let entry = self.aquarium_fish.get(&fish_id).cloned().or_else(|| {
            self.aquarium_fish
                .values()
                .find(|e| e.item_id == fish_id)
                .cloned()
        })?;
        let size_str = match entry.size {
            1 => "sm",
            2 => "mi",
            3 => "la",
            4 => "ll",
            _ => return None,
        };
        let cand = format!(
            "bgcommon/hou/indoor/gyo/{size_str}/{0:04}/asset/fsh_{size_str}_m{0:04}.sgb",
            entry.model_key
        );
        self.exists(&cand).then_some(cand)
    }

    pub fn stain_rgb(&self, stain_id: u8) -> [f32; 3] {
        if stain_id == 0 {
            return [1.0, 1.0, 1.0];
        }
        self.stain_linear_rgb
            .get(&stain_id)
            .copied()
            .unwrap_or([1.0, 1.0, 1.0])
    }
}

fn iter_sheet_rows(sheet: &Sheet) -> impl Iterator<Item = (u32, &physis::excel::Row)> {
    sheet.pages.iter().flat_map(|page| {
        page.entries
            .iter()
            .filter_map(|entry| entry.subrows.first().map(|(_, row)| (entry.id, row)))
    })
}

fn field_u8(field: Option<&Field>) -> Option<u8> {
    match field? {
        Field::UInt8(v) => Some(*v),
        Field::Int8(v) if *v >= 0 => Some(*v as u8),
        Field::UInt16(v) => u8::try_from(*v).ok(),
        Field::UInt32(v) => u8::try_from(*v).ok(),
        _ => None,
    }
}

fn field_u16(field: Option<&Field>) -> Option<u16> {
    match field? {
        Field::UInt16(v) => Some(*v),
        Field::UInt8(v) => Some(u16::from(*v)),
        Field::Int16(v) if *v >= 0 => Some(*v as u16),
        Field::UInt32(v) => u16::try_from(*v).ok(),
        _ => None,
    }
}

fn field_u32(field: Option<&Field>) -> Option<u32> {
    match field? {
        Field::UInt32(v) => Some(*v),
        Field::Int32(v) if *v >= 0 => Some(*v as u32),
        Field::UInt16(v) => Some(u32::from(*v)),
        Field::UInt8(v) => Some(u32::from(*v)),
        _ => None,
    }
}

/// Safe wrapper for converting an optional SQLite C string pointer.
pub unsafe fn cstr_to_string(ptr: *const std::os::raw::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: The caller supplies a live NUL-terminated SQLite column until the next step or finalize.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod fast_sqpack_tests {
    use super::*;
    use physis::sqpack::SqPackIndex;

    #[test]
    fn jamcrc_lower_matches_physis() {
        let samples = [
            "exd/root.exl",
            "shader/sm5/compute/CopyEnvLocation.shcd",
            "bgcommon/hou/indoor/general/0001/asset/fun_b0_m0001.sgb",
            "bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb",
            "COMMON/GRAPHICS/COMMON_SHADER_PARAM.SPM",
        ];
        for s in samples {
            assert_eq!(
                jamcrc_lower(s),
                SqPackIndex::calculate_partial_hash(s),
                "hash mismatch for {s}"
            );
        }
    }
}
