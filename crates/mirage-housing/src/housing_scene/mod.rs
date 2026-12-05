pub mod estate;
pub mod exterior;
pub mod hook;
pub mod ids;
pub mod input;
pub mod lighting;
pub mod meadow;
pub mod ward_terrain;

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use physis::layer::LayerEntryData;
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};

pub use self::estate::{resolve_estate_territory, resolve_shell_territory};
use self::hook::{HousingItemHook, InteriorTerritoryHook};
pub use self::ids::{FixtureSlot, ObjectId, SceneOwner, ZoneScope};
pub use self::lighting::InteriorOverrides;
use self::lighting::load_default_interior_env;

use self::input::{ObjectBuildSpec, SceneInput, SceneInputObject, compute_item_collision_radius};
use crate::assets::env::load_zone_environment;
use crate::assets::light_clip::{LayoutLightKey, LightClipTable};
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path};
use crate::db::load_estate;
use crate::housing_assets::npc::{
    EmploymentNpcListTable, deterministic_idle_phase, load_employment_npc_lists,
};
use crate::housing_assets::{HousingAssetTables, yard_sgb_path};
use crate::model::{EstateData, FurnitureRow};
use crate::scene::build_profile::{LapClock, SceneBuildProfile};
use crate::scene::builder::{ChildControllerMask, InheritanceContext, NoopBuildHook, SceneBuilder};
use crate::scene::character::assemble::resolve_enpc_appearance_and_timeline;
use crate::scene::character::spec::{CharacterAnimSpec, CharacterSpawnSpec};
use crate::scene::{MdlQuickMeta, Scene, SceneMount, SingleObjectScene, load_territory_lgb_bytes};

pub const PLACEHOLDER_LOCAL_MIN: Vec3 = Vec3::new(-0.32, 0.0, -0.32);
pub const PLACEHOLDER_LOCAL_MAX: Vec3 = Vec3::new(0.32, 0.64, 0.32);

const MOUNT_FLAG_CHANDELIER: u32 = 1 << 0;
const MOUNT_FLAG_DOOR_BACK: u32 = 1 << 1;

#[derive(Clone, Debug, Default)]
pub struct TableCustomOptions {
    pub material_key: u16,
    pub aquarium_fish: Vec<u32>,
    pub aquarium_trim: u8,
    pub aquarium_water: u8,
    pub sgb_state: u8,
}

/// Captures an architectural SGB mount point (chandelier, interior window, interior door, or
/// exterior part) from the territory LGB / plot SGB so Tier 3 fixture style swaps can splice
/// replacements in place.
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

impl FixtureMount {
    pub fn to_scene_mount(&self) -> SceneMount {
        let mut user_flags = 0u32;
        if self.is_chandelier {
            user_flags |= MOUNT_FLAG_CHANDELIER;
        }
        if self.is_door_back {
            user_flags |= MOUNT_FLAG_DOOR_BACK;
        }
        SceneMount {
            owner: SceneOwner::Fixture(self.slot).to_owner_tag(),
            world: self.world,
            default_sgb: self.default_sgb.clone(),
            user_flags,
            layer_name: self.layer_name.clone(),
            layout_instance_id: self.layout_instance_id,
            member_overrides: self.member_overrides.clone(),
        }
    }

    pub fn from_scene_mount(mount: &SceneMount) -> Option<Self> {
        let SceneOwner::Fixture(slot) = SceneOwner::from_owner_tag(mount.owner)? else {
            return None;
        };
        Some(Self {
            slot,
            world: mount.world,
            default_sgb: mount.default_sgb.clone(),
            is_chandelier: (mount.user_flags & MOUNT_FLAG_CHANDELIER) != 0,
            is_door_back: (mount.user_flags & MOUNT_FLAG_DOOR_BACK) != 0,
            layer_name: mount.layer_name.clone(),
            layout_instance_id: mount.layout_instance_id,
            member_overrides: mount.member_overrides.clone(),
        })
    }
}

/// Decodes all housing `FixtureMount` entries captured on a built `Scene`.
pub fn fixture_mounts(scene: &Scene) -> Vec<FixtureMount> {
    scene
        .mounts
        .iter()
        .filter_map(FixtureMount::from_scene_mount)
        .collect()
}

pub struct FixtureMountRequest<'a> {
    pub slot: FixtureSlot,
    pub fixture_id: u32,
    pub stain: u8,
    pub mounts: &'a [FixtureMount],
}

pub fn build_table_only(
    assets: &mut GameAssets,
    catalog_id: Option<u16>,
    stain_id: u8,
    custom: &TableCustomOptions,
) -> Result<Scene> {
    let housing = HousingAssetTables::load(assets)?;
    let mut builder = SceneBuilder::new(assets);
    let (chosen_id, sgb_path) = if let Some(id) = catalog_id {
        let p = housing.furniture_sgb_path(id).ok_or_else(|| {
            crate::logging::ClassifiedError::new(
                "missing_furniture_sgb",
                format!("Furniture catalog_id {} has no SGB path", id),
            )
        })?;
        (id, p)
    } else if let Some((&id, _)) = housing
        .furniture
        .iter()
        .find(|(_, entry)| entry.model_key == 1)
        && let Some(p) = housing.furniture_sgb_path(id)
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

    let mut hook = HousingItemHook::from_table_options(&housing, custom);
    let table_tag = format!("table:{chosen_id}");
    let mut root_ctx = InheritanceContext::root(Mat4::IDENTITY, stain_id, Some(0), &table_tag);
    let table_owner =
        SceneOwner::Placed(ObjectId::new(1).expect("table object id is non-zero")).to_owner_tag();
    root_ctx.owner = table_owner;
    builder.record_owner_world(table_owner, Mat4::IDENTITY);
    builder.instantiate_sgb(&sgb_path, root_ctx, None, &mut hook)?;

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
) -> Result<Scene> {
    let mut clock = LapClock::start();
    let mut profile = SceneBuildProfile::default();
    let housing = HousingAssetTables::load(assets)?;
    profile.push("housing tables (excel)", clock.lap());
    let estate_data: Option<EstateData> = if let Some(p) = db_path {
        Some(load_estate(p, land_ident)?)
    } else {
        None
    };
    profile.push("estate db (sqlite)", clock.lap());

    let territory_id =
        resolve_estate_territory(territory_override, estate_data.as_ref().map(|e| &e.estate));
    let (bg_name, lgb_path, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, territory_id)?;
    profile.push("territory lgb read+parse", clock.lap());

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
    profile.push("zone environment (env/amb/weather)", clock.lap());
    let mut builder = SceneBuilder::new(assets);
    builder.load_light_clips(env.light_clip_path.as_deref(), env.is_indoor_housing);
    profile.push("light clips", clock.lap());
    let mut territory_hook = InteriorTerritoryHook {
        housing: &housing,
        interior: &interior,
        sgb_state,
    };
    let leaves_before = builder.leaf_timings();
    builder.load_territory_lgb(
        &lgb,
        &lgb_bytes,
        crate::scene::capture_room::EffectLayout::territory(env.is_indoor_housing),
        &mut territory_hook,
    )?;
    profile.push_with_leaves(
        "territory layers",
        clock.lap(),
        builder.leaf_timings().delta(leaves_before),
    );

    let leaves_before = builder.leaf_timings();
    let furn_count = if !empty_room {
        if let Some(ed) = &estate_data {
            load_furniture(&mut builder, &housing, &ed.furniture, sgb_state)?;
            ed.furniture.len()
        } else {
            0
        }
    } else {
        0
    };
    profile.push_with_leaves(
        "furniture",
        clock.lap(),
        builder.leaf_timings().delta(leaves_before),
    );
    builder.build_profile = profile;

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

pub fn build_from_input(assets: &mut GameAssets, input: &SceneInput) -> Result<Scene> {
    let housing = HousingAssetTables::load(assets)?;
    build_from_input_with_tables(assets, &housing, input)
}

pub fn build_from_input_with_tables(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
) -> Result<Scene> {
    build_from_input_with_caches(assets, housing, input, None)
}

pub fn build_from_input_with_caches(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
    mdl_meta_cache: Option<&mut HashMap<String, MdlQuickMeta>>,
) -> Result<Scene> {
    if input.scope == ZoneScope::Exterior {
        return exterior::build_exterior_studio_scene(assets, housing, input, mdl_meta_cache);
    }

    let (bg_name, lgb_path, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, input.territory_id)?;

    let mut interior = input.interior.clone();
    if input.is_single_room {
        interior.window_style = 0;
        interior.door_style = 0;
        interior.window_stain = 0;
        interior.door_stain = 0;
    }

    let env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
    let mut builder = match mdl_meta_cache {
        Some(cache) => SceneBuilder::with_mdl_meta_cache(assets, cache),
        None => SceneBuilder::new(assets),
    };
    builder.load_light_clips(env.light_clip_path.as_deref(), env.is_indoor_housing);
    let mut territory_hook = InteriorTerritoryHook {
        housing,
        interior: &interior,
        sgb_state: 0,
    };
    builder.load_territory_lgb(
        &lgb,
        &lgb_bytes,
        crate::scene::capture_room::EffectLayout::territory(env.is_indoor_housing),
        &mut territory_hook,
    )?;
    load_input_objects(&mut builder, housing, input.scope, &input.objects)?;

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
    housing: &HousingAssetTables,
    light_clips: &LightClipTable,
    mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
    owner: SceneOwner,
    spec: &ObjectBuildSpec,
) -> Result<SingleObjectScene> {
    let sgb_path = match resolve_object_sgb_path(housing, spec.scope, spec.catalog_id) {
        ResolvedObjectSgb::Sgb(path) => path,
        ResolvedObjectSgb::EmploymentPermit(npc_list_id) => {
            let mut lists_cache = None;
            let variant = spec
                .object_data
                .npc_variant
                .map(|v| (v.race_id, v.gender, v.enpc_base_id));
            let character = build_employment_npc_spec(
                assets,
                &mut lists_cache,
                npc_list_id,
                variant,
                spec.world,
                !spec.hidden,
                (owner.to_owner_tag().0, spec.id.0.get()),
            );
            return Ok(SingleObjectScene {
                character,
                ..SingleObjectScene::empty()
            });
        }
        ResolvedObjectSgb::MissingAsset => {
            return Ok(SingleObjectScene {
                missing_placeholder: true,
                bounds_min: PLACEHOLDER_LOCAL_MIN,
                bounds_max: PLACEHOLDER_LOCAL_MAX,
                ..SingleObjectScene::empty()
            });
        }
    };
    let mut hook = HousingItemHook::from_object_data(
        housing,
        spec.material_item_key,
        &spec.object_data,
        spec.sgb_state,
    );
    let owner_furniture_id = match owner {
        SceneOwner::Placed(id) => Some(id.0.get() as u32),
        SceneOwner::Shell | SceneOwner::Fixture(_) => None,
    };
    let tag = format!("obj:{}:{}", spec.id.0.get(), spec.catalog_id);
    let mut root_ctx = InheritanceContext::root(spec.world, spec.stain, owner_furniture_id, &tag);
    root_ctx.owner = owner.to_owner_tag();
    root_ctx.is_furniture = matches!(owner, SceneOwner::Placed(_));
    root_ctx.editor_hidden = spec.hidden;
    root_ctx.vfx_disabled = spec.vfx_disabled;

    let mut builder = SceneBuilder::new_borrowed(assets, light_clips, mdl_meta_cache);
    builder.instantiate_sgb(&sgb_path, root_ctx, None, &mut hook)?;
    Ok(builder.finish_single())
}

pub fn build_fixture_mounts(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    light_clips: &LightClipTable,
    mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
    req: FixtureMountRequest<'_>,
) -> Result<SingleObjectScene> {
    let mut builder = SceneBuilder::new_borrowed(assets, light_clips, mdl_meta_cache);
    let eff_stain = if req.stain == u8::MAX { 0 } else { req.stain };
    let mut hook = NoopBuildHook::default();
    for mount in req.mounts.iter().filter(|m| m.slot == req.slot) {
        let Some(sgb_path) =
            resolve_fixture_mount_sgb(builder.assets, housing, mount, req.fixture_id)?
        else {
            continue;
        };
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
            receives_room_brightness: !matches!(req.slot, FixtureSlot::Exterior(_)),
            owner: SceneOwner::Fixture(req.slot).to_owner_tag(),
            owner_furniture_id: None,
            is_chandelier: mount.is_chandelier,
            editor_hidden: false,
            vfx_disabled: false,
            tag_prefix: &mount.layer_name,
        };
        builder
            .instantiate_sgb(
                &sgb_path,
                inherited,
                mount.member_overrides.as_ref(),
                &mut hook,
            )
            .with_context(|| format!("loading required {:?} mount {sgb_path}", req.slot))?;
    }
    Ok(builder.finish_single())
}

/// Resolves an item's collision radius matching retail `ffxiv_dx11.exe` `sub_14072F530`:
/// prefers `SphereCastRange` (`type 75`), then the first non-empty `BgPart` (`type 1`).
pub fn resolve_retail_collision_radius(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
    scope: ZoneScope,
    catalog_id: u16,
) -> Option<f32> {
    let sgb_path = match scope {
        ZoneScope::Interior => housing.furniture_sgb_path(catalog_id)?,
        ZoneScope::Exterior => housing.yard_object_sgb_path(catalog_id)?,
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

fn build_employment_npc_spec(
    assets: &mut GameAssets,
    lists_cache: &mut Option<EmploymentNpcListTable>,
    npc_list_id: u32,
    variant: Option<(u8, u8, u32)>,
    world: Mat4,
    visible: bool,
    tag_and_phase_seed: (u64, u64),
) -> Option<CharacterSpawnSpec> {
    let (user_tag, phase_seed) = tag_and_phase_seed;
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
            phase_offset_sec: deterministic_idle_phase(phase_seed),
        },
        world,
        visible,
        cast_shadows: true,
        user_tag,
    })
}

fn load_furniture(
    builder: &mut SceneBuilder<'_>,
    housing: &HousingAssetTables,
    rows: &[FurnitureRow],
    sgb_state: u8,
) -> Result<()> {
    let roots: Vec<String> = rows
        .iter()
        .filter_map(|row| housing.furniture.get(&row.catalog_id))
        .filter(|entry| entry.employment_npc_list_id().is_none())
        .map(|entry| entry.sgb_path())
        .collect();
    builder.prefetch_sgb_trees(&roots);
    let mut employment_npc_lists = None;
    for (idx, row) in rows.iter().enumerate() {
        let Some(entry) = housing.furniture.get(&row.catalog_id) else {
            builder.note_missing_item();
            continue;
        };
        let world =
            Mat4::from_translation(Vec3::from_array(row.pos)) * Mat4::from_rotation_y(row.rotation);
        let obj_id = ObjectId::new((idx as u64) + 1).expect("1-based furniture id is non-zero");
        let owner = SceneOwner::Placed(obj_id).to_owner_tag();
        // The permit SGB is a placement proxy. Its employment NPC is spawned as a live actor.
        if let Some(npc_list_id) = entry.employment_npc_list_id() {
            builder.record_owner_world(owner, world);
            let variant = row
                .object_data
                .npc_variant
                .map(|v| (v.race_id, v.gender, v.enpc_base_id));
            if let Some(spec) = build_employment_npc_spec(
                builder.assets,
                &mut employment_npc_lists,
                npc_list_id,
                variant,
                world,
                true,
                (owner.0, obj_id.0.get()),
            ) {
                builder.characters.push(spec);
            }
            continue;
        }
        let sgb_path = entry.sgb_path();
        let mut hook = HousingItemHook::from_furniture_row(housing, row, sgb_state);
        let tag = format!("furn:{}:{}", row.slot, row.item_id);
        let mut root_ctx = InheritanceContext::root(world, row.stain, Some(idx as u32), &tag);
        root_ctx.owner = owner;
        builder.record_owner_world(owner, world);

        if builder
            .instantiate_sgb(&sgb_path, root_ctx, None, &mut hook)
            .is_err()
        {
            builder.skipped_groups += 1;
        }
    }
    Ok(())
}

pub(crate) fn load_input_objects(
    builder: &mut SceneBuilder<'_>,
    housing: &HousingAssetTables,
    scope: ZoneScope,
    objects: &[SceneInputObject],
) -> Result<()> {
    let roots: Vec<String> = objects
        .iter()
        .filter_map(
            |obj| match resolve_object_sgb_path(housing, scope, obj.catalog_id) {
                ResolvedObjectSgb::Sgb(path) => Some(path),
                _ => None,
            },
        )
        .collect();
    builder.prefetch_sgb_trees(&roots);
    let mut employment_npc_lists = None;
    for obj in objects {
        let world = obj.transform.to_mat4();
        let owner = SceneOwner::Placed(obj.id).to_owner_tag();
        let sgb_path = match resolve_object_sgb_path(housing, scope, obj.catalog_id) {
            ResolvedObjectSgb::Sgb(path) => path,
            ResolvedObjectSgb::EmploymentPermit(npc_list_id) => {
                builder.record_owner_world(owner, world);
                let variant = obj
                    .object_data
                    .npc_variant
                    .map(|v| (v.race_id, v.gender, v.enpc_base_id));
                if let Some(spec) = build_employment_npc_spec(
                    builder.assets,
                    &mut employment_npc_lists,
                    npc_list_id,
                    variant,
                    world,
                    !obj.hidden,
                    (owner.0, obj.id.0.get()),
                ) {
                    builder.characters.push(spec);
                }
                continue;
            }
            ResolvedObjectSgb::MissingAsset => {
                builder.record_missing_owner(
                    owner,
                    obj.hidden,
                    world,
                    PLACEHOLDER_LOCAL_MIN,
                    PLACEHOLDER_LOCAL_MAX,
                );
                continue;
            }
        };
        let mut hook = HousingItemHook::from_object_data(
            housing,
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
            builder.mark_vfx_disabled(owner);
        }
        builder.record_owner_world(owner, world);

        builder
            .instantiate_sgb(&sgb_path, root_ctx, None, &mut hook)
            .with_context(|| format!("loading placed object {} ({sgb_path})", obj.id.0.get()))?;
    }
    Ok(())
}

enum ResolvedObjectSgb {
    Sgb(String),
    EmploymentPermit(u32),
    MissingAsset,
}

fn resolve_object_sgb_path(
    housing: &HousingAssetTables,
    scope: ZoneScope,
    catalog_id: u16,
) -> ResolvedObjectSgb {
    if catalog_id == 0 {
        return ResolvedObjectSgb::MissingAsset;
    }
    match scope {
        ZoneScope::Interior => {
            let Some(entry) = housing.furniture.get(&catalog_id) else {
                return ResolvedObjectSgb::MissingAsset;
            };
            if let Some(npc_list_id) = entry.employment_npc_list_id() {
                ResolvedObjectSgb::EmploymentPermit(npc_list_id)
            } else {
                ResolvedObjectSgb::Sgb(entry.sgb_path())
            }
        }
        ZoneScope::Exterior => {
            let Some(entry) = housing.yard_objects.get(&catalog_id) else {
                return ResolvedObjectSgb::MissingAsset;
            };
            ResolvedObjectSgb::Sgb(yard_sgb_path(entry.model_key))
        }
    }
}

fn resolve_fixture_mount_sgb(
    assets: &GameAssets,
    housing: &HousingAssetTables,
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
        | FixtureSlot::GrandChandelier => housing.interior_chandelier_sgb(fixture_id),
        FixtureSlot::InteriorWindow => housing.interior_window_sgb(assets, fixture_id),
        FixtureSlot::InteriorDoor => {
            if mount.is_door_back {
                // Some valid doors reuse the shell's back face instead of shipping a back SGB.
                housing
                    .interior_door_back_sgb(assets, fixture_id)
                    .or_else(|| {
                        housing.interior_door_sgb(assets, fixture_id).and_then(|_| {
                            (!mount.default_sgb.is_empty()).then(|| mount.default_sgb.clone())
                        })
                    })
            } else {
                housing.interior_door_sgb(assets, fixture_id)
            }
        }
        FixtureSlot::Exterior(kind) => {
            housing.exterior_part_sgb(assets, fixture_id, kind, &mount.default_sgb)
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
