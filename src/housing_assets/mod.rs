pub mod npc;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;

use crate::assets::exd_fast::{ExhLang, read_sheet_rows};
use crate::assets::{FastSqPack, GameAssets, normalize_path};
use crate::housing_scene::ids::{ExteriorFixtureKind, ZoneScope};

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
    fn from_exd_row(
        model: u8,
        category: u8,
        place_name: u16,
        housing_size: u8,
        path: String,
    ) -> Option<Self> {
        if category == 0 {
            return None;
        }
        if !path.is_empty() {
            return Some(Self {
                category,
                path: normalize_path(&path),
            });
        }

        // HousingExterior procedural SGB paths (retail `sub_140E26D50`) when ModelPath is empty.
        let district = match place_name {
            20 => "com",
            22 => "s1h0",
            23 => "f1h0",
            24 => "w1h0",
            2402 => "e1h0",
            25 | 3712 => "r1h0",
            _ => return None,
        };
        let size = match housing_size {
            0 => "s",
            1 => "m",
            2 => "l",
            254 => "co",
            _ => return None,
        };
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

/// Housing-specific Excel tables and SGB/MTRL path resolvers decoupled from core `GameAssets`.
#[derive(Clone, Debug, Default)]
pub struct HousingAssetTables {
    pub furniture: HashMap<u16, FurnitureCatalogEntry>,
    pub yard_objects: HashMap<u16, YardCatalogEntry>,
    pub interior_fixtures: HashMap<u32, InteriorFixtureEntry>,
    pub exterior_fixtures: HashMap<u32, ExteriorFixtureEntry>,
    pub aquarium_fish: HashMap<u32, AquariumFishEntry>,
    pub vase_flowers: HashMap<u16, VaseFlowerEntry>,
}

impl HousingAssetTables {
    pub fn load(assets: &GameAssets) -> Result<Self> {
        Self::load_from_sqpack(&assets.fast_sqpack())
    }

    pub fn load_from_sqpack(fast: &Arc<FastSqPack>) -> Result<Self> {
        let mut pool = fast.new_reader_pool();
        let mut tables = Self::default();

        read_sheet_rows(
            fast,
            &mut pool,
            "HousingFurniture",
            ExhLang::None,
            |row_id, r| {
                let model_key = r.u16(0);
                if model_key > 0 {
                    let catalog_id = (row_id & 0xFFFF) as u16;
                    tables.furniture.insert(
                        catalog_id,
                        FurnitureCatalogEntry {
                            model_key,
                            usage_type: r.u8(2),
                            usage_parameter: r.u32(3),
                            item_id: r.u32(7),
                        },
                    );
                }
            },
        )?;

        read_sheet_rows(
            fast,
            &mut pool,
            "HousingInterior",
            ExhLang::None,
            |row_id, r| {
                let model_key = r.u8(0);
                let category = r.u8(1);
                if model_key > 0 {
                    tables.interior_fixtures.insert(
                        row_id,
                        InteriorFixtureEntry {
                            model_key,
                            category,
                        },
                    );
                }
            },
        )?;

        read_sheet_rows(
            fast,
            &mut pool,
            "HousingExterior",
            ExhLang::None,
            |row_id, r| {
                if let Some(entry) = ExteriorFixtureEntry::from_exd_row(
                    r.u8(0),
                    r.u8(1),
                    r.u16(2),
                    r.u8(3),
                    r.string(4),
                ) {
                    tables.exterior_fixtures.insert(row_id, entry);
                }
            },
        )?;

        read_sheet_rows(
            fast,
            &mut pool,
            "AquariumFish",
            ExhLang::None,
            |row_id, r| {
                let water_kind = r.u8(0);
                let size = r.u8(1);
                let item_id = r.u32(2);
                let model_key = r.u16(3);
                if model_key > 0 && size > 0 {
                    tables.aquarium_fish.insert(
                        row_id,
                        AquariumFishEntry {
                            water_kind,
                            size,
                            item_id,
                            model_key,
                        },
                    );
                }
            },
        )?;

        read_sheet_rows(fast, &mut pool, "VaseFlower", ExhLang::None, |row_id, r| {
            if let Ok(key) = u16::try_from(row_id) {
                let sub_id = r.u16(0);
                if sub_id > 0 {
                    tables.vase_flowers.insert(
                        key,
                        VaseFlowerEntry {
                            sub_id,
                            flower_kind: r.u8(1),
                            color_idx: r.u8(2),
                        },
                    );
                }
            }
        })?;

        let _ = read_sheet_rows(
            fast,
            &mut pool,
            "HousingYardObject",
            ExhLang::None,
            |row_id, r| {
                let model_key = r.u16(0);
                if model_key > 0 {
                    let catalog_id = (row_id & 0xFFFF) as u16;
                    tables.yard_objects.insert(
                        catalog_id,
                        YardCatalogEntry {
                            model_key,
                            item_id: r.u32(6),
                        },
                    );
                }
            },
        );

        Ok(tables)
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

    pub fn interior_window_sgb(&self, assets: &GameAssets, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?;
        if entry.category != 3 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_ci_"));
        assets.exists(&cand).then_some(cand)
    }

    pub fn interior_door_sgb(&self, assets: &GameAssets, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?;
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_ci_"));
        assets.exists(&cand).then_some(cand)
    }

    pub fn interior_door_back_sgb(&self, assets: &GameAssets, fixture_id: u32) -> Option<String> {
        let entry = self.exterior_fixtures.get(&fixture_id)?;
        if entry.category != 4 || !entry.path.contains("_co_") {
            return None;
        }
        let cand = normalize_path(&entry.path.replace("_co_", "_cb_"));
        assets.exists(&cand).then_some(cand)
    }

    pub fn exterior_part_sgb(
        &self,
        assets: &GameAssets,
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
            && assets.exists(&variant)
        {
            return Some(variant);
        }
        assets.exists(&entry.path).then(|| entry.path.clone())
    }

    pub fn housing_item_id(&self, scope: ZoneScope, catalog_id: u16) -> Option<u32> {
        match scope {
            ZoneScope::Interior => self.furniture.get(&catalog_id).map(|f| f.item_id),
            ZoneScope::Exterior => self.yard_objects.get(&catalog_id).map(|e| e.item_id),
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
        &self,
        assets: &GameAssets,
        default_mtrl: &str,
        material_item_key: u16,
    ) -> Option<String> {
        if material_item_key == 0 || !default_mtrl.contains("/0000/") {
            return None;
        }
        let sub_id = self.vase_flowers.get(&material_item_key)?.sub_id;
        let replacement = format!("{sub_id:04}");
        let cand = default_mtrl.replace("0000", &replacement);
        if assets.exists(&cand) {
            return Some(cand);
        }
        let dir_only = default_mtrl.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != cand && assets.exists(&dir_only) {
            return Some(dir_only);
        }
        None
    }

    pub fn resolve_custom_sgb(
        &self,
        assets: &GameAssets,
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
            if flower_cand != default_sgb && assets.exists(&flower_cand) {
                return Some(flower_cand);
            }
        }
        let cand = default_sgb.replace("0000", &replacement);
        if cand != default_sgb && assets.exists(&cand) {
            return Some(cand);
        }
        let dir_only = default_sgb.replace("/0000/", &format!("/{replacement}/"));
        if dir_only != default_sgb && dir_only != cand && assets.exists(&dir_only) {
            return Some(dir_only);
        }
        None
    }

    fn resolve_aquarium_sub_sgb(
        assets: &GameAssets,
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
        .find(|cand| cand != default_sgb && assets.exists(cand))
    }

    pub fn resolve_aquarium_trim_sgb(
        &self,
        assets: &GameAssets,
        default_sgb: &str,
        trim_id: u8,
    ) -> Option<String> {
        Self::resolve_aquarium_sub_sgb(assets, default_sgb, "/aqa/", trim_id)
    }

    pub fn resolve_aquarium_water_sgb(
        &self,
        assets: &GameAssets,
        default_sgb: &str,
        water_id: u8,
    ) -> Option<String> {
        Self::resolve_aquarium_sub_sgb(assets, default_sgb, "/wat/", water_id)
    }

    pub fn resolve_aquarium_fish_sgb(&self, assets: &GameAssets, fish_id: u32) -> Option<String> {
        if fish_id == 0 {
            return None;
        }
        let entry = self
            .aquarium_fish
            .get(&fish_id)
            .or_else(|| self.aquarium_fish.values().find(|e| e.item_id == fish_id))?;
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
        assets.exists(&cand).then_some(cand)
    }
}
