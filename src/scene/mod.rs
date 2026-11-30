mod builder;
pub(crate) mod capture_room;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "M1-B core character DTOs and bounds helpers; wired to Renderer in M1 Wave 2"
    )
)]
pub mod character;
pub mod collision;
mod estate;
pub(crate) mod exterior;
pub mod ids;
mod lighting;
pub(crate) mod meadow;
pub(crate) mod obsb;
pub mod sgb;
pub mod ward_terrain;
pub use sgb as sgb_timeline;

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::Platform;
use physis::ReadableFile;
use physis::lgb::Lgb;

#[cfg(test)]
pub use self::builder::resolve_mdl_material_path;
use self::builder::{InheritanceContext, ItemCustomContext, SceneBuilder};
pub use self::ids::{FixtureSlot, ObjectId, SceneOwner, ZoneScope};
pub use self::lighting::InteriorOverrides;
#[cfg(test)]
pub(crate) use self::lighting::extract_light_post_color_flags;
use self::lighting::load_default_interior_env;
#[cfg(test)]
pub use self::sgb_timeline::extract_sgb_default_stain;
use self::sgb_timeline::{
    BoolTrack, MovePathTrack, SgClockHand, SgColorController, SgRotationController,
    SgTransformController, TmfcTrack,
};
use crate::assets::GameAssets;
use crate::assets::env::{WeatherCatalog, ZoneEnvironment, load_zone_environment};
use crate::assets::light_clip::LightClipTable;
use crate::assets::mdl::RawMdl;
use crate::db::{EstateData, load_estate};
use crate::editor::delta::ObjectBuildSpec;
use crate::editor::scene_adapter::SceneInput;

pub(crate) use estate::resolve_estate_territory;
pub(crate) use estate::resolve_shell_territory;

#[derive(Clone, Debug, Default)]
pub struct TableCustomOptions {
    pub material_key: u16,
    pub aquarium_fish: Vec<u32>,
    pub aquarium_trim: u8,
    pub aquarium_water: u8,
    pub sgb_state: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct AnimEvalContext {
    pub time_sec: f32,
    pub eorzea_hour: f32,
    pub seed: u64,
}

impl Default for AnimEvalContext {
    fn default() -> Self {
        Self {
            time_sec: 0.0,
            eorzea_hour: 12.0,
            seed: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AnimChainEval {
    pub world: Mat4,
    pub emissive: bool,
    pub light_active: bool,
    pub visible: bool,
    pub vfx_active: bool,
    /// `BgPart` emissive override (`SGColorActionController` timer 1, fallback timer 2).
    pub color_override: Option<[f32; 4]>,
    /// `Light` color override (`SGColorActionController` timer 2, fallback timer 1).
    pub light_color_override: Option<[f32; 4]>,
    pub light_color_scalar_mul: f32,
    pub light_color_is_scalar: bool,
}

#[derive(Clone, Debug)]
pub struct AnimChainStep {
    pub base_pos: [f32; 3],
    pub base_rot: [f32; 3],
    pub base_scale: [f32; 3],
    pub base_visible: bool,
    pub tmfc_tracks: Vec<TmfcTrack>,
    pub transform_ctrl: Option<SgTransformController>,
    pub rotation_ctrl: Option<SgRotationController>,
    pub clock_hand: Option<SgClockHand>,
    pub color_ctrl: Option<SgColorController>,
    pub move_path: Option<MovePathTrack>,
    pub emissive: Option<BoolTrack>,
    pub light_active: Option<BoolTrack>,
    pub visibility: Option<BoolTrack>,
    pub vfx_active: Option<BoolTrack>,
}

pub fn eval_anim_chain(
    root_world: Mat4,
    chain: &[AnimChainStep],
    ctx: AnimEvalContext,
    default_emissive: bool,
    default_light_active: bool,
    default_vfx_active: bool,
) -> AnimChainEval {
    let mut world = root_world;
    let mut emissive = default_emissive;
    let mut light_active = default_light_active;
    let mut visible = true;
    let mut vfx_active = default_vfx_active;
    let mut color_override: Option<[f32; 4]> = None;
    let mut light_color_override: Option<[f32; 4]> = None;
    let mut light_color_scalar_mul = 1.0f32;
    let mut light_color_is_scalar = false;

    for (step_idx, step) in chain.iter().enumerate() {
        let mut p = step.base_pos;
        let mut r = step.base_rot;
        let mut s = step.base_scale;

        for track in &step.tmfc_tracks {
            if ctx.time_sec + 1e-5 >= track.start_sec {
                (p, r, s) = track.eval(ctx.time_sec, p, r, s);
            }
        }

        let (mut pos, mut rot) = if let Some(mp) = &step.move_path {
            mp.eval(ctx.time_sec, p, r)
        } else {
            (
                Vec3::from(p),
                Quat::from_euler(EulerRot::XYZ, r[0], r[1], r[2]),
            )
        };
        let mut scale = Vec3::from(s);

        let step_seed = ctx.seed ^ ((step_idx as u64).wrapping_mul(0x517C_C1B7_2722_0A95));
        if let Some(ctrl) = &step.transform_ctrl {
            if let Some(tr) = &ctrl.translation {
                let dp = tr.eval_delta(ctx.time_sec, ctrl.loop_anim, step_seed ^ 1);
                pos += Vec3::from(dp);
            }
            if let Some(rt) = &ctrl.rotation {
                let dr = rt.eval_delta(ctx.time_sec, ctrl.loop_anim, step_seed ^ 2);
                rot *= Quat::from_euler(EulerRot::XYZ, dr[0], dr[1], dr[2]);
            }
            if let Some(sc) = &ctrl.scale {
                let ds = sc.eval_scale_mul(ctx.time_sec, ctrl.loop_anim, step_seed ^ 3);
                scale *= Vec3::from(ds);
            }
        }
        if let Some(rc) = &step.rotation_ctrl {
            rot *= rc.eval_quat(ctx.time_sec);
        }
        if let Some(hand) = step.clock_hand {
            rot *= hand.eval_quat(ctx.eorzea_hour);
        }
        if let Some(cc) = &step.color_ctrl {
            // Retail `0x1407524b7` / `0x1407524d1`: timer 1 drives BgPart, timer 2 drives Light.
            if let Some(bg_timer) = cc.timer1.or(cc.timer2)
                && let Some(rgb) = bg_timer.eval_rgb(ctx.time_sec)
            {
                color_override = Some([rgb[0], rgb[1], rgb[2], 1.0]);
            }
            if let Some(li_timer) = cc.timer2.or(cc.timer1)
                && let Some(rgb) = li_timer.eval_rgb(ctx.time_sec)
            {
                if li_timer.color_mode {
                    light_color_override = Some([rgb[0], rgb[1], rgb[2], 1.0]);
                    light_color_is_scalar = false;
                } else if li_timer.scalar_mode {
                    light_color_scalar_mul = rgb[0];
                    light_color_override = Some([rgb[0], rgb[1], rgb[2], 1.0]);
                    light_color_is_scalar = true;
                }
            }
        }

        world *= Mat4::from_scale_rotation_translation(scale, rot, pos);

        if let Some(em) = &step.emissive {
            emissive = em.eval(ctx.time_sec, emissive);
        }
        if let Some(li) = &step.light_active {
            light_active = li.eval(ctx.time_sec, light_active);
        }
        let step_vis = if let Some(vis) = &step.visibility {
            vis.eval(ctx.time_sec, step.base_visible)
        } else {
            step.base_visible
        };
        visible = visible && step_vis;
        if let Some(vf) = &step.vfx_active {
            vfx_active = vf.eval(ctx.time_sec, vfx_active);
        }
    }

    AnimChainEval {
        world,
        emissive,
        light_active,
        visible,
        vfx_active,
        color_override,
        light_color_override,
        light_color_scalar_mul,
        light_color_is_scalar,
    }
}

#[derive(Clone, Debug)]
pub struct DrawItem {
    pub mdl_path: String,
    /// Optional per-material-slot MTRL override paths (key = slot index into RawMdl::material_names).
    pub material_overrides: HashMap<usize, String>,
    pub world: Mat4,
    pub root_world: Mat4,
    pub stain_linear: [f32; 3],
    pub default_stain_linear: [f32; 3],
    pub is_furniture: bool,
    pub receives_room_brightness: bool,
    pub owner: SceneOwner,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub cast_dir_shadow: bool,
    pub cast_omni_shadow: bool,
    pub clip_distance: f32,
    pub emissive_enabled: bool,
    pub(crate) object_behavior: Option<obsb::ObjectBehavior>,
    pub(crate) shaft_light: Option<usize>,
    pub emissive_override: [f32; 4],
    pub base_visible: bool,
    pub visible: bool,
    pub editor_hidden: bool,
    pub anim_seed: u64,
    pub anim_chain: Vec<AnimChainStep>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "keeps the source layer and furniture instance label in scene diagnostics"
        )
    )]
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
    pub base_color_linear: [f32; 3],
    pub color_linear: [f32; 3],
    pub intensity: f32,
    pub falloff_type: LightFalloffType,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "scene regression tests inspect the source light range"
        )
    )]
    pub range_rate: f32,
    pub effective_range: f32,
    pub attenuation_scale: f32,
    pub spot_angle_deg: f32,
    pub spot_cone_falloff_deg: f32,
    pub flat_skew_rad: [f32; 2],
    pub specular_enabled: bool,
    pub bg_shadow_enabled: bool,
    pub from_furniture: bool,
    pub owner: SceneOwner,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub base_visible: bool,
    pub base_light_active: bool,
    pub visible: bool,
    pub editor_hidden: bool,
    pub anim_seed: u64,
    pub anim_chain: Vec<AnimChainStep>,
    pub texture_path: Option<String>,
    pub follows_directional_light: bool,
    pub ssao_omnishadows: bool,
    pub shadow_plane_near: f32,
    pub plane_extents: [f32; 2],
    pub clip_bounds: crate::assets::light_clip::LightClipBounds,
}

#[derive(Clone, Debug)]
pub struct VfxInstance {
    pub asset_path: String,
    pub world: Mat4,
    pub root_world: Mat4,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "records the emitter origin at scene construction alongside its animated transform"
        )
    )]
    pub position: Vec3,
    pub tint: [f32; 4],
    pub from_furniture: bool,
    pub owner: SceneOwner,
    pub is_chandelier: bool,
    pub base_visible: bool,
    pub base_vfx_active: bool,
    pub visible: bool,
    pub editor_hidden: bool,
    pub anim_seed: u64,
    pub vfx_trigger: Option<u8>,
    pub anim_chain: Vec<AnimChainStep>,
}

/// Captures an architectural SGB mount point (chandelier, interior window, or interior door)
/// from the territory LGB so Tier 3 fixture style swaps can splice replacements in place.
#[derive(Clone, Debug)]
pub struct FixtureMount {
    pub slot: FixtureSlot,
    pub world: Mat4,
    pub default_sgb: String,
    pub is_chandelier: bool,
    pub is_door_back: bool,
    pub layer_name: String,
    pub layout_instance_id: Option<u32>,
    pub member_overrides: Option<HashMap<u32, bool>>,
}

/// Scoped scene build result for a single placed item or a set of architectural fixture mounts.
#[derive(Clone, Debug)]
pub struct SingleObjectScene {
    pub draw_items: Vec<DrawItem>,
    pub character: Option<character::CharacterSpawnSpec>,
    pub point_lights: Vec<SceneLight>,
    pub vfx_instances: Vec<VfxInstance>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub missing_placeholder: bool,
    pub shell_collision: collision::ShellCollisionData,
}

impl SingleObjectScene {
    pub fn empty() -> Self {
        Self {
            draw_items: Vec::new(),
            character: None,
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
            missing_placeholder: false,
            shell_collision: collision::ShellCollisionData::default(),
        }
    }
}

pub const PLACEHOLDER_LOCAL_MIN: Vec3 = Vec3::new(-0.32, 0.0, -0.32);
pub const PLACEHOLDER_LOCAL_MAX: Vec3 = Vec3::new(0.32, 0.64, 0.32);

pub struct Scene {
    pub draw_items: Vec<DrawItem>,
    pub characters: Vec<character::CharacterSpawnSpec>,
    pub point_lights: Vec<SceneLight>,
    pub vfx_instances: Vec<VfxInstance>,
    pub fixture_mounts: Vec<FixtureMount>,
    pub owner_worlds: HashMap<SceneOwner, Mat4>,
    pub vfx_disabled_owners: std::collections::HashSet<SceneOwner>,
    pub missing_owners: std::collections::HashSet<SceneOwner>,
    pub missing_hidden_owners: std::collections::HashSet<SceneOwner>,
    pub light_clips: LightClipTable,
    pub env: ZoneEnvironment,
    pub weather_catalog: WeatherCatalog,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub shell_collision: collision::ShellCollisionData,
    pub territory_id: u16,
    pub default_light_level: u8,
    pub default_enable_ssao: bool,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "scene regression tests count suppressed background models"
        )
    )]
    pub invisible_bg_parts: usize,
    pub summary: String,
    pub mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    pub procedural_models: HashMap<String, RawMdl>,
}

#[derive(Clone, Debug)]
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
            let p = builder.assets.furniture_sgb_path(id).ok_or_else(|| {
                crate::logging::ClassifiedError::new(
                    "missing_furniture_sgb",
                    format!("Furniture catalog_id {} has no SGB path", id),
                )
            })?;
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
                return Err(crate::logging::ClassifiedError::new(
                    "missing_furniture_sgb",
                    format!("Could not locate default table SGB {fallback} in SqPack"),
                )
                .into());
            }
            (0, fallback)
        };

        let mut custom_ctx = ItemCustomContext::from_table_options(builder.assets, custom);
        let table_tag = format!("table:{chosen_id}");
        let mut root_ctx = InheritanceContext::root(Mat4::IDENTITY, stain_id, Some(0), &table_tag);
        let table_owner =
            SceneOwner::Placed(ObjectId::new(1).expect("table object id is non-zero"));
        root_ctx.owner = table_owner;
        builder.record_owner_world(table_owner, Mat4::IDENTITY);
        builder.instantiate_sgb(&sgb_path, &mut custom_ctx, root_ctx, None)?;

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

        let territory_id =
            resolve_estate_territory(territory_override, estate_data.as_ref().map(|e| &e.estate));
        let (bg_name, lgb_path, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, territory_id)?;

        let mut interior = estate_data
            .as_ref()
            .map(|e| &e.estate.interior)
            .cloned()
            .unwrap_or_default();
        let is_apartment = estate_data.as_ref().is_some_and(|e| e.estate.is_apartment);
        interior_overrides.apply_to(&mut interior, is_apartment);
        let default_light_level = estate_data
            .as_ref()
            .map(|e| e.estate.light_level)
            .unwrap_or(0);
        let default_enable_ssao = estate_data
            .as_ref()
            .map(|e| e.estate.enable_ssao)
            .unwrap_or(true);

        let env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
        let mut builder = SceneBuilder::new(assets);
        builder.load_light_clips(env.light_clip_path.as_deref(), env.is_indoor_housing);
        builder.load_territory_lgb(
            &lgb,
            &lgb_bytes,
            &interior,
            sgb_state,
            capture_room::EffectLayout::territory(env.is_indoor_housing),
        )?;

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

    pub fn build_from_input(assets: &mut GameAssets, input: &SceneInput) -> Result<Self> {
        if input.scope == ZoneScope::Exterior {
            return exterior::build_exterior_studio_scene(assets, input);
        }

        let (bg_name, lgb_path, lgb_bytes, lgb) =
            load_territory_lgb_bytes(assets, input.territory_id)?;

        let mut interior = input.interior.clone();
        if input.is_single_room {
            interior.window_style = 0;
            interior.door_style = 0;
            interior.window_stain = 0;
            interior.door_stain = 0;
        }

        let env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
        let mut builder = SceneBuilder::new(assets);
        builder.load_light_clips(env.light_clip_path.as_deref(), env.is_indoor_housing);
        builder.load_territory_lgb(
            &lgb,
            &lgb_bytes,
            &interior,
            0,
            capture_room::EffectLayout::territory(env.is_indoor_housing),
        )?;
        builder.load_input_objects(input.scope, &input.objects)?;

        let summary = format!(
            "territory={} ({}) | shell+fixtures+items={} draws, objects={}, lights={}",
            input.territory_id,
            lgb_path,
            builder.draw_items.len(),
            input.objects.len(),
            builder.point_lights.len()
        );
        Ok(builder.finish(
            input.territory_id,
            input.light_level.min(5),
            input.enable_ssao,
            env,
            summary,
        ))
    }

    pub fn build_single_object(
        assets: &mut GameAssets,
        light_clips: &LightClipTable,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        owner: SceneOwner,
        spec: &ObjectBuildSpec,
    ) -> Result<SingleObjectScene> {
        SceneBuilder::build_single_object(assets, light_clips, mdl_meta_cache, owner, spec)
    }

    pub fn build_fixture_mounts(
        assets: &mut GameAssets,
        light_clips: &LightClipTable,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        slot: FixtureSlot,
        fixture_id: u32,
        stain: u8,
        mounts: &[FixtureMount],
    ) -> Result<SingleObjectScene> {
        SceneBuilder::build_fixture_mounts(
            assets,
            light_clips,
            mdl_meta_cache,
            slot,
            fixture_id,
            stain,
            mounts,
        )
    }

    pub fn mdl_meta(&self, path: &str) -> Option<&MdlQuickMeta> {
        self.mdl_meta_cache.get(path)
    }

    #[cfg(test)]
    pub fn unique_mdl_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.mdl_meta_cache.keys().cloned().collect();
        out.sort();
        out
    }

    pub fn resolve_draw_item_material_path(
        mdl_meta_cache: &HashMap<String, MdlQuickMeta>,
        item: &DrawItem,
        slot: usize,
    ) -> Option<String> {
        if let Some(ov) = item.material_overrides.get(&slot) {
            return Some(ov.clone());
        }
        mdl_meta_cache
            .get(&item.mdl_path)
            .and_then(|m| m.material_paths.get(slot))
            .cloned()
    }

    pub fn resolved_material_path(&self, item: &DrawItem, slot: usize) -> Option<String> {
        Self::resolve_draw_item_material_path(&self.mdl_meta_cache, item, slot)
    }

    /// Resolves an item's collision radius matching retail `ffxiv_dx11.exe` `sub_14072F530`:
    /// prefers `SphereCastRange` (`type 75`), then the first non-empty `BgPart` (`type 1`).
    pub fn resolve_retail_collision_radius(
        assets: &mut GameAssets,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Option<f32> {
        use crate::assets::normalize_path;
        use crate::editor::shell_collision::compute_item_collision_radius;
        use physis::layer::LayerEntryData;
        use physis::sgb::Sgb;

        let sgb_path = match scope {
            ZoneScope::Interior => assets.furniture_sgb_path(catalog_id)?,
            ZoneScope::Exterior => assets.yard_object_sgb_path(catalog_id)?,
        };
        let bytes = assets.read_bytes(&sgb_path).ok()?;
        let parsed = Sgb::from_existing(Platform::Win32, &bytes).ok()?;

        let mut first_bgpart: Option<(String, physis::layer::Transformation)> = None;
        for section in &parsed.sections {
            for lg in &section.layer_groups {
                for layer in &lg.layers {
                    for obj in &layer.objects {
                        match &obj.data {
                            LayerEntryData::SphereCastRange() => {
                                let sx = obj.transform.scale[0].abs();
                                let sz = obj.transform.scale[2].abs();
                                if sx.is_finite() && sz.is_finite() && (sx > 1e-4 || sz > 1e-4) {
                                    return Some(compute_item_collision_radius(
                                        Vec3::new(-sx, 0.0, -sz),
                                        Vec3::new(sx, 0.0, sz),
                                    ));
                                }
                            }
                            LayerEntryData::BgPart(bg)
                                if first_bgpart.is_none() && !bg.asset_path.value.is_empty() =>
                            {
                                first_bgpart =
                                    Some((normalize_path(&bg.asset_path.value), obj.transform));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        let (mdl_path, tf) = first_bgpart?;
        let (lmin, lmax) = if let Some(meta) = mdl_meta_cache.get(&mdl_path) {
            (meta.bounds_min, meta.bounds_max)
        } else {
            let mdl_bytes = assets.read_bytes(&mdl_path).ok()?;
            let meta = RawMdl::parse_meta_only(&mdl_bytes).ok()?;
            (meta.bounds_min, meta.bounds_max)
        };
        if !lmin.is_finite() || !lmax.is_finite() {
            return None;
        }
        let half_x = 0.5 * (lmax.x - lmin.x) * tf.scale[0].abs();
        let half_z = 0.5 * (lmax.z - lmin.z) * tf.scale[2].abs();
        Some(compute_item_collision_radius(
            Vec3::new(-half_x, 0.0, -half_z),
            Vec3::new(half_x, 0.0, half_z),
        ))
    }
}

pub(super) fn load_territory_lgb_bytes(
    assets: &mut GameAssets,
    territory_id: u16,
) -> Result<(String, String, Vec<u8>, Lgb)> {
    let bg_name = assets
        .territory_bg
        .get(&territory_id)
        .cloned()
        .ok_or_else(|| {
            crate::logging::ClassifiedError::new(
                "missing_territory_background",
                format!("Territory {territory_id} has no Bg entry"),
            )
        })?;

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
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).map_err(|e| {
        crate::logging::ClassifiedError::new(
            "invalid_territory_lgb",
            format!("Failed parsing LGB {lgb_path}: {e:?}"),
        )
    })?;
    Ok((bg_name, lgb_path, lgb_bytes, lgb))
}
