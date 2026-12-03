use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use physis::Language;
use physis::excel::{Field, Row, Sheet};
use physis::resource::{Resource, SqPackResource};

use crate::bytes::normalize_path;
use crate::sqpack::{FastSqPack, SqPackReaderPool};
use crate::{exd_fast, pcb};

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
    pub resource: Option<SqPackResource>,
    fast: Arc<FastSqPack>,
    reader_pool: SqPackReaderPool,
    raw_cache: HashMap<String, (Arc<[u8]>, u64)>,
    raw_cache_clock: u64,
    pcb_cache: HashMap<String, Option<Arc<pcb::PcbMesh>>>,
    pub territory_bg: HashMap<u16, String>,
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
            return Err(crate::diag::CoreError::new(
                "missing_game_index",
                format!("Invalid FF14 game directory (missing exd/root.exl): {dir_str}"),
            )
            .with_operation("game_assets_open")
            .into());
        }

        let mut assets = Self {
            resource: Some(resource),
            fast,
            reader_pool: SqPackReaderPool::default(),
            raw_cache: HashMap::new(),
            raw_cache_clock: 0,
            pcb_cache: HashMap::new(),
            territory_bg: HashMap::new(),
            stain_linear_rgb: HashMap::new(),
            weather_names: BTreeMap::new(),
        };
        assets.load_excel_tables()?;
        Ok(assets)
    }

    pub fn fast_sqpack(&self) -> Arc<FastSqPack> {
        Arc::clone(&self.fast)
    }

    pub fn available_languages(&mut self) -> Vec<exd_fast::ExhLang> {
        exd_fast::detect_available_languages(&self.fast, &mut self.reader_pool)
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
        Err(crate::diag::CoreError::new(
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

        self.load_weather_names()?;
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

fn iter_sheet_rows(sheet: &Sheet) -> impl Iterator<Item = (u32, &Row)> {
    sheet.pages.iter().flat_map(|page| {
        page.entries
            .iter()
            .filter_map(|entry| entry.subrows.first().map(|(_, row)| (entry.id, row)))
    })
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
