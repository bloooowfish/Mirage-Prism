mod animation;
mod context;
mod objects;
mod shared_group;
use crate::assets::env::{WeatherCatalog, ZoneEnvironment};
use crate::assets::housing_npc::{
    EmploymentNpcListTable, deterministic_idle_phase, load_employment_npc_lists,
};
use crate::assets::light_clip::{LayoutLightKey, LightClipTable};
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path, yard_sgb_path};
use crate::db::{FurnitureRow, StoredHouseInterior};
use crate::editor::delta::ObjectBuildSpec;
use crate::editor::scene_adapter::SceneInputObject;
use crate::scene::character::assemble::resolve_enpc_appearance_and_timeline;
use crate::scene::character::spec::{CharacterAnimSpec, CharacterSpawnSpec};
use crate::scene::collision::ShellCollisionData;
use crate::scene::ids::{FixtureSlot, ObjectId, SceneOwner, ZoneScope};
use crate::scene::lighting::{
    classify_interior_layer, classify_interior_layer_slot, extract_light_post_color_flags,
    is_chandelier_layer,
};
use crate::scene::sgb::{
    SgbTimelineData, evaluate_layout_timelines_with_sub_id, extract_sgb_default_stain,
    extract_shared_group_overrides,
};
use crate::scene::{
    DrawItem, FixtureMount, MdlQuickMeta, Scene, SceneLight, SingleObjectScene, VfxInstance,
};
use anyhow::{Context, Result, anyhow};
use context::{
    ChildControllerMask, ClientPathCollection, LayerContext, MemberOverrideMap,
    collect_client_paths_from_layer,
};
pub(super) use context::{InheritanceContext, ItemCustomContext, LayerAction};
use glam::{Mat4, Vec3, Vec4};
use physis::layer::{Layer, LayerEntryData};
use physis::lgb::Lgb;
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Instant;

struct CachedSgb {
    sgb: Sgb,
    common_behavior: Option<String>,
    default_stain_id: u8,
    receives_room_brightness: bool,
    post_color_flags: HashMap<u32, [u8; 4]>,
    timelines: SgbTimelineData,
    member_overrides: HashMap<u32, MemberOverrideMap>,
}

pub(super) enum LightClipsRef<'a> {
    Owned(LightClipTable),
    Borrowed(&'a LightClipTable),
}

impl LightClipsRef<'_> {
    pub(super) fn as_ref(&self) -> &LightClipTable {
        match self {
            Self::Owned(t) => t,
            Self::Borrowed(t) => t,
        }
    }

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

pub(super) struct SceneBuilder<'a> {
    started: Instant,
    pub(super) skipped_groups: usize,
    missing_models: usize,
    missing_furniture: usize,
    invalid_transforms: usize,
    pub assets: &'a mut GameAssets,
    pub draw_items: Vec<DrawItem>,
    pub characters: Vec<CharacterSpawnSpec>,
    pub point_lights: Vec<SceneLight>,
    vfx_instances: Vec<VfxInstance>,
    pub(super) fixture_mounts: Vec<FixtureMount>,
    owner_worlds: HashMap<SceneOwner, Mat4>,
    vfx_disabled_owners: std::collections::HashSet<SceneOwner>,
    missing_owners: std::collections::HashSet<SceneOwner>,
    missing_hidden_owners: std::collections::HashSet<SceneOwner>,
    behavior_cache: crate::scene::obsb::BehaviorCache,
    employment_npc_lists: Option<EmploymentNpcListTable>,
    mdl_meta_cache: MetaCacheRef<'a>,
    mdl_mesh_materials: HashMap<String, Vec<u16>>,
    procedural_models: HashMap<String, RawMdl>,
    sgb_cache: HashMap<(String, u8, Option<u32>, bool), CachedSgb>,
    bounds_min: Vec3,
    bounds_max: Vec3,
    pub(super) shell_collision: ShellCollisionData,
    invisible_bg_parts: usize,
    pub(super) light_clips: LightClipsRef<'a>,
}

impl<'a> SceneBuilder<'a> {
    pub(super) fn new(assets: &'a mut GameAssets) -> Self {
        Self {
            started: Instant::now(),
            skipped_groups: 0,
            missing_models: 0,
            missing_furniture: 0,
            invalid_transforms: 0,
            assets,
            draw_items: Vec::new(),
            characters: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            fixture_mounts: Vec::new(),
            owner_worlds: HashMap::new(),
            vfx_disabled_owners: std::collections::HashSet::new(),
            missing_owners: std::collections::HashSet::new(),
            missing_hidden_owners: std::collections::HashSet::new(),
            behavior_cache: Default::default(),
            employment_npc_lists: None,
            mdl_meta_cache: MetaCacheRef::Owned(HashMap::new()),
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

    fn new_borrowed(
        assets: &'a mut GameAssets,
        light_clips: &'a LightClipTable,
        mdl_meta_cache: &'a mut HashMap<String, MdlQuickMeta>,
    ) -> Self {
        Self {
            started: Instant::now(),
            skipped_groups: 0,
            missing_models: 0,
            missing_furniture: 0,
            invalid_transforms: 0,
            assets,
            draw_items: Vec::new(),
            characters: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            fixture_mounts: Vec::new(),
            owner_worlds: HashMap::new(),
            vfx_disabled_owners: std::collections::HashSet::new(),
            missing_owners: std::collections::HashSet::new(),
            missing_hidden_owners: std::collections::HashSet::new(),
            behavior_cache: Default::default(),
            employment_npc_lists: None,
            mdl_meta_cache: MetaCacheRef::Borrowed(mdl_meta_cache),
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

    fn build_employment_npc_spec(
        assets: &mut GameAssets,
        lists_cache: &mut Option<EmploymentNpcListTable>,
        npc_list_id: u32,
        variant: Option<(u8, u8, u32)>,
        world: Mat4,
        visible: bool,
        user_tag: u64,
    ) -> Option<CharacterSpawnSpec> {
        let lists = match lists_cache {
            Some(table) => table,
            None => lists_cache.insert(load_employment_npc_lists(assets).ok()?),
        };
        let (race_id, gender, explicit_id) = match variant {
            Some((r, g, e)) => (Some(r), Some(g), e),
            None => (None, None, 0),
        };
        let resolved = lists.resolve(npc_list_id, race_id, gender, explicit_id)?;
        let (appearance, timeline_key) =
            resolve_enpc_appearance_and_timeline(assets, resolved.enpc_base_id).ok()?;
        Some(CharacterSpawnSpec {
            appearance,
            anim: CharacterAnimSpec::LoopClip {
                pap_path: None,
                timeline_key,
                clip_name: None,
                speed: 1.0,
                phase_offset_sec: deterministic_idle_phase(user_tag),
            },
            world,
            visible,
            cast_shadows: true,
            user_tag,
        })
    }

    fn report_omissions(&self) {
        if self.skipped_groups
            + self.missing_models
            + self.missing_furniture
            + self.invalid_transforms
            + self.missing_owners.len()
            > 0
        {
            tracing::warn!(target: "mirage_prism::scene",
                skipped_groups = self.skipped_groups, missing_models = self.missing_models,
                missing_furniture = self.missing_furniture, placeholders = self.missing_owners.len(),
                invalid_transforms = self.invalid_transforms, "Scene built with missing components");
        }
    }

    fn finish_single(self) -> SingleObjectScene {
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

    pub(super) fn finish(
        self,
        territory_id: u16,
        default_light_level: u8,
        default_enable_ssao: bool,
        env: ZoneEnvironment,
        summary: String,
    ) -> Scene {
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
            unique_mtrl_variants.insert(crate::assets::SceneMtrlManifestEntry {
                path: mtrl_path,
                any_clip,
                bounded_dither,
                movable,
            });
        }
        self.assets.set_scene_prefetch_manifest(
            unique_mdls.into_iter().collect(),
            unique_mtrl_variants.into_iter().collect(),
        );
        self.report_omissions();
        tracing::info!(target: "mirage_prism::scene",
            territory = territory_id, objects = self.owner_worlds.len(),
            draws = self.draw_items.len(), lights = self.point_lights.len(),
            effects = self.vfx_instances.len(), elapsed_ms = self.started.elapsed().as_millis() as u64,
            "Scene build completed");
        let mut shell_collision = self.shell_collision;
        shell_collision.refresh_bounds();
        Scene {
            draw_items: self.draw_items,
            characters: self.characters,
            point_lights: self.point_lights,
            vfx_instances: self.vfx_instances,
            fixture_mounts: self.fixture_mounts,
            owner_worlds: self.owner_worlds,
            vfx_disabled_owners: self.vfx_disabled_owners,
            missing_owners: self.missing_owners,
            missing_hidden_owners: self.missing_hidden_owners,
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
        }
    }

    pub(in crate::scene) fn add_procedural_mesh(
        &mut self,
        mdl_path: String,
        raw_mdl: RawMdl,
        mtrl_path: String,
        owner: SceneOwner,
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

    pub(in crate::scene) fn add_static_mdl_prop(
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
            owner: SceneOwner::Shell,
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

    pub(super) fn record_owner_world(&mut self, owner: SceneOwner, world: Mat4) {
        self.owner_worlds.insert(owner, world);
    }

    pub(super) fn load_light_clips(&mut self, path: Option<&str>, housing: bool) {
        self.light_clips = LightClipsRef::Owned(LightClipTable::load(self.assets, path, housing));
    }

    pub(super) fn load_territory_lgb(
        &mut self,
        lgb: &Lgb,
        lgb_bytes: &[u8],
        interior: &StoredHouseInterior,
        sgb_state: u8,
        effect_layout: crate::scene::capture_room::EffectLayout,
    ) -> Result<()> {
        let post_color_flags = extract_light_post_color_flags(lgb_bytes);
        let sg_overrides = extract_shared_group_overrides(lgb_bytes);
        let mut client_paths = ClientPathCollection::default();
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                collect_client_paths_from_layer(layer, &mut client_paths);
            }
        }
        let mut custom = ItemCustomContext {
            material_item_key: 0,
            aquarium: None,
            sgb_state,
        };
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                let layer_name = layer.header.name.value.as_str();
                let layer_action = classify_interior_layer(self.assets, layer_name, interior);
                let layer_owner = classify_interior_layer_slot(layer_name)
                    .map_or(SceneOwner::Shell, SceneOwner::Fixture);
                let is_chandelier = is_chandelier_layer(layer_name);
                self.process_layer(
                    layer,
                    &LayerContext {
                        inherited: InheritanceContext {
                            effect_layout,
                            owner: layer_owner,
                            is_chandelier,
                            ..InheritanceContext::root(Mat4::IDENTITY, 0, None, layer_name)
                        },
                        stain_linear: [1.0; 3],
                        default_stain_linear: [1.0; 3],
                        action: &layer_action,
                        fixtures: Some(interior),
                        common_behavior: None,
                        post_color_flags: &post_color_flags,
                        timelines: None,
                        child_sg_overrides: &sg_overrides,
                        member_overrides: None,
                        client_paths: &client_paths,
                    },
                    &mut custom,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn load_furniture(&mut self, rows: &[FurnitureRow], sgb_state: u8) -> Result<()> {
        for (idx, row) in rows.iter().enumerate() {
            let Some(entry) = self.assets.furniture.get(&row.catalog_id) else {
                self.missing_furniture += 1;
                continue;
            };
            let world = Mat4::from_translation(Vec3::from_array(row.pos))
                * Mat4::from_rotation_y(row.rotation);
            let obj_id = ObjectId::new((idx as u64) + 1).expect("1-based furniture id is non-zero");
            let owner = SceneOwner::Placed(obj_id);
            // The permit SGB is a placement proxy. Its employment NPC is spawned as a live actor.
            if let Some(npc_list_id) = entry.employment_npc_list_id() {
                self.owner_worlds.insert(owner, world);
                let variant = row
                    .object_data
                    .npc_variant
                    .map(|v| (v.race_id, v.gender, v.enpc_base_id));
                if let Some(spec) = Self::build_employment_npc_spec(
                    self.assets,
                    &mut self.employment_npc_lists,
                    npc_list_id,
                    variant,
                    world,
                    true,
                    obj_id.0.get(),
                ) {
                    self.characters.push(spec);
                }
                continue;
            }
            let sgb_path = entry.sgb_path();
            let mut custom = ItemCustomContext::from_furniture_row(self.assets, row, sgb_state);
            let tag = format!("furn:{}:{}", row.slot, row.item_id);
            let mut root_ctx = InheritanceContext::root(world, row.stain, Some(idx as u32), &tag);
            root_ctx.owner = owner;
            self.owner_worlds.insert(owner, world);

            if self
                .instantiate_sgb(&sgb_path, &mut custom, root_ctx, None)
                .is_err()
            {
                self.skipped_groups += 1;
            }
        }
        Ok(())
    }

    pub(super) fn load_input_objects(
        &mut self,
        scope: ZoneScope,
        objects: &[SceneInputObject],
    ) -> Result<()> {
        for obj in objects {
            let world = obj.transform.to_mat4();
            let owner = SceneOwner::Placed(obj.id);
            let sgb_path = match resolve_object_sgb_path(self.assets, scope, obj.catalog_id) {
                ResolvedObjectSgb::Sgb(path) => path,
                ResolvedObjectSgb::EmploymentPermit(npc_list_id) => {
                    self.owner_worlds.insert(owner, world);
                    let variant = obj
                        .object_data
                        .npc_variant
                        .map(|v| (v.race_id, v.gender, v.enpc_base_id));
                    if let Some(spec) = Self::build_employment_npc_spec(
                        self.assets,
                        &mut self.employment_npc_lists,
                        npc_list_id,
                        variant,
                        world,
                        !obj.hidden,
                        obj.id.0.get(),
                    ) {
                        self.characters.push(spec);
                    }
                    continue;
                }
                ResolvedObjectSgb::MissingAsset => {
                    self.owner_worlds.insert(owner, world);
                    self.missing_owners.insert(owner);
                    if obj.hidden {
                        self.missing_hidden_owners.insert(owner);
                    }
                    self.expand_bounds(
                        world,
                        crate::scene::PLACEHOLDER_LOCAL_MIN,
                        crate::scene::PLACEHOLDER_LOCAL_MAX,
                        false,
                    );
                    continue;
                }
            };
            let mut custom = ItemCustomContext::from_object_data(
                self.assets,
                obj.material_item_key,
                &obj.object_data,
                obj.sgb_state,
            );
            let tag = format!("obj:{}:{}", obj.id.0.get(), obj.catalog_id);
            let mut root_ctx =
                InheritanceContext::root(world, obj.stain, Some(obj.id.0.get() as u32), &tag);
            root_ctx.owner = owner;
            root_ctx.editor_hidden = obj.hidden;
            root_ctx.vfx_disabled = obj.vfx_disabled;
            if obj.vfx_disabled {
                self.vfx_disabled_owners.insert(owner);
            }
            self.owner_worlds.insert(owner, world);

            self.instantiate_sgb(&sgb_path, &mut custom, root_ctx, None)
                .with_context(|| {
                    format!("loading placed object {} ({sgb_path})", obj.id.0.get())
                })?;
        }
        Ok(())
    }

    pub(super) fn build_single_object(
        assets: &mut GameAssets,
        light_clips: &LightClipTable,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        owner: SceneOwner,
        spec: &ObjectBuildSpec,
    ) -> Result<SingleObjectScene> {
        let sgb_path = match resolve_object_sgb_path(assets, spec.scope, spec.catalog_id) {
            ResolvedObjectSgb::Sgb(path) => path,
            ResolvedObjectSgb::EmploymentPermit(npc_list_id) => {
                let mut lists_cache = None;
                let variant = spec
                    .object_data
                    .npc_variant
                    .map(|v| (v.race_id, v.gender, v.enpc_base_id));
                let character = Self::build_employment_npc_spec(
                    assets,
                    &mut lists_cache,
                    npc_list_id,
                    variant,
                    spec.world,
                    !spec.hidden,
                    spec.id.0.get(),
                );
                return Ok(SingleObjectScene {
                    character,
                    ..SingleObjectScene::empty()
                });
            }
            ResolvedObjectSgb::MissingAsset => {
                return Ok(SingleObjectScene {
                    missing_placeholder: true,
                    bounds_min: crate::scene::PLACEHOLDER_LOCAL_MIN,
                    bounds_max: crate::scene::PLACEHOLDER_LOCAL_MAX,
                    ..SingleObjectScene::empty()
                });
            }
        };
        let mut custom = ItemCustomContext::from_object_data(
            assets,
            spec.material_item_key,
            &spec.object_data,
            spec.sgb_state,
        );
        let owner_furniture_id = match owner {
            SceneOwner::Placed(id) => Some(id.0.get() as u32),
            SceneOwner::Shell | SceneOwner::Fixture(_) => None,
        };
        let tag = format!("obj:{}:{}", spec.id.0.get(), spec.catalog_id);
        let mut root_ctx =
            InheritanceContext::root(spec.world, spec.stain, owner_furniture_id, &tag);
        root_ctx.owner = owner;
        root_ctx.is_furniture = matches!(owner, SceneOwner::Placed(_));
        root_ctx.editor_hidden = spec.hidden;
        root_ctx.vfx_disabled = spec.vfx_disabled;

        let mut builder = SceneBuilder::new_borrowed(assets, light_clips, mdl_meta_cache);
        builder.instantiate_sgb(&sgb_path, &mut custom, root_ctx, None)?;
        Ok(builder.finish_single())
    }

    pub(super) fn build_fixture_mounts(
        assets: &mut GameAssets,
        light_clips: &LightClipTable,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        slot: FixtureSlot,
        fixture_id: u32,
        stain: u8,
        mounts: &[FixtureMount],
    ) -> Result<SingleObjectScene> {
        let mut builder = SceneBuilder::new_borrowed(assets, light_clips, mdl_meta_cache);
        let eff_stain = if stain == u8::MAX { 0 } else { stain };
        for mount in mounts.iter().filter(|m| m.slot == slot) {
            let Some(sgb_path) = resolve_fixture_mount_sgb(builder.assets, mount, fixture_id)?
            else {
                continue;
            };
            let mut custom = ItemCustomContext::default();
            let inherited = InheritanceContext {
                parent_world: mount.world,
                effect_layout: crate::scene::capture_room::EffectLayout::Ordinary,
                stain_id: eff_stain,
                default_stain_id: 0,
                depth: 1,
                layout_key: mount.layout_instance_id.map(LayoutLightKey::root),
                parent_root_world: None,
                parent_anim_chain: &[],
                ctrl_mask: ChildControllerMask::default(),
                forced_sub_id: None,
                is_furniture: false,
                collect_collision: true,
                receives_room_brightness: !matches!(slot, FixtureSlot::Exterior(_)),
                owner: SceneOwner::Fixture(slot),
                owner_furniture_id: None,
                is_chandelier: mount.is_chandelier,
                editor_hidden: false,
                vfx_disabled: false,
                tag_prefix: &mount.layer_name,
            };
            builder
                .instantiate_sgb(
                    &sgb_path,
                    &mut custom,
                    inherited,
                    mount.member_overrides.as_ref(),
                )
                .with_context(|| format!("loading required {slot:?} mount {sgb_path}"))?;
        }
        Ok(builder.finish_single())
    }

    pub(in crate::scene) fn process_plot_shell_instance(
        &mut self,
        obj: &physis::layer::InstanceObject,
        layer_name: &str,
        custom: &mut ItemCustomContext,
    ) -> Result<()> {
        let empty_flags = HashMap::new();
        let empty_overrides = HashMap::new();
        let empty_client_paths = ClientPathCollection::default();
        let ctx = LayerContext {
            inherited: InheritanceContext {
                owner: SceneOwner::Shell,
                receives_room_brightness: false,
                ..InheritanceContext::root(Mat4::IDENTITY, 0, None, layer_name)
            },
            stain_linear: [1.0; 3],
            default_stain_linear: [1.0; 3],
            action: &LayerAction::None,
            fixtures: None,
            common_behavior: None,
            post_color_flags: &empty_flags,
            timelines: None,
            child_sg_overrides: &empty_overrides,
            member_overrides: None,
            client_paths: &empty_client_paths,
        };
        self.process_instance(obj, &ctx, custom, None)
    }

    fn process_layer(
        &mut self,
        layer: &Layer,
        ctx: &LayerContext<'_>,
        custom: &mut ItemCustomContext,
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
                self.process_instance(obj, ctx, custom, bindings.get(&obj.instance_id))?;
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

    pub(in crate::scene) fn instantiate_sgb(
        &mut self,
        sgb_path: &str,
        custom: &mut ItemCustomContext,
        inherited: InheritanceContext<'_>,
        parent_member_overrides: Option<&MemberOverrideMap>,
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
        // Apply global `--sgb-state` only at the root SGB so nested child SGBs keep auto-play timelines.
        let eff_sgb_state = if depth == 0 { custom.sgb_state } else { 0 };
        let placed_root = depth == 0 && inherited.is_furniture;
        let cache_key = (
            sgb_path.clone(),
            eff_sgb_state,
            inherited.forced_sub_id,
            placed_root,
        );
        if !self.sgb_cache.contains_key(&cache_key) {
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
        if depth == 0
            && let Some(aq) = &mut custom.aquarium
            && aq.fish_markers.is_empty()
        {
            for section in &cached.sgb.sections {
                for lg in &section.layer_groups {
                    for layer in &lg.layers {
                        for obj in &layer.objects {
                            if matches!(obj.data, LayerEntryData::PositionMarker(_)) {
                                aq.fish_markers.push(Vec3::from(obj.transform.translation));
                            }
                        }
                    }
                }
            }
        }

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
                                action: &LayerAction::None,
                                fixtures: None,
                                common_behavior: cached.common_behavior.as_deref(),
                                post_color_flags: &cached.post_color_flags,
                                timelines: Some(&cached.timelines),
                                child_sg_overrides: &cached.member_overrides,
                                member_overrides: parent_member_overrides,
                                client_paths: &client_paths,
                            },
                            custom,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        self.sgb_cache.insert(cache_key, cached);
        res
    }

    fn ensure_mdl_meta(&mut self, mdl_path: &str) -> Result<Option<MdlQuickMeta>> {
        if let Some(m) = self.mdl_meta_cache.as_ref().get(mdl_path) {
            return Ok(Some(m.clone()));
        }
        let Some(bytes) = self.assets.try_read_uncached(mdl_path) else {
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

enum ResolvedObjectSgb {
    Sgb(String),
    EmploymentPermit(u32),
    MissingAsset,
}

fn resolve_object_sgb_path(
    assets: &GameAssets,
    scope: ZoneScope,
    catalog_id: u16,
) -> ResolvedObjectSgb {
    if catalog_id == 0 {
        return ResolvedObjectSgb::MissingAsset;
    }
    match scope {
        ZoneScope::Interior => {
            let Some(entry) = assets.furniture.get(&catalog_id) else {
                return ResolvedObjectSgb::MissingAsset;
            };
            if let Some(npc_list_id) = entry.employment_npc_list_id() {
                ResolvedObjectSgb::EmploymentPermit(npc_list_id)
            } else {
                ResolvedObjectSgb::Sgb(entry.sgb_path())
            }
        }
        ZoneScope::Exterior => {
            let Some(entry) = assets.yard_objects.get(&catalog_id) else {
                return ResolvedObjectSgb::MissingAsset;
            };
            ResolvedObjectSgb::Sgb(yard_sgb_path(entry.model_key))
        }
    }
}

fn resolve_fixture_mount_sgb(
    assets: &mut GameAssets,
    mount: &FixtureMount,
    fixture_id: u32,
) -> Result<Option<String>> {
    if fixture_id == 0 {
        return Ok((!mount.default_sgb.is_empty()).then(|| mount.default_sgb.clone()));
    }
    let replacement = match mount.slot {
        FixtureSlot::GroundChandelier
        | FixtureSlot::TopChandelier
        | FixtureSlot::CellarChandelier
        | FixtureSlot::GrandChandelier => assets.interior_chandelier_sgb(fixture_id),
        FixtureSlot::InteriorWindow => assets.interior_window_sgb(fixture_id),
        FixtureSlot::InteriorDoor => {
            if mount.is_door_back {
                // Some valid doors reuse the shell's back face instead of shipping a back SGB.
                assets.interior_door_back_sgb(fixture_id).or_else(|| {
                    assets.interior_door_sgb(fixture_id).and_then(|_| {
                        (!mount.default_sgb.is_empty()).then(|| mount.default_sgb.clone())
                    })
                })
            } else {
                assets.interior_door_sgb(fixture_id)
            }
        }
        FixtureSlot::Exterior(kind) => {
            assets.exterior_part_sgb(fixture_id, kind, &mount.default_sgb)
        }
        FixtureSlot::GroundWalls
        | FixtureSlot::GroundFloor
        | FixtureSlot::TopWalls
        | FixtureSlot::TopFloor
        | FixtureSlot::CellarWalls
        | FixtureSlot::CellarFloor => None,
    };
    replacement.map(Some).with_context(|| {
        format!(
            "unavailable fixture {fixture_id} for required {:?} mount {}",
            mount.slot, mount.default_sgb
        )
    })
}

fn fallback_fish_offset(target_sgb: &str, slot_idx: usize) -> Vec3 {
    if target_sgb.contains("/ll/") {
        const LL_OFFSETS: [Vec3; 4] = [
            Vec3::new(-2.04, 2.25, 0.0),
            Vec3::new(0.0, 1.94, -0.63),
            Vec3::new(-0.10, 1.13, 0.58),
            Vec3::new(1.87, 1.02, 0.07),
        ];
        LL_OFFSETS[slot_idx % LL_OFFSETS.len()]
    } else if target_sgb.contains("/la/") {
        Vec3::new(0.0, 1.15, 0.0)
    } else if target_sgb.contains("/mi/") {
        Vec3::new(0.0, 0.75, 0.0)
    } else {
        Vec3::new(0.0, 0.45, 0.0)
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
