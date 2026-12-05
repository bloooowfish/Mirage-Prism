mod animation;
mod context;
pub mod hook;
mod objects;
pub mod prefetch;
mod shared_group;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use glam::{Mat4, Vec3, Vec4};
use physis::layer::{InstanceObject, Layer, LayerEntryData};
use physis::lgb::Lgb;
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};

pub use context::{ChildControllerMask, InheritanceContext, MemberOverrideMap};
use context::{ClientPathCollection, LayerContext, collect_client_paths_from_layer};
pub use hook::{
    BgPartHookInput, LayerPolicy, NoopBuildHook, SgbBuildHook, SharedGroupDecision,
    SharedGroupHookInput,
};

use crate::assets::env::{WeatherCatalog, ZoneEnvironment};
use crate::assets::light_clip::LightClipTable;
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path};
use crate::scene::build_profile::{SceneBuildProfile, SceneLeafTimings};
use crate::scene::character::spec::CharacterSpawnSpec;
use crate::scene::collision::ShellCollisionData;
use crate::scene::lighting::extract_light_post_color_flags;
use crate::scene::sgb::{
    SgbTimelineData, evaluate_layout_timelines_with_sub_id, extract_sgb_default_stain,
    extract_shared_group_overrides,
};
use crate::scene::{
    DrawItem, MdlQuickMeta, OwnerTag, Scene, SceneLight, SceneMount, SingleObjectScene, VfxInstance,
};

struct CachedSgb {
    sgb: Sgb,
    common_behavior: Option<String>,
    default_stain_id: u8,
    receives_room_brightness: bool,
    post_color_flags: HashMap<u32, [u8; 4]>,
    timelines: SgbTimelineData,
    member_overrides: HashMap<u32, MemberOverrideMap>,
}

pub enum LightClipsRef<'a> {
    Owned(LightClipTable),
    Borrowed(&'a LightClipTable),
}

impl AsRef<LightClipTable> for LightClipsRef<'_> {
    fn as_ref(&self) -> &LightClipTable {
        match self {
            Self::Owned(t) => t,
            Self::Borrowed(t) => t,
        }
    }
}

impl LightClipsRef<'_> {
    fn into_owned(self) -> LightClipTable {
        match self {
            Self::Owned(t) => t,
            Self::Borrowed(t) => t.clone(),
        }
    }
}

enum MetaCacheRef<'a> {
    Owned(HashMap<String, MdlQuickMeta>),
    Borrowed(&'a mut HashMap<String, MdlQuickMeta>),
}

impl MetaCacheRef<'_> {
    fn as_ref(&self) -> &HashMap<String, MdlQuickMeta> {
        match self {
            Self::Owned(m) => m,
            Self::Borrowed(m) => m,
        }
    }

    fn as_mut(&mut self) -> &mut HashMap<String, MdlQuickMeta> {
        match self {
            Self::Owned(m) => m,
            Self::Borrowed(m) => m,
        }
    }

    fn into_owned(self) -> HashMap<String, MdlQuickMeta> {
        match self {
            Self::Owned(m) => m,
            Self::Borrowed(m) => m.clone(),
        }
    }
}

pub struct SceneBuilder<'a> {
    started: Instant,
    pub skipped_groups: usize,
    missing_models: usize,
    missing_items: usize,
    invalid_transforms: usize,
    pub assets: &'a mut GameAssets,
    pub draw_items: Vec<DrawItem>,
    pub characters: Vec<CharacterSpawnSpec>,
    pub point_lights: Vec<SceneLight>,
    vfx_instances: Vec<VfxInstance>,
    pub mounts: Vec<SceneMount>,
    owner_worlds: HashMap<OwnerTag, Mat4>,
    vfx_disabled_owners: HashSet<OwnerTag>,
    missing_owners: HashSet<OwnerTag>,
    missing_hidden_owners: HashSet<OwnerTag>,
    missing_placeholder_bounds: HashMap<OwnerTag, (Vec3, Vec3)>,
    behavior_cache: crate::scene::obsb::BehaviorCache,
    mdl_meta_cache: MetaCacheRef<'a>,
    /// Model paths whose read failed in this build (`ensure_mdl_meta` negative cache).
    missing_mdl_paths: HashSet<String>,
    mdl_mesh_materials: HashMap<String, Vec<u16>>,
    procedural_models: HashMap<String, RawMdl>,
    sgb_cache: HashMap<(String, u8, Option<u32>, bool), CachedSgb>,
    bounds_min: Vec3,
    bounds_max: Vec3,
    pub shell_collision: ShellCollisionData,
    invisible_bg_parts: usize,
    pub light_clips: LightClipsRef<'a>,
    /// Stages recorded by the caller (estate/input builders); `finish` appends its own stage.
    pub build_profile: SceneBuildProfile,
    leaf_timings: SceneLeafTimings,
}

impl<'a> SceneBuilder<'a> {
    pub fn new(assets: &'a mut GameAssets) -> Self {
        Self {
            started: Instant::now(),
            build_profile: SceneBuildProfile::default(),
            leaf_timings: SceneLeafTimings::default(),
            skipped_groups: 0,
            missing_models: 0,
            missing_items: 0,
            invalid_transforms: 0,
            assets,
            draw_items: Vec::new(),
            characters: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            mounts: Vec::new(),
            owner_worlds: HashMap::new(),
            vfx_disabled_owners: HashSet::new(),
            missing_owners: HashSet::new(),
            missing_hidden_owners: HashSet::new(),
            missing_placeholder_bounds: HashMap::new(),
            behavior_cache: Default::default(),
            mdl_meta_cache: MetaCacheRef::Owned(HashMap::new()),
            missing_mdl_paths: HashSet::new(),
            mdl_mesh_materials: HashMap::new(),
            procedural_models: HashMap::new(),
            sgb_cache: HashMap::new(),
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            shell_collision: ShellCollisionData::default(),
            invisible_bg_parts: 0,
            light_clips: LightClipsRef::Owned(LightClipTable::default()),
        }
    }

    pub fn with_mdl_meta_cache(
        assets: &'a mut GameAssets,
        mdl_meta_cache: &'a mut HashMap<String, MdlQuickMeta>,
    ) -> Self {
        Self {
            started: Instant::now(),
            build_profile: SceneBuildProfile::default(),
            leaf_timings: SceneLeafTimings::default(),
            skipped_groups: 0,
            missing_models: 0,
            missing_items: 0,
            invalid_transforms: 0,
            assets,
            draw_items: Vec::new(),
            characters: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            mounts: Vec::new(),
            owner_worlds: HashMap::new(),
            vfx_disabled_owners: HashSet::new(),
            missing_owners: HashSet::new(),
            missing_hidden_owners: HashSet::new(),
            missing_placeholder_bounds: HashMap::new(),
            behavior_cache: Default::default(),
            mdl_meta_cache: MetaCacheRef::Borrowed(mdl_meta_cache),
            missing_mdl_paths: HashSet::new(),
            mdl_mesh_materials: HashMap::new(),
            procedural_models: HashMap::new(),
            sgb_cache: HashMap::new(),
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            shell_collision: ShellCollisionData::default(),
            invisible_bg_parts: 0,
            light_clips: LightClipsRef::Owned(LightClipTable::default()),
        }
    }

    pub fn new_borrowed(
        assets: &'a mut GameAssets,
        light_clips: &'a LightClipTable,
        mdl_meta_cache: &'a mut HashMap<String, MdlQuickMeta>,
    ) -> Self {
        Self {
            started: Instant::now(),
            build_profile: SceneBuildProfile::default(),
            leaf_timings: SceneLeafTimings::default(),
            skipped_groups: 0,
            missing_models: 0,
            missing_items: 0,
            invalid_transforms: 0,
            assets,
            draw_items: Vec::new(),
            characters: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            mounts: Vec::new(),
            owner_worlds: HashMap::new(),
            vfx_disabled_owners: HashSet::new(),
            missing_owners: HashSet::new(),
            missing_hidden_owners: HashSet::new(),
            missing_placeholder_bounds: HashMap::new(),
            behavior_cache: Default::default(),
            mdl_meta_cache: MetaCacheRef::Borrowed(mdl_meta_cache),
            missing_mdl_paths: HashSet::new(),
            mdl_mesh_materials: HashMap::new(),
            procedural_models: HashMap::new(),
            sgb_cache: HashMap::new(),
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            shell_collision: ShellCollisionData::default(),
            invisible_bg_parts: 0,
            light_clips: LightClipsRef::Borrowed(light_clips),
        }
    }

    pub fn note_missing_item(&mut self) {
        self.missing_items += 1;
    }

    pub fn mark_vfx_disabled(&mut self, owner: OwnerTag) {
        self.vfx_disabled_owners.insert(owner);
    }

    pub fn record_missing_owner(
        &mut self,
        owner: OwnerTag,
        hidden: bool,
        world: Mat4,
        local_min: Vec3,
        local_max: Vec3,
    ) {
        self.owner_worlds.insert(owner, world);
        self.missing_owners.insert(owner);
        self.missing_placeholder_bounds
            .insert(owner, (local_min, local_max));
        if hidden {
            self.missing_hidden_owners.insert(owner);
        }
        self.expand_bounds(world, local_min, local_max, false);
    }

    fn report_omissions(&self) {
        if self.skipped_groups
            + self.missing_models
            + self.missing_items
            + self.invalid_transforms
            + self.missing_owners.len()
            > 0
        {
            tracing::warn!(target: "mirage_prism::scene",
                skipped_groups = self.skipped_groups, missing_models = self.missing_models,
                missing_furniture = self.missing_items, placeholders = self.missing_owners.len(),
                invalid_transforms = self.invalid_transforms, "Scene built with missing components");
        }
    }

    pub fn finish_single(self) -> SingleObjectScene {
        self.report_omissions();
        let (bounds_min, bounds_max) = if self.bounds_min.x.is_finite() {
            (self.bounds_min, self.bounds_max)
        } else {
            (Vec3::ZERO, Vec3::ZERO)
        };
        SingleObjectScene {
            draw_items: self.draw_items,
            character: None,
            point_lights: self.point_lights,
            vfx_instances: self.vfx_instances,
            bounds_min,
            bounds_max,
            missing_placeholder: false,
            shell_collision: self.shell_collision,
        }
    }

    pub fn finish(
        self,
        territory_id: u16,
        default_light_level: u8,
        default_enable_ssao: bool,
        env: ZoneEnvironment,
        summary: String,
    ) -> Scene {
        let finish_started = Instant::now();
        let (bounds_min, bounds_max) = if self.bounds_min.x.is_finite() {
            (self.bounds_min, self.bounds_max)
        } else {
            (Vec3::splat(-10.0), Vec3::splat(10.0))
        };
        let scene_diag = (bounds_max - bounds_min).length();
        let weather_catalog = WeatherCatalog::from_env_and_names(&env, &self.assets.weather_names);
        let mut unique_mdls = BTreeSet::new();
        let mut batch_flags: BTreeMap<(String, String, usize), [bool; 3]> = BTreeMap::new();
        for item in &self.draw_items {
            if !self.procedural_models.contains_key(&item.mdl_path) {
                unique_mdls.insert(item.mdl_path.clone());
            }
            let Some(mesh_mats) = self.mdl_mesh_materials.get(&item.mdl_path) else {
                continue;
            };
            let meta = self.mdl_meta_cache.as_ref().get(&item.mdl_path);
            let item_any_clip = item.clip_distance >= 1.0;
            let item_bounded_dither = item_any_clip && {
                let fade_band = (item.clip_distance * 0.15).clamp(0.5, 3.0);
                item.clip_distance - fade_band <= scene_diag + 4.0
            };
            let item_movable = !item.anim_chain.is_empty();
            for (mi, &mat_idx) in mesh_mats.iter().enumerate() {
                let slot = usize::from(mat_idx);
                let resolved = item
                    .material_overrides
                    .get(&slot)
                    .or_else(|| meta.and_then(|m| m.material_paths.get(slot)));
                let Some(mtrl_path) = resolved else {
                    continue;
                };
                if mtrl_path.is_empty() {
                    continue;
                }
                let entry = batch_flags
                    .entry((mtrl_path.clone(), item.mdl_path.clone(), mi))
                    .or_insert([false; 3]);
                entry[0] |= item_any_clip;
                entry[1] |= item_bounded_dither;
                entry[2] |= item_movable;
            }
        }
        let mut unique_mtrl_variants = BTreeSet::new();
        for ((mtrl_path, _, _), [any_clip, bounded_dither, movable]) in batch_flags {
            unique_mtrl_variants.insert(crate::SceneMtrlManifestEntry {
                path: mtrl_path,
                any_clip,
                bounded_dither,
                movable,
            });
        }
        let prefetch_manifest = crate::ScenePrefetchManifest {
            mdls: unique_mdls.into_iter().collect(),
            mtrls: unique_mtrl_variants.into_iter().collect(),
        };
        self.report_omissions();
        tracing::info!(target: "mirage_prism::scene",
            territory = territory_id, objects = self.owner_worlds.len(),
            draws = self.draw_items.len(), lights = self.point_lights.len(),
            effects = self.vfx_instances.len(), elapsed_ms = self.started.elapsed().as_millis() as u64,
            "Scene build completed");
        let mut shell_collision = self.shell_collision;
        shell_collision.refresh_bounds();
        let mut build_profile = self.build_profile;
        build_profile.push(
            "finish (manifest+collision)",
            finish_started.elapsed().as_secs_f64() * 1000.0,
        );
        Scene {
            draw_items: self.draw_items,
            characters: self.characters,
            point_lights: self.point_lights,
            vfx_instances: self.vfx_instances,
            mounts: self.mounts,
            owner_worlds: self.owner_worlds,
            vfx_disabled_owners: self.vfx_disabled_owners,
            missing_owners: self.missing_owners,
            missing_hidden_owners: self.missing_hidden_owners,
            missing_placeholder_bounds: self.missing_placeholder_bounds,
            light_clips: self.light_clips.into_owned(),
            env,
            weather_catalog,
            bounds_min,
            bounds_max,
            shell_collision,
            territory_id,
            default_light_level,
            default_enable_ssao,
            invisible_bg_parts: self.invisible_bg_parts,
            summary,
            mdl_meta_cache: self.mdl_meta_cache.into_owned(),
            procedural_models: self.procedural_models,
            prefetch_manifest,
            build_profile,
        }
    }

    pub fn add_procedural_mesh(
        &mut self,
        mdl_path: String,
        raw_mdl: RawMdl,
        mtrl_path: String,
        owner: OwnerTag,
        cast_dir_shadow: bool,
        tag: &str,
    ) {
        let meta = MdlQuickMeta {
            bg_change_material_index: 0,
            mdl_flags1: 0,
            model_clip_distance: 0.0,
            material_count: 1,
            material_paths: vec![mtrl_path],
            bounds_min: raw_mdl.bounds_min,
            bounds_max: raw_mdl.bounds_max,
        };
        self.mdl_meta_cache.as_mut().insert(mdl_path.clone(), meta);
        self.mdl_mesh_materials.insert(mdl_path.clone(), vec![0]);
        self.procedural_models.insert(mdl_path.clone(), raw_mdl);
        self.draw_items.push(DrawItem {
            mdl_path,
            material_overrides: HashMap::new(),
            world: Mat4::IDENTITY,
            root_world: Mat4::IDENTITY,
            stain_linear: [1.0; 3],
            default_stain_linear: [1.0; 3],
            is_furniture: false,
            receives_room_brightness: false,
            owner,
            owner_furniture_id: None,
            is_chandelier: false,
            cast_dir_shadow,
            cast_omni_shadow: false,
            clip_distance: 0.0,
            emissive_enabled: true,
            object_behavior: None,
            shaft_light: None,
            emissive_override: [0.0; 4],
            base_visible: true,
            visible: true,
            editor_hidden: false,
            anim_seed: 0,
            anim_chain: Vec::new(),
            tag: tag.to_owned(),
        });
    }

    pub fn add_static_mdl_prop(
        &mut self,
        mdl_path: &str,
        world: Mat4,
        cast_dir_shadow: bool,
        tag: &str,
    ) -> Result<()> {
        let mdl_path = normalize_path(mdl_path);
        if self.ensure_mdl_meta(&mdl_path)?.is_none() {
            return Ok(());
        }
        self.draw_items.push(DrawItem {
            mdl_path,
            material_overrides: HashMap::new(),
            world,
            root_world: world,
            stain_linear: [1.0; 3],
            default_stain_linear: [1.0; 3],
            is_furniture: false,
            receives_room_brightness: false,
            owner: OwnerTag::WORLD,
            owner_furniture_id: None,
            is_chandelier: false,
            cast_dir_shadow,
            cast_omni_shadow: false,
            clip_distance: 0.0,
            emissive_enabled: true,
            object_behavior: None,
            shaft_light: None,
            emissive_override: [0.0; 4],
            base_visible: true,
            visible: true,
            editor_hidden: false,
            anim_seed: 0,
            anim_chain: Vec::new(),
            tag: tag.to_owned(),
        });
        Ok(())
    }

    pub fn record_owner_world(&mut self, owner: OwnerTag, world: Mat4) {
        self.owner_worlds.insert(owner, world);
    }

    pub fn load_light_clips(&mut self, path: Option<&str>, housing: bool) {
        self.light_clips = LightClipsRef::Owned(LightClipTable::load(self.assets, path, housing));
    }

    pub fn load_territory_lgb(
        &mut self,
        lgb: &Lgb,
        lgb_bytes: &[u8],
        effect_layout: crate::scene::capture_room::EffectLayout,
        hook: &mut dyn SgbBuildHook,
    ) -> Result<()> {
        let chunk_layers: Vec<&[Layer]> = lgb.chunks.iter().map(|c| c.layers.as_slice()).collect();
        self.prefetch_layer_trees(&chunk_layers);
        let post_color_flags = extract_light_post_color_flags(lgb_bytes);
        let sg_overrides = extract_shared_group_overrides(lgb_bytes);
        let mut client_paths = ClientPathCollection::default();
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                collect_client_paths_from_layer(layer, &mut client_paths);
            }
        }
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                let layer_name = layer.header.name.value.as_str();
                let policy = hook.classify_territory_layer(layer_name);
                self.process_layer(
                    layer,
                    &LayerContext {
                        inherited: InheritanceContext {
                            effect_layout,
                            owner: policy.owner,
                            is_chandelier: policy.is_chandelier,
                            ..InheritanceContext::root(Mat4::IDENTITY, 0, None, layer_name)
                        },
                        stain_linear: [1.0; 3],
                        default_stain_linear: [1.0; 3],
                        layer_policy: &policy,
                        common_behavior: None,
                        post_color_flags: &post_color_flags,
                        timelines: None,
                        child_sg_overrides: &sg_overrides,
                        member_overrides: None,
                        client_paths: &client_paths,
                    },
                    hook,
                )?;
            }
        }
        Ok(())
    }

    pub fn process_standalone_instance(
        &mut self,
        obj: &InstanceObject,
        layer_name: &str,
        owner: OwnerTag,
        receives_room_brightness: bool,
        hook: &mut dyn SgbBuildHook,
    ) -> Result<()> {
        let empty_flags = HashMap::new();
        let empty_overrides = HashMap::new();
        let empty_client_paths = ClientPathCollection::default();
        let policy = LayerPolicy::default();
        let ctx = LayerContext {
            inherited: InheritanceContext {
                owner,
                receives_room_brightness,
                ..InheritanceContext::root(Mat4::IDENTITY, 0, None, layer_name)
            },
            stain_linear: [1.0; 3],
            default_stain_linear: [1.0; 3],
            layer_policy: &policy,
            common_behavior: None,
            post_color_flags: &empty_flags,
            timelines: None,
            child_sg_overrides: &empty_overrides,
            member_overrides: None,
            client_paths: &empty_client_paths,
        };
        self.process_instance(obj, &ctx, hook, None)
    }

    fn process_layer(
        &mut self,
        layer: &Layer,
        ctx: &LayerContext<'_>,
        hook: &mut dyn SgbBuildHook,
    ) -> Result<()> {
        if ctx.inherited.depth <= 8 {
            let bindings =
                self.behavior_cache
                    .background_parts(self.assets, layer, ctx.common_behavior);
            let mut local_meshes = Vec::new();
            let mut local_lights = Vec::new();
            let capture = crate::scene::capture_room::capture_room_members(
                layer,
                ctx.inherited.effect_layout,
            );
            for obj in &layer.objects {
                if capture.contains(&obj.instance_id) {
                    continue;
                }
                let draw_index = self.draw_items.len();
                let light_index = self.point_lights.len();
                self.process_instance(obj, ctx, hook, bindings.get(&obj.instance_id))?;
                // Nested SGBs resolve their own siblings during recursive traversal.
                if ctx.timelines.is_some() {
                    match &obj.data {
                        LayerEntryData::BgPart(_) if self.draw_items.len() > draw_index => {
                            local_meshes.push(draw_index)
                        }
                        LayerEntryData::Light(_)
                            if self
                                .point_lights
                                .get(light_index)
                                .is_some_and(|l| l.follows_directional_light) =>
                        {
                            local_lights.push(light_index)
                        }
                        _ => {}
                    }
                }
            }
            if let [light] = local_lights.as_slice() {
                for mesh in local_meshes {
                    self.draw_items[mesh].shaft_light = Some(*light);
                }
            }
        }
        Ok(())
    }

    pub fn instantiate_sgb(
        &mut self,
        sgb_path: &str,
        inherited: InheritanceContext<'_>,
        parent_member_overrides: Option<&MemberOverrideMap>,
        hook: &mut dyn SgbBuildHook,
    ) -> Result<()> {
        let InheritanceContext {
            stain_id,
            depth,
            tag_prefix,
            ..
        } = inherited;
        if depth > 8 {
            return Ok(());
        }
        let sgb_path = normalize_path(sgb_path);
        // Apply root SGB state only at depth 0 so nested child SGBs keep auto-play timelines.
        let eff_sgb_state = if depth == 0 { hook.root_sgb_state() } else { 0 };
        let placed_root = depth == 0 && inherited.is_furniture;
        let cache_key = (
            sgb_path.clone(),
            eff_sgb_state,
            inherited.forced_sub_id,
            placed_root,
        );
        if !self.sgb_cache.contains_key(&cache_key) {
            let sgb_started = Instant::now();
            let bytes = self
                .assets
                .read_bytes(&sgb_path)
                .with_context(|| format!("Failed reading SGB {sgb_path}"))?;
            let parsed = Sgb::from_existing(Platform::Win32, &bytes)
                .map_err(|e| anyhow!("Failed parsing SGB {sgb_path}: {e:?}"))?;
            let default_stain_id = extract_sgb_default_stain(&bytes);
            let flags = extract_light_post_color_flags(&bytes);
            let timelines = evaluate_layout_timelines_with_sub_id(
                &bytes,
                eff_sgb_state,
                inherited.forced_sub_id,
                placed_root,
            );
            let member_overrides = extract_shared_group_overrides(&bytes);
            self.sgb_cache.insert(
                cache_key.clone(),
                CachedSgb {
                    sgb: parsed,
                    common_behavior: crate::scene::obsb::common_path(&bytes).map(str::to_owned),
                    default_stain_id,
                    receives_room_brightness: crate::scene::sgb::sgb_receives_room_brightness(
                        &bytes,
                    ),
                    post_color_flags: flags,
                    timelines,
                    member_overrides,
                },
            );
            self.leaf_timings.sgb.add_since(sgb_started);
        }

        // Remove briefly to satisfy borrow checker while recursing
        let cached = self.sgb_cache.remove(&cache_key).unwrap();
        let eff_stain_id = if stain_id != 0 {
            stain_id
        } else {
            cached.default_stain_id
        };
        let eff_default_stain_id = if inherited.default_stain_id != 0 {
            inherited.default_stain_id
        } else {
            cached.default_stain_id
        };
        let eff_stain_linear = self.assets.stain_rgb(eff_stain_id);
        let eff_default_stain_linear = self.assets.stain_rgb(eff_default_stain_id);
        // BrightDisp updates direct layout BG parts. For placed groups the root's
        // housing flag gates the whole BG/SG child traversal (0x1406F94C0, 0x140702E90).
        let receives_room_brightness = if placed_root {
            cached.receives_room_brightness
        } else {
            inherited.receives_room_brightness
        };
        let mut client_paths = ClientPathCollection::default();
        for section in &cached.sgb.sections {
            for lg in &section.layer_groups {
                for layer in &lg.layers {
                    collect_client_paths_from_layer(layer, &mut client_paths);
                }
            }
        }
        if depth == 0 {
            hook.on_root_sgb_loaded(&cached.sgb);
        }
        let empty_policy = LayerPolicy::default();

        let res = (|| -> Result<()> {
            for section in &cached.sgb.sections {
                for lg in &section.layer_groups {
                    for layer in &lg.layers {
                        let sub_tag = if layer.header.name.value.is_empty() {
                            tag_prefix.to_string()
                        } else {
                            format!("{tag_prefix}/{}", layer.header.name.value)
                        };
                        self.process_layer(
                            layer,
                            &LayerContext {
                                inherited: InheritanceContext {
                                    stain_id: eff_stain_id,
                                    default_stain_id: eff_default_stain_id,
                                    receives_room_brightness,
                                    tag_prefix: &sub_tag,
                                    ..inherited
                                },
                                stain_linear: eff_stain_linear,
                                default_stain_linear: eff_default_stain_linear,
                                layer_policy: &empty_policy,
                                common_behavior: cached.common_behavior.as_deref(),
                                post_color_flags: &cached.post_color_flags,
                                timelines: Some(&cached.timelines),
                                child_sg_overrides: &cached.member_overrides,
                                member_overrides: parent_member_overrides,
                                client_paths: &client_paths,
                            },
                            hook,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        self.sgb_cache.insert(cache_key, cached);
        res
    }

    /// Cumulative leaf asset-load timings (snapshot before/after a stage and `delta` them).
    #[must_use]
    pub fn leaf_timings(&self) -> SceneLeafTimings {
        self.leaf_timings
    }

    fn load_pcb_timed(
        &mut self,
        path: &str,
    ) -> Option<std::sync::Arc<crate::assets::pcb::PcbMesh>> {
        let started = Instant::now();
        let pcb = self.assets.load_pcb(path);
        self.leaf_timings.pcb.add_since(started);
        pcb
    }

    fn ensure_mdl_meta(&mut self, mdl_path: &str) -> Result<Option<MdlQuickMeta>> {
        if let Some(m) = self.mdl_meta_cache.as_ref().get(mdl_path) {
            return Ok(Some(m.clone()));
        }
        // Outdoor layers reference a few absent models thousands of times; remember the misses.
        if self.missing_mdl_paths.contains(mdl_path) {
            return Ok(None);
        }
        let started = Instant::now();
        let meta = self.load_mdl_meta_uncached(mdl_path);
        self.leaf_timings.mdl_meta.add_since(started);
        if matches!(meta, Ok(None)) {
            self.missing_mdl_paths.insert(mdl_path.to_string());
        }
        meta
    }

    fn load_mdl_meta_uncached(&mut self, mdl_path: &str) -> Result<Option<MdlQuickMeta>> {
        let Some(bytes) = self.assets.read_and_stage_mdl(mdl_path) else {
            return Ok(None);
        };
        let raw =
            RawMdl::parse_meta_only(&bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
        let mut resolved_mats = Vec::with_capacity(raw.material_names.len());
        for name in &raw.material_names {
            resolved_mats.push(resolve_mdl_material_path(self.assets, mdl_path, name));
        }
        let meta = MdlQuickMeta {
            bg_change_material_index: raw.bg_change_material_index,
            mdl_flags1: raw.flags1,
            model_clip_distance: raw.model_clip_distance,
            material_count: raw.material_names.len(),
            material_paths: resolved_mats,
            bounds_min: raw.bounds_min,
            bounds_max: raw.bounds_max,
        };
        self.mdl_mesh_materials
            .insert(mdl_path.to_string(), raw.mesh_material_indices);
        self.mdl_meta_cache
            .as_mut()
            .insert(mdl_path.to_string(), meta.clone());
        Ok(Some(meta))
    }

    fn expand_bounds(&mut self, world: Mat4, bmin: Vec3, bmax: Vec3, measure_shell: bool) {
        if !bmin.is_finite() || !bmax.is_finite() {
            return;
        }
        for ix in 0..2 {
            for iy in 0..2 {
                for iz in 0..2 {
                    let c = Vec4::new(
                        if ix == 0 { bmin.x } else { bmax.x },
                        if iy == 0 { bmin.y } else { bmax.y },
                        if iz == 0 { bmin.z } else { bmax.z },
                        1.0,
                    );
                    let w = (world * c).truncate();
                    if measure_shell {
                        self.shell_collision.record_shell_corner(w);
                    }
                    self.bounds_min = self.bounds_min.min(w);
                    self.bounds_max = self.bounds_max.max(w);
                }
            }
        }
    }
}

pub fn resolve_mdl_material_path(
    assets: &mut GameAssets,
    mdl_path: &str,
    mat_name: &str,
) -> String {
    let trimmed = mat_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('/') && !trimmed.starts_with('/') {
        return normalize_path(trimmed);
    }
    let suffix = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let norm_mdl = normalize_path(mdl_path);
    if let Some((mdl_dir, _)) = norm_mdl.rsplit_once('/') {
        if let Some((parent_dir, _leaf_dir)) = mdl_dir.rsplit_once('/') {
            let candidate = format!("{parent_dir}/material{suffix}");
            if assets.exists(&candidate) {
                return candidate;
            }
        }
        let sibling = format!("{mdl_dir}/material{suffix}");
        if assets.exists(&sibling) {
            return sibling;
        }
        return format!(
            "{}/material{suffix}",
            mdl_dir.rsplit_once('/').map(|(p, _)| p).unwrap_or(mdl_dir)
        );
    }
    suffix.trim_start_matches('/').to_string()
}
