//! FFXIV 7.58 CPU scene evaluation: territory/SGB expansion, lighting, collision,
//! character assembly and the pure-CPU camera and render-option DTOs.
//!
//! Depends only on `ffxiv-assets`; no Direct3D or Win32 dependencies.

// Keep the historical `crate::{scene, assets, diag}` paths of the former single crate resolvable.
use crate as scene;
use ffxiv_assets as assets;
use ffxiv_assets::diag;

#[cfg(test)]
mod tests;

pub mod build_profile;
pub mod builder;
pub mod camera;
pub mod capture_room;
pub mod character;
pub mod collision;
pub mod lighting;
pub mod obsb;
pub mod owner;
pub mod picking;
pub mod render_types;
pub mod sgb;
pub mod territory_lgb;
pub use sgb as sgb_timeline;

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::lgb::Lgb;

#[cfg(any(test, feature = "test-hooks"))]
pub use self::builder::resolve_mdl_material_path;
pub use self::builder::{
    BgPartHookInput, InheritanceContext, LayerPolicy, NoopBuildHook, SceneBuilder, SgbBuildHook,
    SharedGroupDecision, SharedGroupHookInput,
};
#[cfg(any(test, feature = "test-hooks"))]
pub use self::lighting::extract_light_post_color_flags;
pub use self::owner::OwnerTag;
#[cfg(any(test, feature = "test-hooks"))]
pub use self::sgb_timeline::extract_sgb_default_stain;
use self::sgb_timeline::{
    BoolTrack, MovePathTrack, SgClockHand, SgColorController, SgDoorOpenPose, SgRotationController,
    SgTransformController, TmfcTrack,
};
use crate::assets::GameAssets;
use crate::assets::env::{WeatherCatalog, ZoneEnvironment, load_zone_environment};
use crate::assets::light_clip::LightClipTable;
use crate::assets::mdl::RawMdl;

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
    pub door_open: Option<SgDoorOpenPose>,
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
            if track.hold_end_pose || ctx.time_sec + 1e-5 >= track.start_sec {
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
        if let Some(door) = &step.door_open {
            pos += Vec3::from(door.delta_pos);
            rot *= door.delta_rot;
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
    pub owner: OwnerTag,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub cast_dir_shadow: bool,
    pub cast_omni_shadow: bool,
    pub clip_distance: f32,
    pub emissive_enabled: bool,
    pub object_behavior: Option<obsb::ObjectBehavior>,
    pub shaft_light: Option<usize>,
    pub emissive_override: [f32; 4],
    pub base_visible: bool,
    pub visible: bool,
    pub editor_hidden: bool,
    pub anim_seed: u64,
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
    pub base_color_linear: [f32; 3],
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
    pub char_shadow_enabled: bool,
    pub from_furniture: bool,
    pub owner: OwnerTag,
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
    pub position: Vec3,
    pub tint: [f32; 4],
    pub from_furniture: bool,
    pub owner: OwnerTag,
    pub is_chandelier: bool,
    pub base_visible: bool,
    pub base_vfx_active: bool,
    pub visible: bool,
    pub editor_hidden: bool,
    pub anim_seed: u64,
    pub vfx_trigger: Option<u8>,
    pub anim_chain: Vec<AnimChainStep>,
}

/// Generic replaceable SGB mount point recorded during LGB/SGB traversal via `SgbBuildHook`.
#[derive(Clone, Debug)]
pub struct SceneMount {
    pub owner: OwnerTag,
    pub world: Mat4,
    pub default_sgb: String,
    pub user_flags: u32,
    pub layer_name: String,
    pub layout_instance_id: Option<u32>,
    pub member_overrides: Option<HashMap<u32, bool>>,
}

/// Scoped scene build result for a single placed item or a set of replaceable mount points.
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

/// Distinguishes distinct scene-level shader/dither compilation requirements per material path.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct SceneMtrlManifestEntry {
    pub path: String,
    pub any_clip: bool,
    pub bounded_dither: bool,
    pub movable: bool,
}

/// Models and materials discovered during `SceneBuilder::finish` for batch GPU prefetching.
#[derive(Debug, Clone, Default)]
pub struct ScenePrefetchManifest {
    pub mdls: Vec<String>,
    pub mtrls: Vec<SceneMtrlManifestEntry>,
}

pub struct Scene {
    pub draw_items: Vec<DrawItem>,
    pub characters: Vec<character::CharacterSpawnSpec>,
    pub point_lights: Vec<SceneLight>,
    pub vfx_instances: Vec<VfxInstance>,
    pub mounts: Vec<SceneMount>,
    pub owner_worlds: HashMap<OwnerTag, Mat4>,
    pub vfx_disabled_owners: HashSet<OwnerTag>,
    pub missing_owners: HashSet<OwnerTag>,
    pub missing_hidden_owners: HashSet<OwnerTag>,
    pub missing_placeholder_bounds: HashMap<OwnerTag, (Vec3, Vec3)>,
    pub light_clips: LightClipTable,
    pub env: ZoneEnvironment,
    pub weather_catalog: WeatherCatalog,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub shell_collision: collision::ShellCollisionData,
    pub territory_id: u16,
    pub default_light_level: u8,
    pub default_enable_ssao: bool,
    pub invisible_bg_parts: usize,
    pub summary: String,
    pub mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    pub procedural_models: HashMap<String, RawMdl>,
    pub prefetch_manifest: ScenePrefetchManifest,
    /// Construction sub-stage timings (`--profile-passes`).
    pub build_profile: build_profile::SceneBuildProfile,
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
    /// Builds a generic FFXIV territory scene directly from its `TerritoryType` LGB + environment.
    // Core standalone library entrypoint consumed by core tests and downstream crate users.
    pub fn build_territory(assets: &mut GameAssets, territory_id: u16) -> Result<Self> {
        let (bg_name, lgb_path, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, territory_id)?;
        let env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
        let mut builder = SceneBuilder::new(assets);
        builder.load_light_clips(env.light_clip_path.as_deref(), env.is_indoor_housing);
        let mut hook = NoopBuildHook::default();
        builder.load_territory_lgb(
            &lgb,
            &lgb_bytes,
            capture_room::EffectLayout::territory(env.is_indoor_housing),
            &mut hook,
        )?;
        let summary = format!(
            "territory={} ({}) | draws={}, lights={}",
            territory_id,
            lgb_path,
            builder.draw_items.len(),
            builder.point_lights.len()
        );
        Ok(builder.finish(territory_id, 0, true, env, summary))
    }

    /// Builds a standalone scene containing a single SGB asset at the origin.
    // Core standalone library entrypoint consumed by core tests and downstream crate users.
    pub fn build_sgb(
        assets: &mut GameAssets,
        sgb_path: &str,
        stain_id: u8,
        sgb_state: u8,
    ) -> Result<Self> {
        let mut builder = SceneBuilder::new(assets);
        let mut hook = NoopBuildHook { sgb_state };
        let mut root_ctx = InheritanceContext::root(Mat4::IDENTITY, stain_id, Some(0), sgb_path);
        root_ctx.owner = OwnerTag(1);
        builder.record_owner_world(OwnerTag(1), Mat4::IDENTITY);
        builder.instantiate_sgb(sgb_path, root_ctx, None, &mut hook)?;
        let env = ZoneEnvironment::default();
        Ok(builder.finish(0, 0, true, env, format!("sgb={sgb_path}")))
    }

    pub fn mdl_meta(&self, path: &str) -> Option<&MdlQuickMeta> {
        self.mdl_meta_cache.get(path)
    }

    #[cfg(any(test, feature = "test-hooks"))]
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
}

pub fn load_territory_lgb_bytes(
    assets: &mut GameAssets,
    territory_id: u16,
) -> Result<(String, String, Vec<u8>, Lgb)> {
    let bg_name = assets
        .territory_bg
        .get(&territory_id)
        .cloned()
        .ok_or_else(|| {
            crate::diag::CoreError::new(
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
    let lgb =
        territory_lgb::parse_lgb(&lgb_bytes, territory_lgb::lgb_parse_threads()).map_err(|e| {
            crate::diag::CoreError::new(
                "invalid_territory_lgb",
                format!("Failed parsing LGB {lgb_path}: {e:?}"),
            )
        })?;
    Ok((bg_name, lgb_path, lgb_bytes, lgb))
}
