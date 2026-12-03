pub mod builder;
pub mod employment_npc;
pub mod item_reader;
pub mod search;
pub mod sgb_scan;
pub mod taxonomy;
pub mod types;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;

use anyhow::Result;

use crate::assets::FastSqPack;
use crate::assets::exd_fast::ExhLang;
use crate::catalog::employment_npc::{
    EmploymentNpcRaceOption, ResolvedEmploymentNpcOption, resolve_permit_variant_in_options,
};
use crate::catalog::search::{CatalogQuery, search_furniture, slice_vase_range};
use crate::catalog::types::{
    AquariumFishCatalogEntry, AquariumTrimEntry, DistrictDefaultPreset, FixtureEntry,
    FixtureSlotKind, FurnitureEntry, HousingPileLimitRow, MaterialChoiceEntry, RenovationEntry,
    StainEntry,
};
use crate::db::{EmploymentNpcVariant, StoredHouseExterior};
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};

/// Selects the initial game-data language by matching the detected OS language against
/// the languages installed in the connected FFXIV client, falling back to English (`En`)
/// when the OS language is unavailable in the client.
pub fn select_default_language(available: &[ExhLang]) -> ExhLang {
    crate::i18n::resolve_initial_game_language(
        crate::i18n::detect_system_game_language(),
        available,
    )
}

/// Deterministic locale-aware game-data language selection for an explicit OS language hint.
pub fn select_default_language_for_locale(
    system_lang: Option<ExhLang>,
    available: &[ExhLang],
) -> ExhLang {
    crate::i18n::resolve_initial_game_language(system_lang, available)
}

/// Selects a secondary search-alias language (`En` or `Ja`) distinct from `primary`.
pub fn select_alias_language(primary: ExhLang, available: &[ExhLang]) -> Option<ExhLang> {
    let candidates: &[ExhLang] = if primary == ExhLang::En {
        &[ExhLang::Ja]
    } else {
        &[ExhLang::En, ExhLang::Ja]
    };
    candidates
        .iter()
        .copied()
        .find(|&lang| lang != primary && available.contains(&lang))
}

/// Hydrated, immutable FFXIV 7.58 housing catalog across indoor furniture, yard objects,
/// architectural fixtures, housing dyes, aquariums, vase/painting materials, renovations, and presets.
#[derive(Debug)]
pub struct HousingCatalog {
    pub active_lang: ExhLang,
    pub alias_lang: Option<ExhLang>,
    pub available_langs: Vec<ExhLang>,
    pub furniture: Vec<FurnitureEntry>,
    pub fixtures: Vec<FixtureEntry>,
    pub stains: Vec<StainEntry>,
    pub aquarium_fish: Vec<AquariumFishCatalogEntry>,
    pub aquarium_waters: Vec<(u8, String)>,
    pub aquarium_trims: Vec<AquariumTrimEntry>,
    pub material_choices: Vec<MaterialChoiceEntry>,
    pub renovations: Vec<RenovationEntry>,
    pub presets: Vec<DistrictDefaultPreset>,
    pub pile_limits: Vec<HousingPileLimitRow>,
    pub employment_npc_lists: HashMap<u32, Vec<EmploymentNpcRaceOption>>,
    furniture_index: HashMap<(ZoneScope, u16), usize>,
    furniture_item_index: HashMap<(ZoneScope, u32), usize>,
    pile_limit_index: [Option<u16>; 256],
    material_key_index: HashMap<u16, usize>,
    material_item_index: HashMap<u32, usize>,
    fixture_id_index: HashMap<(FixtureSlotKind, u32), usize>,
    fixture_item_index: HashMap<(FixtureSlotKind, u32), usize>,
    indexed_pile_len: usize,
    indexed_furniture_len: usize,
    indexed_material_len: usize,
    indexed_fixture_len: usize,
    stain_index: [Option<u16>; 256],
    vase_ranges: HashMap<u8, (u16, u16)>,
}

impl HousingCatalog {
    pub fn build_from_sqpack(
        fast: &Arc<FastSqPack>,
        requested_lang: Option<ExhLang>,
    ) -> Result<Self> {
        builder::build_catalog_from_sqpack(fast, requested_lang)
    }

    pub fn build_from_sqpack_with_extras(
        fast: &Arc<FastSqPack>,
        extras: &[Arc<FastSqPack>],
        requested_lang: Option<ExhLang>,
    ) -> Result<Self> {
        builder::build_catalog_from_sqpack_with_extras(fast, extras, requested_lang)
    }

    pub fn from_furniture_and_pile_limits(
        furniture: Vec<FurnitureEntry>,
        pile_limits: Vec<HousingPileLimitRow>,
    ) -> Self {
        let mut cat = Self {
            active_lang: ExhLang::None,
            alias_lang: None,
            available_langs: Vec::new(),
            furniture,
            fixtures: Vec::new(),
            stains: Vec::new(),
            aquarium_fish: Vec::new(),
            aquarium_waters: Vec::new(),
            aquarium_trims: Vec::new(),
            material_choices: Vec::new(),
            renovations: Vec::new(),
            presets: Vec::new(),
            pile_limits,
            employment_npc_lists: HashMap::new(),
            furniture_index: HashMap::new(),
            furniture_item_index: HashMap::new(),
            pile_limit_index: [None; 256],
            material_key_index: HashMap::new(),
            material_item_index: HashMap::new(),
            fixture_id_index: HashMap::new(),
            fixture_item_index: HashMap::new(),
            indexed_pile_len: 0,
            indexed_furniture_len: 0,
            indexed_material_len: 0,
            indexed_fixture_len: 0,
            stain_index: [None; 256],
            vase_ranges: HashMap::new(),
        };
        cat.rebuild_lookup_indices();
        cat
    }

    pub(crate) fn rebuild_lookup_indices(&mut self) {
        self.furniture_index.clear();
        self.furniture_item_index.clear();
        self.furniture_index.reserve(self.furniture.len());
        self.furniture_item_index.reserve(self.furniture.len());
        for (idx, entry) in self.furniture.iter().enumerate() {
            self.furniture_index
                .insert((entry.domain, entry.catalog_id), idx);
            if entry.item_id != 0 {
                self.furniture_item_index
                    .entry((entry.domain, entry.item_id))
                    .or_insert(idx);
            }
        }
        self.indexed_furniture_len = self.furniture.len();

        self.pile_limit_index = [None; 256];
        for (idx, row) in self.pile_limits.iter().enumerate() {
            let slot = usize::from(row.id);
            if self.pile_limit_index[slot].is_none()
                && let Ok(idx_u16) = u16::try_from(idx)
            {
                self.pile_limit_index[slot] = Some(idx_u16);
            }
        }
        self.indexed_pile_len = self.pile_limits.len();

        self.material_key_index.clear();
        self.material_item_index.clear();
        self.material_key_index.reserve(self.material_choices.len());
        self.material_item_index
            .reserve(self.material_choices.len());
        for (idx, mat) in self.material_choices.iter().enumerate() {
            if mat.vase_flower_row_id != 0 {
                self.material_key_index
                    .entry(mat.vase_flower_row_id)
                    .or_insert(idx);
            }
            if mat.item_id != 0 {
                self.material_item_index.entry(mat.item_id).or_insert(idx);
            }
        }
        self.indexed_material_len = self.material_choices.len();

        self.fixture_id_index.clear();
        self.fixture_item_index.clear();
        self.fixture_id_index.reserve(self.fixtures.len());
        self.fixture_item_index.reserve(self.fixtures.len());
        for (idx, fix) in self.fixtures.iter().enumerate() {
            if fix.fixture_id != 0 {
                self.fixture_id_index
                    .entry((fix.kind, fix.fixture_id))
                    .or_insert(idx);
            }
            if fix.item_id != 0 {
                self.fixture_item_index
                    .entry((fix.kind, fix.item_id))
                    .or_insert(idx);
            }
        }
        self.indexed_fixture_len = self.fixtures.len();
    }

    pub fn employment_npc_options(&self, npc_list_id: u32) -> &[EmploymentNpcRaceOption] {
        self.employment_npc_lists
            .get(&npc_list_id)
            .map_or(&[], Vec::as_slice)
    }

    pub fn resolve_permit_variant(
        &self,
        npc_list_id: u32,
        opt: Option<EmploymentNpcVariant>,
    ) -> Option<ResolvedEmploymentNpcOption> {
        let options = self.employment_npc_lists.get(&npc_list_id)?;
        resolve_permit_variant_in_options(options, opt)
    }

    pub fn pile_limit(&self, id: u8) -> Option<&HousingPileLimitRow> {
        if id == 0 {
            return None;
        }
        if let Some(idx) = self.pile_limit_index[usize::from(id)]
            && let Some(row) = self.pile_limits.get(usize::from(idx))
        {
            return Some(row);
        }
        let tail = self.indexed_pile_len.min(self.pile_limits.len());
        self.pile_limits[tail..].iter().find(|row| row.id == id)
    }

    pub const fn language_code(&self) -> &'static str {
        self.active_lang.code()
    }

    pub const fn language_label(&self) -> &'static str {
        self.active_lang.display_label()
    }

    pub fn furniture_by_catalog(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Option<&FurnitureEntry> {
        if let Some(&idx) = self.furniture_index.get(&(scope, catalog_id)) {
            return self.furniture.get(idx);
        }
        let tail = self.indexed_furniture_len.min(self.furniture.len());
        self.furniture[tail..]
            .iter()
            .find(|e| e.domain == scope && e.catalog_id == catalog_id)
    }

    pub fn furniture_by_item_id(&self, scope: ZoneScope, item_id: u32) -> Option<&FurnitureEntry> {
        if item_id == 0 {
            return None;
        }
        if let Some(&idx) = self.furniture_item_index.get(&(scope, item_id))
            && let Some(entry) = self.furniture.get(idx)
        {
            return Some(entry);
        }
        let tail = self.indexed_furniture_len.min(self.furniture.len());
        self.furniture[tail..]
            .iter()
            .find(|e| e.domain == scope && e.item_id == item_id)
    }

    pub fn furniture_by_name(&self, scope: ZoneScope, name: &str) -> Option<&FurnitureEntry> {
        self.furniture_matching_name(scope, name).next()
    }

    pub fn furniture_matching_name<'a>(
        &'a self,
        scope: ZoneScope,
        name: &str,
    ) -> impl Iterator<Item = &'a FurnitureEntry> + use<'a> {
        let folded = search::fold_text(name);
        self.furniture.iter().filter(move |e| {
            e.domain == scope
                && !folded.is_empty()
                && (e.name_folded == folded || e.alias_folded == folded)
        })
    }

    pub fn stain_by_id(&self, id: u8) -> Option<&StainEntry> {
        let idx = usize::from(self.stain_index[usize::from(id)]?);
        self.stains.get(idx)
    }

    pub fn closest_stain_for_rgb(&self, rgb: [u8; 3]) -> Option<u8> {
        let mut best: Option<(u8, i32)> = None;
        for s in &self.stains {
            if s.id == 0 || !s.is_housing_applicable {
                continue;
            }
            let dr = i32::from(s.srgb[0]) - i32::from(rgb[0]);
            let dg = i32::from(s.srgb[1]) - i32::from(rgb[1]);
            let db = i32::from(s.srgb[2]) - i32::from(rgb[2]);
            let dist_sq = dr * dr + dg * dg + db * db;
            if best.is_none_or(|(_, b_dist)| dist_sq < b_dist) {
                best = Some((s.id, dist_sq));
            }
        }
        best.map(|(id, _)| id)
    }

    pub fn material_by_key(&self, vase_flower_row_id: u16) -> Option<&MaterialChoiceEntry> {
        if vase_flower_row_id == 0 {
            return None;
        }
        if let Some(&idx) = self.material_key_index.get(&vase_flower_row_id)
            && let Some(mat) = self.material_choices.get(idx)
        {
            return Some(mat);
        }
        let tail = self.indexed_material_len.min(self.material_choices.len());
        self.material_choices[tail..]
            .iter()
            .find(|m| m.vase_flower_row_id == vase_flower_row_id)
    }

    pub fn material_by_item_id(&self, item_id: u32) -> Option<&MaterialChoiceEntry> {
        if item_id == 0 {
            return None;
        }
        if let Some(&idx) = self.material_item_index.get(&item_id)
            && let Some(mat) = self.material_choices.get(idx)
        {
            return Some(mat);
        }
        let tail = self.indexed_material_len.min(self.material_choices.len());
        self.material_choices[tail..]
            .iter()
            .find(|m| m.item_id == item_id)
    }

    pub fn fixture_by_id(&self, kind: FixtureSlotKind, fixture_id: u32) -> Option<&FixtureEntry> {
        if fixture_id == 0 {
            return None;
        }
        if let Some(&idx) = self.fixture_id_index.get(&(kind, fixture_id))
            && let Some(fix) = self.fixtures.get(idx)
        {
            return Some(fix);
        }
        let tail = self.indexed_fixture_len.min(self.fixtures.len());
        self.fixtures[tail..]
            .iter()
            .find(|f| f.kind == kind && f.fixture_id == fixture_id)
    }

    pub fn fixture_by_item_id(&self, kind: FixtureSlotKind, item_id: u32) -> Option<&FixtureEntry> {
        if item_id == 0 {
            return None;
        }
        if let Some(&idx) = self.fixture_item_index.get(&(kind, item_id))
            && let Some(fix) = self.fixtures.get(idx)
        {
            return Some(fix);
        }
        let tail = self.indexed_fixture_len.min(self.fixtures.len());
        self.fixtures[tail..]
            .iter()
            .find(|f| f.kind == kind && f.item_id == item_id)
    }

    pub fn fixture_by_name(&self, kind: FixtureSlotKind, name: &str) -> Option<&FixtureEntry> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let folded = search::fold_text(trimmed);
        self.fixtures.iter().find(|f| {
            f.kind == kind
                && (f.name.trim().eq_ignore_ascii_case(trimmed)
                    || f.alias_name.trim().eq_ignore_ascii_case(trimmed)
                    || f.name_folded == folded
                    || f.alias_folded == folded)
        })
    }

    pub fn preferred_english_name<'a>(&self, name: &'a str, alias: &'a str) -> &'a str {
        if self.active_lang == ExhLang::En {
            name
        } else if self.alias_lang == Some(ExhLang::En) && !alias.trim().is_empty() {
            alias
        } else {
            name
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn add_test_stain(&mut self, entry: StainEntry) {
        let idx = self.stains.len() as u16;
        let id = usize::from(entry.id);
        self.stains.push(entry);
        self.stain_index[id] = Some(idx);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn add_test_vase_material(
        &mut self,
        vase_kind: u8,
        range: (u16, u16),
        entry: MaterialChoiceEntry,
    ) {
        self.vase_ranges.insert(vase_kind, range);
        self.material_choices.push(entry);
    }

    pub fn trim_id_for_item(&self, item_id: u32) -> Option<u8> {
        self.aquarium_trims
            .iter()
            .find(|trim| trim.item_id == item_id)
            .map(|trim| trim.trim_id)
    }

    pub fn material_choices_for_vase(&self, vase_kind: u8) -> &[MaterialChoiceEntry] {
        let Some(&(start, end)) = self.vase_ranges.get(&vase_kind) else {
            return &[];
        };
        slice_vase_range(&self.material_choices, start, end)
    }

    pub fn default_preset(&self, place_name: u16, size: u8) -> Option<&DistrictDefaultPreset> {
        self.presets
            .iter()
            .find(|p| p.place_name_id == place_name && p.housing_size == size)
    }

    /// Returns a sensible default individual exterior set for `district` and `size`,
    /// preferring `HousingPreset` rows and falling back to individual default parts.
    pub fn default_exterior_for(
        &self,
        district: HousingDistrict,
        size: HouseSize,
    ) -> StoredHouseExterior {
        let Some(plot_size) = ExteriorEntrance::plot_size_index(size) else {
            return StoredHouseExterior::default();
        };
        let place_ids = district.preset_place_name_ids();
        if let Some(preset) = self.presets.iter().find(|p| {
            place_ids.contains(&p.place_name_id)
                && p.housing_size == plot_size
                && p.exterior_fixtures[0] > 0
                && p.exterior_fixtures[1] > 0
        }) {
            return preset.to_stored_exterior();
        }
        if let Some(preset) = self.presets.iter().find(|p| {
            p.housing_size == plot_size && p.exterior_fixtures[0] > 0 && p.exterior_fixtures[1] > 0
        }) {
            return preset.to_stored_exterior();
        }

        let first_part = |kind: FixtureSlotKind| -> u32 {
            self.fixtures_by_kind(kind)
                .find(|f| f.plot_size.is_none() || f.plot_size == Some(plot_size))
                .map_or(0, |f| f.fixture_id)
        };
        let candidate = StoredHouseExterior {
            roof_id: first_part(FixtureSlotKind::Roof),
            walls_id: first_part(FixtureSlotKind::ExteriorWall),
            windows_id: first_part(FixtureSlotKind::ExteriorWindow),
            door_id: first_part(FixtureSlotKind::ExteriorDoor),
            ..StoredHouseExterior::default()
        };
        if candidate != StoredHouseExterior::default()
            && self.active_united_exterior(&candidate, size).is_none()
        {
            return candidate;
        }
        StoredHouseExterior::default()
    }

    pub fn fixtures_by_kind(&self, kind: FixtureSlotKind) -> impl Iterator<Item = &FixtureEntry> {
        self.fixtures.iter().filter(move |f| f.kind == kind)
    }

    /// Iterates `HousingRenovation` themes matching `size`.
    pub fn renovations_for_size(&self, size: HouseSize) -> impl Iterator<Item = &RenovationEntry> {
        self.renovations
            .iter()
            .filter(move |r| r.matches_size(size))
    }

    pub fn active_united_exterior(
        &self,
        fixtures: &StoredHouseExterior,
        size: HouseSize,
    ) -> Option<&FixtureEntry> {
        let plot_size = ExteriorEntrance::plot_size_index(size)?;
        let parts = [
            fixtures.roof_id,
            fixtures.walls_id,
            fixtures.windows_id,
            fixtures.door_id,
            fixtures.roof_fixture_id,
            fixtures.wall_fixture_id,
            fixtures.above_door_banner_id,
            fixtures.fence_id,
        ];
        if parts == [0; 8] {
            return None;
        }
        self.fixtures_by_kind(FixtureSlotKind::UnitedExterior)
            .find(|entry| {
                entry.plot_size.is_none_or(|ps| ps == plot_size)
                    && entry.united_part_ids == Some(parts)
            })
    }

    pub fn search(&self, query: &CatalogQuery) -> Vec<usize> {
        search_furniture(&self.furniture, query)
    }
}

/// Non-blocking status of background `HousingCatalog` hydration.
#[derive(Debug)]
pub enum CatalogLoadState {
    Idle,
    Loading { requested_lang: Option<ExhLang> },
    Ready(Arc<HousingCatalog>),
    Failed(String),
}

struct LoadedCatalog {
    catalog: Arc<HousingCatalog>,
    elapsed: std::time::Duration,
    extra_clients: usize,
    requested_lang: Option<ExhLang>,
}

/// Asynchronous background loader for `HousingCatalog`, keeping startup and View mode zero-cost.
pub struct CatalogLoader {
    state: CatalogLoadState,
    rx: Option<Receiver<Result<LoadedCatalog>>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for CatalogLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl CatalogLoader {
    pub fn new() -> Self {
        Self {
            state: CatalogLoadState::Idle,
            rx: None,
            worker: None,
        }
    }

    pub fn spawn(fast: Arc<FastSqPack>, requested_lang: Option<ExhLang>) -> Self {
        Self::spawn_with_extras(fast, Vec::new(), requested_lang)
    }

    pub fn spawn_with_extras(
        fast: Arc<FastSqPack>,
        extras: Vec<Arc<FastSqPack>>,
        requested_lang: Option<ExhLang>,
    ) -> Self {
        let mut loader = Self::new();
        loader.reload_with_extras(fast, extras, requested_lang);
        loader
    }

    /// Starts or restarts background hydration (e.g. when switching display language at runtime).
    pub fn reload(&mut self, fast: Arc<FastSqPack>, requested_lang: Option<ExhLang>) {
        self.reload_with_extras(fast, Vec::new(), requested_lang);
    }

    /// Starts or restarts background hydration with additional client language packs.
    pub fn reload_with_extras(
        &mut self,
        fast: Arc<FastSqPack>,
        extras: Vec<Arc<FastSqPack>>,
        requested_lang: Option<ExhLang>,
    ) {
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("catalog-loader".to_owned())
            .spawn(move || {
                let started = std::time::Instant::now();
                let res =
                    HousingCatalog::build_from_sqpack_with_extras(&fast, &extras, requested_lang)
                        .map(|catalog| LoadedCatalog {
                            catalog: Arc::new(catalog),
                            elapsed: started.elapsed(),
                            extra_clients: extras.len(),
                            requested_lang,
                        });
                let _ = tx.send(res);
            });
        match handle {
            Ok(join) => {
                self.rx = Some(rx);
                self.worker = Some(join);
                self.state = CatalogLoadState::Loading { requested_lang };
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::catalog", os_error = err.raw_os_error(), "Failed to start catalog worker");
                self.rx = None;
                self.worker = None;
                self.state = CatalogLoadState::Failed(format!(
                    "Failed to spawn catalog loader thread: {err}"
                ));
            }
        }
    }

    pub fn poll(&mut self) -> &CatalogLoadState {
        let Some(rx) = &self.rx else {
            return &self.state;
        };
        match rx.try_recv() {
            Ok(Ok(loaded)) => {
                let catalog = loaded.catalog;
                let requested_lang = loaded.requested_lang;
                tracing::info!(target: "mirage_prism::catalog", language = catalog.language_code(),
                    requested_language = requested_lang.map(ExhLang::code), extra_clients = loaded.extra_clients,
                    furniture_count = catalog.furniture.len(), elapsed_ms = loaded.elapsed.as_millis() as u64,
                    "Catalog loaded");
                if requested_lang.is_some_and(|lang| lang != catalog.active_lang) {
                    tracing::warn!(target: "mirage_prism::catalog", language = catalog.language_code(),
                        requested_language = requested_lang.map(ExhLang::code), "Using fallback catalog language");
                }
                self.state = CatalogLoadState::Ready(catalog);
                self.rx = None;
                if let Some(handle) = self.worker.take() {
                    let _ = handle.join();
                }
            }
            Ok(Err(err)) => {
                tracing::error!(target: "mirage_prism::catalog", error_kind = crate::logging::error_kind(&err), "Catalog load failed");
                self.state = CatalogLoadState::Failed(format!("{err:#}"));
                self.rx = None;
                if let Some(handle) = self.worker.take() {
                    let _ = handle.join();
                }
            }
            Err(TryRecvError::Disconnected) => {
                tracing::error!(target: "mirage_prism::catalog", "Catalog worker disconnected");
                self.state = CatalogLoadState::Failed(
                    "Catalog loader worker terminated unexpectedly".to_owned(),
                );
                self.rx = None;
                if let Some(handle) = self.worker.take() {
                    let _ = handle.join();
                }
            }
            Err(TryRecvError::Empty) => {}
        }
        &self.state
    }
}
