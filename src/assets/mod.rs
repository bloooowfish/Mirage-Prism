use std::collections::{BTreeMap, HashMap};
use std::ffi::CStr;
use std::path::Path;

use anyhow::{Context, Result, bail};
use physis::Language;
use physis::excel::{Field, Sheet};
use physis::resource::{Resource, SqPackResource};

pub mod avfx;
pub mod env;
pub mod light_clip;
pub mod mdl;
pub mod mtrl;
pub mod shcd;
pub mod shpk;
pub mod skeleton;
pub mod spm;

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

        // HousingExterior can describe a window or door entirely by its columns.
        let part = match category {
            3 => "wid",
            4 => "dor",
            _ => return None,
        };
        let district = match field_u16(columns.get(2))? {
            20 => "com",
            22 => "s1h0",
            23 => "f1h0",
            24 => "w1h0",
            2402 => "e1h0",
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
        let path = format!(
            "bgcommon/hou/dyna/{district}/{part}/{model:04}/asset/{district}_{size}_{part}{model:04}.sgb"
        );
        Some(Self { category, path })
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

#[derive(Clone, Debug)]
pub struct FurnitureCatalogEntry {
    pub model_key: u16,
    pub usage_type: u8,
    pub usage_parameter: u32,
    #[expect(
        dead_code,
        reason = "Keep the source item ID with the furniture catalog row."
    )]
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

pub struct GameAssets {
    pub resource: SqPackResource,
    raw_cache: HashMap<String, Vec<u8>>,
    pub territory_bg: HashMap<u16, String>,
    pub furniture: HashMap<u16, FurnitureCatalogEntry>,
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
        let mut resource = SqPackResource::from_existing(&dir_str);
        if !resource.exists("exd/root.exl") {
            bail!("Invalid FF14 game directory (missing exd/root.exl): {dir_str}");
        }

        let mut assets = Self {
            resource,
            raw_cache: HashMap::new(),
            territory_bg: HashMap::new(),
            furniture: HashMap::new(),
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

    pub fn read_bytes(&mut self, path: &str) -> Result<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache.get(&norm) {
            return Ok(cached.clone());
        }
        let data = self
            .resource
            .read(&norm)
            .with_context(|| format!("Failed to read SqPack file: {norm}"))?;
        self.raw_cache.insert(norm, data.clone());
        Ok(data)
    }

    pub fn try_read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        let norm = normalize_path(path);
        if let Some(cached) = self.raw_cache.get(&norm) {
            return Some(cached.clone());
        }
        let data = self.resource.read(&norm).ok()?;
        self.raw_cache.insert(norm, data.clone());
        Some(data)
    }

    fn read_sheet_any(&mut self, name: &str) -> Result<Sheet> {
        let exh = self
            .resource
            .read_excel_sheet_header(name)
            .with_context(|| format!("Missing EXH for {name}"))?;
        for lang in [Language::None, Language::English, Language::Japanese] {
            if exh.languages.contains(&lang)
                && let Ok(sheet) = self.resource.read_excel_sheet(&exh, name, lang)
            {
                return Ok(sheet);
            }
        }
        if let Some(&lang) = exh.languages.first() {
            return self
                .resource
                .read_excel_sheet(&exh, name, lang)
                .with_context(|| format!("Failed reading Excel sheet {name}"));
        }
        bail!("No language pages in Excel sheet {name}")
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
        self.try_read_bytes(&cand)?;
        Some(cand)
    }

    pub fn interior_door_sgb(&mut self, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?.clone();
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_ci_"));
        self.try_read_bytes(&cand)?;
        Some(cand)
    }

    pub fn interior_door_back_sgb(&mut self, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?.clone();
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_cb_"));
        self.try_read_bytes(&cand)?;
        Some(cand)
    }

    pub fn furniture_sgb_path(&self, catalog_id: u16) -> Option<String> {
        self.furniture
            .get(&catalog_id)
            .map(FurnitureCatalogEntry::sgb_path)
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
        if self.try_read_bytes(&cand).is_some() {
            return Some(cand);
        }
        let dir_only = default_mtrl.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != cand && self.try_read_bytes(&dir_only).is_some() {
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
            if flower_cand != default_sgb && self.try_read_bytes(&flower_cand).is_some() {
                return Some(flower_cand);
            }
        }
        let cand = default_sgb.replace("0000", &replacement);
        if cand != default_sgb && self.try_read_bytes(&cand).is_some() {
            return Some(cand);
        }
        let dir_only = default_sgb.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != default_sgb && dir_only != cand && self.try_read_bytes(&dir_only).is_some() {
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
        .find(|cand| cand != default_sgb && self.try_read_bytes(cand).is_some())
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
        self.try_read_bytes(&cand)?;
        Some(cand)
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
