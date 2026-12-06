use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;

use crate::bytes::normalize_path;
use crate::env::ZoneWeatherPreset;
use crate::sqpack::{FastSqPack, SqPackReaderPool};
use crate::{exd_fast, pcb};

const MAX_MDL_STAGING_BYTES: usize = 64 * 1024 * 1024;
type SkylightDbMap = HashMap<u16, Vec<[[f32; 4]; 3]>>;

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

pub struct GameAssets {
    fast: Arc<FastSqPack>,
    reader_pool: SqPackReaderPool,
    raw_cache: HashMap<String, (Arc<[u8]>, u64)>,
    raw_cache_clock: u64,
    mdl_staging: HashMap<String, Arc<[u8]>>,
    mdl_staging_bytes: usize,
    pcb_cache: HashMap<String, Option<Arc<pcb::PcbMesh>>>,
    skylight_cache: Option<Option<Arc<SkylightDbMap>>>,
    studio_precip_cache: HashMap<(u16, u16), Option<ZoneWeatherPreset>>,
    pub territory_bg: HashMap<u16, String>,
    pub stain_linear_rgb: HashMap<u8, [f32; 3]>,
    pub weather_names: BTreeMap<u16, String>,
}

impl GameAssets {
    pub fn open(game_dir: &Path) -> Result<Self> {
        let dir_str = game_dir.to_string_lossy().into_owned();
        let fast = Arc::new(FastSqPack::open_game_dir(game_dir));
        let has_root_excel = fast.exists("exd/root.exl");
        tracing::debug!(target: "mirage_prism::assets::sqpack",
            operation = "sqpack_discovery", repositories = fast.repository_count(),
            index_buckets = fast.discovered_bucket_count(), has_root_excel, "Checked game data indexes");
        if !has_root_excel {
            return Err(crate::diag::CoreError::new(
                "missing_game_index",
                format!("Invalid FF14 game directory (missing exd/root.exl): {dir_str}"),
            )
            .with_operation("game_assets_open")
            .into());
        }

        let mut assets = Self {
            fast,
            reader_pool: SqPackReaderPool::default(),
            raw_cache: HashMap::new(),
            raw_cache_clock: 0,
            mdl_staging: HashMap::new(),
            mdl_staging_bytes: 0,
            pcb_cache: HashMap::new(),
            skylight_cache: None,
            studio_precip_cache: HashMap::new(),
            territory_bg: HashMap::new(),
            stain_linear_rgb: HashMap::new(),
            weather_names: BTreeMap::new(),
        };
        spawn_index_preload(&assets.fast);
        assets.load_excel_tables()?;
        Ok(assets)
    }

    pub fn fast_sqpack(&self) -> Arc<FastSqPack> {
        Arc::clone(&self.fast)
    }

    pub fn available_languages(&mut self) -> Vec<exd_fast::ExhLang> {
        exd_fast::detect_available_languages(&self.fast, &mut self.reader_pool)
    }

    /// Retained as a no-op since startup Excel tables are read directly via `exd_fast` + `FastSqPack`.
    pub fn drop_excel_reader(&mut self) {}

    pub fn read_and_stage_mdl(&mut self, path: &str) -> Option<Arc<[u8]>> {
        let norm = normalize_path(path);
        if let Some(staged) = self.mdl_staging.get(&norm) {
            return Some(Arc::clone(staged));
        }
        let data = self
            .fast
            .read_with_pool(&norm, &mut self.reader_pool)
            .ok()?;
        let arc: Arc<[u8]> = Arc::from(data);
        if self.mdl_staging_bytes.saturating_add(arc.len()) <= MAX_MDL_STAGING_BYTES {
            self.mdl_staging_bytes += arc.len();
            self.mdl_staging.insert(norm, Arc::clone(&arc));
        }
        Some(arc)
    }

    /// True when `path` is already staged (see `read_and_stage_mdl`).
    pub fn is_mdl_staged(&self, path: &str) -> bool {
        self.mdl_staging.contains_key(&normalize_path(path))
    }

    /// Stages MDL bytes read elsewhere (e.g. on the worker pool) under the same byte budget as
    /// `read_and_stage_mdl`. Returns false when the budget is full or the path is already staged.
    pub fn stage_mdl_bytes(&mut self, path: &str, bytes: Arc<[u8]>) -> bool {
        let norm = normalize_path(path);
        if self.mdl_staging.contains_key(&norm)
            || self.mdl_staging_bytes.saturating_add(bytes.len()) > MAX_MDL_STAGING_BYTES
        {
            return false;
        }
        self.mdl_staging_bytes += bytes.len();
        self.mdl_staging.insert(norm, bytes);
        true
    }

    pub fn take_staged_mdl(&mut self, path: &str) -> Option<Arc<[u8]>> {
        let norm = normalize_path(path);
        let staged = self.mdl_staging.remove(&norm)?;
        self.mdl_staging_bytes = self.mdl_staging_bytes.saturating_sub(staged.len());
        Some(staged)
    }

    pub fn clear_mdl_staging(&mut self) {
        self.mdl_staging.clear();
        self.mdl_staging.shrink_to_fit();
        self.mdl_staging_bytes = 0;
    }

    pub fn cached_skylight_db(&self) -> Option<Option<&Arc<SkylightDbMap>>> {
        self.skylight_cache.as_ref().map(|inner| inner.as_ref())
    }

    pub fn set_skylight_db_cache(&mut self, db: Option<Arc<SkylightDbMap>>) {
        self.skylight_cache = Some(db);
    }

    pub fn cached_studio_precip(
        &self,
        territory_id: u16,
        weather_id: u16,
    ) -> Option<Option<&ZoneWeatherPreset>> {
        self.studio_precip_cache
            .get(&(territory_id, weather_id))
            .map(|opt| opt.as_ref())
    }

    pub fn insert_studio_precip_cache(
        &mut self,
        territory_id: u16,
        weather_id: u16,
        preset: Option<ZoneWeatherPreset>,
    ) {
        self.studio_precip_cache
            .insert((territory_id, weather_id), preset);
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

    /// Returns raw-cached bytes for `path` without touching SqPack.
    pub fn raw_cached(&mut self, path: &str) -> Option<Arc<[u8]>> {
        self.raw_cache_get(&normalize_path(path))
    }

    /// Inserts bytes read elsewhere into the raw cache, following the same policy as `read_bytes`
    /// (textures, shaders, models and similar large assets are never raw-cached).
    pub fn cache_raw_bytes(&mut self, path: &str, bytes: Arc<[u8]>) {
        let norm = normalize_path(path);
        if should_cache_raw(&norm) && !self.raw_cache.contains_key(&norm) {
            self.raw_cache_insert(norm, bytes);
        }
    }

    pub fn clear_raw_cache(&mut self) {
        self.raw_cache.clear();
        self.raw_cache.shrink_to_fit();
        self.clear_mdl_staging();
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

    fn load_excel_tables(&mut self) -> Result<()> {
        let territory_bg = &mut self.territory_bg;
        exd_fast::read_sheet_rows(
            &self.fast,
            &mut self.reader_pool,
            "TerritoryType",
            exd_fast::ExhLang::None,
            |row_id, row| {
                if let Ok(id) = u16::try_from(row_id) {
                    let bg = row.string(1);
                    if !bg.is_empty() {
                        territory_bg.insert(id, bg);
                    }
                }
            },
        )?;

        let stain_linear_rgb = &mut self.stain_linear_rgb;
        exd_fast::read_sheet_rows(
            &self.fast,
            &mut self.reader_pool,
            "Stain",
            exd_fast::ExhLang::None,
            |row_id, row| {
                if let Ok(id) = u8::try_from(row_id)
                    && id > 0
                {
                    let argb = row.u32(0);
                    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
                    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
                    let b = (argb & 0xFF) as f32 / 255.0;
                    // Matches Client::Graphics::Scene::BgObject::TrySetStainColor ((c / 255)^2)
                    stain_linear_rgb.insert(id, [r * r, g * g, b * b]);
                }
            },
        )?;

        self.load_weather_names()?;
        Ok(())
    }

    fn load_weather_names(&mut self) -> Result<()> {
        let weather_names = &mut self.weather_names;
        exd_fast::read_sheet_rows(
            &self.fast,
            &mut self.reader_pool,
            "Weather",
            exd_fast::ExhLang::None,
            |row_id, row| {
                if let Ok(id) = u16::try_from(row_id)
                    && id > 0
                {
                    let text = row.string(1);
                    if !text.is_empty() {
                        weather_names.insert(id, text);
                    }
                }
            },
        )?;
        Ok(())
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

/// Parses the scene-critical SqPack indexes on a background thread while Excel tables load.
fn spawn_index_preload(fast: &Arc<FastSqPack>) {
    let fast = Arc::clone(fast);
    let spawned = std::thread::Builder::new()
        .name("mirage-sqpack-index".to_owned())
        .spawn(move || {
            let started = std::time::Instant::now();
            let indexes = fast.preload_buckets(&crate::sqpack::SCENE_INDEX_CATEGORIES);
            tracing::debug!(target: "mirage_prism::assets::sqpack",
                operation = "sqpack_index_preload", indexes,
                elapsed_ms = started.elapsed().as_secs_f64() * 1000.0, "Preloaded scene indexes");
        });
    if let Err(error) = spawned {
        tracing::debug!(target: "mirage_prism::assets::sqpack",
            operation = "sqpack_index_preload", %error, "Index preload thread unavailable");
    }
}
