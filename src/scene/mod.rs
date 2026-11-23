mod builder;
mod lighting;
pub mod sgb_timeline;

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::Platform;
use physis::ReadableFile;
use physis::lgb::Lgb;

use self::builder::{ItemCustomContext, ResolvedInteriorFixtures, SceneBuilder};
#[cfg(test)]
pub use self::builder::resolve_mdl_material_path;
pub use self::lighting::InteriorOverrides;
use self::lighting::load_default_interior_env;
use self::sgb_timeline::{BoolTrack, TmfcTrack};
#[cfg(test)]
pub use self::sgb_timeline::extract_sgb_default_stain;
use crate::assets::GameAssets;
use crate::assets::env::{ZoneEnvironment, load_zone_environment};
use crate::db::{EstateData, load_estate};

pub fn renovation_row_to_territory(row_id: u16) -> Option<u16> {
    match row_id {
        1 => Some(282),
        2 => Some(283),
        3 => Some(284),
        4 => Some(342),
        5 => Some(343),
        6 => Some(344),
        7 => Some(345),
        8 => Some(346),
        9 => Some(347),
        10 => Some(649),
        11 => Some(650),
        12 => Some(651),
        13 => Some(980),
        14 => Some(981),
        15 => Some(982),
        16 => Some(1249),
        17 => Some(1250),
        18 => Some(1251),
        19 => Some(1374),
        20 => Some(1375),
        21 => Some(1376),
        _ => None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct TableCustomOptions {
    pub material_key: u16,
    pub aquarium_fish: Vec<u32>,
    pub aquarium_trim: u8,
    pub aquarium_water: u8,
    pub sgb_state: u8,
}

#[derive(Clone, Debug)]
pub struct AnimChainStep {
    pub base_pos: [f32; 3],
    pub base_rot: [f32; 3],
    pub base_scale: [f32; 3],
    pub track: Option<TmfcTrack>,
    pub emissive: Option<BoolTrack>,
    pub light_active: Option<BoolTrack>,
    pub visibility: Option<BoolTrack>,
}

pub fn eval_anim_chain(
    root_world: Mat4,
    chain: &[AnimChainStep],
    elapsed_sec: f32,
    default_emissive: bool,
    default_light_active: bool,
    default_visible: bool,
) -> (Mat4, bool, bool, bool) {
    let mut world = root_world;
    let mut emissive = default_emissive;
    let mut light_active = default_light_active;
    let mut visible = default_visible;
    for step in chain {
        let (p, r, s) = if let Some(track) = &step.track {
            track.eval(elapsed_sec, step.base_pos, step.base_rot, step.base_scale)
        } else {
            (step.base_pos, step.base_rot, step.base_scale)
        };
        let rot = Quat::from_euler(EulerRot::XYZ, r[0], r[1], r[2]);
        world *= Mat4::from_scale_rotation_translation(Vec3::from(s), rot, Vec3::from(p));
        if let Some(em) = &step.emissive {
            emissive = em.eval(elapsed_sec, emissive);
        }
        if let Some(li) = &step.light_active {
            light_active = li.eval(elapsed_sec, light_active);
        }
        if let Some(vis) = &step.visibility {
            visible = vis.eval(elapsed_sec, visible);
        }
    }
    (world, emissive, light_active, visible)
}

#[derive(Clone, Debug)]
pub struct DrawItem {
    pub mdl_path: String,
    /// Optional per-material-slot MTRL override paths (key = slot index into RawMdl::material_names).
    pub material_overrides: HashMap<usize, String>,
    pub world: Mat4,
    pub root_world: Mat4,
    pub stain_linear: [f32; 3],
    pub is_furniture: bool,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub cast_dir_shadow: bool,
    pub cast_omni_shadow: bool,
    pub clip_distance: f32,
    pub emissive_enabled: bool,
    pub visible: bool,
    pub anim_chain: Vec<AnimChainStep>,
    pub tag: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneLightShape {
    Point,
    Spot,
    Flat,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightFalloffType {
    Linear = 0,
    Quadratic = 1,
    Cubic = 2,
}

#[derive(Clone, Debug)]
pub struct SceneLight {
    pub shape: SceneLightShape,
    pub position: Vec3,
    pub direction: Vec3,
    pub world: Mat4,
    pub root_world: Mat4,
    pub world_scale: f32,
    pub color_linear: [f32; 3],
    pub intensity: f32,
    pub falloff_type: LightFalloffType,
    pub range_rate: f32,
    pub effective_range: f32,
    pub attenuation_scale: f32,
    pub spot_angle_deg: f32,
    pub spot_cone_falloff_deg: f32,
    pub flat_skew_rad: [f32; 2],
    pub specular_enabled: bool,
    pub bg_shadow_enabled: bool,
    pub from_furniture: bool,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub visible: bool,
    pub anim_chain: Vec<AnimChainStep>,
    pub texture_path: Option<String>,
    pub follows_directional_light: bool,
    pub ssao_omnishadows: bool,
    pub shadow_plane_near: f32,
    pub plane_extents: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct VfxInstance {
    pub asset_path: String,
    pub world: Mat4,
    pub position: Vec3,
    pub tint: [f32; 4],
    pub from_furniture: bool,
    pub is_chandelier: bool,
}

pub struct Scene {
    pub draw_items: Vec<DrawItem>,
    pub point_lights: Vec<SceneLight>,
    pub vfx_instances: Vec<VfxInstance>,
    pub env: ZoneEnvironment,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub territory_id: u16,
    pub default_light_level: u8,
    pub default_enable_ssao: bool,
    pub invisible_bg_parts: usize,
    pub summary: String,
    mdl_meta_cache: HashMap<String, MdlQuickMeta>,
}

pub struct MdlQuickMeta {
    pub bg_change_material_index: u8,
    pub mdl_flags1: u8,
    pub model_clip_distance: f32,
    pub material_count: usize,
    pub material_paths: Vec<String>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

impl Scene {
    pub fn build_table_only(
        assets: &mut GameAssets,
        catalog_id: Option<u16>,
        stain_id: u8,
        custom: &TableCustomOptions,
    ) -> Result<Self> {
        let mut builder = SceneBuilder::new(assets);
        let (chosen_id, sgb_path) = if let Some(id) = catalog_id {
            let p = builder
                .assets
                .furniture_sgb_path(id)
                .ok_or_else(|| anyhow!("Furniture catalog_id {} has no SGB path", id))?;
            (id, p)
        } else if let Some((&id, _)) = builder
            .assets
            .furniture
            .iter()
            .find(|(_, entry)| entry.model_key == 1)
            && let Some(p) = builder.assets.furniture_sgb_path(id)
            && builder.assets.try_read_bytes(&p).is_some()
        {
            (id, p)
        } else {
            let fallback = "bgcommon/hou/indoor/general/0001/asset/fun_b0_m0001.sgb".to_string();
            if builder.assets.try_read_bytes(&fallback).is_none() {
                return Err(anyhow!(
                    "Could not locate default table SGB {fallback} in SqPack"
                ));
            }
            (0, fallback)
        };

        let mut custom_ctx = ItemCustomContext::from_table_options(builder.assets, custom);
        builder.instantiate_sgb(
            &sgb_path,
            Mat4::IDENTITY,
            stain_id,
            &mut custom_ctx,
            true,
            Some(0),
            false,
            &format!("table:{chosen_id}"),
            0,
            None,
            &[],
            None,
        )?;

        let env = load_default_interior_env(builder.assets);
        Ok(builder.finish(
            0,
            0,
            true,
            env,
            format!("table-only catalog={} ({})", chosen_id, sgb_path),
        ))
    }

    pub fn build_estate(
        assets: &mut GameAssets,
        db_path: Option<&Path>,
        land_ident: i64,
        empty_room: bool,
        territory_override: Option<u16>,
        interior_overrides: &InteriorOverrides,
        sgb_state: u8,
    ) -> Result<Self> {
        let estate_data: Option<EstateData> = if let Some(p) = db_path {
            Some(load_estate(p, land_ident)?)
        } else {
            None
        };

        let territory_id = if let Some(tid) = territory_override {
            tid
        } else if let Some(ed) = &estate_data {
            renovation_row_to_territory(ed.estate.interior.renovation_row_id)
                .unwrap_or(ed.estate.territory_type_id)
        } else {
            1251
        };

        let bg_name = assets
            .territory_bg
            .get(&territory_id)
            .cloned()
            .ok_or_else(|| anyhow!("Territory {} has no Bg entry", territory_id))?;

        let lgb_path = format!(
            "bg/{}/bg.lgb",
            bg_name
                .rsplit_once('/')
                .map(|(dir, _)| dir)
                .unwrap_or(bg_name.as_str())
        );
        let lgb_bytes = assets
            .read_bytes(&lgb_path)
            .with_context(|| format!("Failed reading territory LGB {lgb_path}"))?;
        let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes)
            .map_err(|e| anyhow!("Failed parsing LGB {lgb_path}: {e:?}"))?;

        let interior = estate_data
            .as_ref()
            .map(|e| &e.estate.interior)
            .cloned()
            .unwrap_or_default();
        let exterior = estate_data
            .as_ref()
            .map(|e| &e.estate.exterior)
            .cloned()
            .unwrap_or_default();
        let fixtures = ResolvedInteriorFixtures::resolve(&interior, &exterior, interior_overrides);
        let default_light_level = estate_data
            .as_ref()
            .map(|e| e.estate.light_level)
            .unwrap_or(0);
        let default_enable_ssao = estate_data
            .as_ref()
            .map(|e| e.estate.enable_ssao)
            .unwrap_or(true);

        let env = load_zone_environment(assets, &bg_name, &lgb);
        let mut builder = SceneBuilder::new(assets);
        builder.load_territory_lgb(&lgb, &lgb_bytes, &interior, &fixtures, sgb_state)?;

        let furn_count = if !empty_room {
            if let Some(ed) = &estate_data {
                builder.load_furniture(&ed.furniture, sgb_state)?;
                ed.furniture.len()
            } else {
                0
            }
        } else {
            0
        };

        let summary = format!(
            "territory={} ({}) | shell+fixtures={} draws, furn={} items, lights={}",
            territory_id,
            lgb_path,
            builder.draw_items.len(),
            furn_count,
            builder.point_lights.len()
        );
        Ok(builder.finish(
            territory_id,
            default_light_level,
            default_enable_ssao,
            env,
            summary,
        ))
    }

    pub fn mdl_meta(&self, path: &str) -> Option<&MdlQuickMeta> {
        self.mdl_meta_cache.get(path)
    }

    pub fn unique_mdl_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.mdl_meta_cache.keys().cloned().collect();
        out.sort();
        out
    }

    pub fn resolved_material_path(&self, item: &DrawItem, slot: usize) -> Option<String> {
        if let Some(ov) = item.material_overrides.get(&slot) {
            return Some(ov.clone());
        }
        self.mdl_meta_cache
            .get(&item.mdl_path)
            .and_then(|m| m.material_paths.get(slot))
            .cloned()
    }
}
