//! Grouping of scene draw items into `(material, model, mesh)` batches.
//!
//! An outdoor scene has tens of thousands of draw items over a few hundred models. Keying a
//! `BTreeMap` by owned path strings cloned and compared two long strings per mesh of every
//! item. [`KeyGrouper`] instead interns the borrowed paths to integer IDs, groups by a hash of
//! those, and sorts the few thousand finished groups by their path keys once. The resulting
//! group order and the instance order inside each group are the same as the `BTreeMap` gave.

use std::collections::HashMap;

use anyhow::Result;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::super::culling::transform_aabb;
use super::super::types::BatchInstance;
use crate::assets::GameAssets;
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::profiler::{BatchLoadBreakdown, StageClock};
use crate::scene::{DrawItem, Scene};

/// Owned `(mtrl path, mdl path, mesh index)` batch key.
pub(super) type RawBatchKey = (String, String, usize);

/// Draw items grouped by batch key, in key order.
pub(super) struct GroupedSceneItems {
    pub(super) grouped: Vec<(RawBatchKey, Vec<BatchInstance>)>,
    /// Default stain of every grouped instance; filled only when metadata is collected.
    pub(super) default_stains: HashMap<RawBatchKey, Vec<[f32; 3]>>,
}

/// Groups payloads `G` by `(mtrl path, mdl path, mesh index)` borrowed from the scene.
pub(crate) struct KeyGrouper<'s, G> {
    mtrl_ids: HashMap<&'s str, u32>,
    mdl_ids: HashMap<&'s str, u32>,
    slots: HashMap<(u32, u32, usize), usize>,
    groups: Vec<((&'s str, &'s str, usize), G)>,
}

impl<G> Default for KeyGrouper<'_, G> {
    fn default() -> Self {
        Self {
            mtrl_ids: HashMap::new(),
            mdl_ids: HashMap::new(),
            slots: HashMap::new(),
            groups: Vec::new(),
        }
    }
}

fn intern<'s>(ids: &mut HashMap<&'s str, u32>, path: &'s str) -> u32 {
    let next = ids.len() as u32;
    *ids.entry(path).or_insert(next)
}

impl<'s, G: Default> KeyGrouper<'s, G> {
    /// The group of `(mtrl, mdl, mesh)`, created empty on first use.
    pub(crate) fn group_mut(&mut self, mtrl: &'s str, mdl: &'s str, mesh: usize) -> &mut G {
        let key = (
            intern(&mut self.mtrl_ids, mtrl),
            intern(&mut self.mdl_ids, mdl),
            mesh,
        );
        let next = self.groups.len();
        let slot = *self.slots.entry(key).or_insert(next);
        if slot == next {
            self.groups.push(((mtrl, mdl, mesh), G::default()));
        }
        &mut self.groups[slot].1
    }

    /// Groups in `(mtrl, mdl, mesh)` order with owned keys.
    pub(crate) fn finish(mut self) -> Vec<(RawBatchKey, G)> {
        self.groups.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        self.groups
            .into_iter()
            .map(|((mtrl, mdl, mesh), group)| ((mtrl.to_owned(), mdl.to_owned(), mesh), group))
            .collect()
    }
}

/// Instances of one batch key and, when metadata is collected, their default stains.
#[derive(Default)]
struct GroupPayload {
    instances: Vec<BatchInstance>,
    default_stains: Vec<[f32; 3]>,
}

/// Per-model facts shared by every draw item of that model.
struct ModelGroupInfo<'s> {
    /// `(mesh index, material slot)` of every mesh.
    meshes: Vec<(usize, usize)>,
    local_bounds: Option<(Vec3, Vec3)>,
    /// Material paths from the model's quick metadata (empty without metadata).
    material_paths: &'s [String],
}

/// Material path of `slot` for `item`: its override, else the model's own material.
fn material_path<'s>(
    item: &'s DrawItem,
    info: &ModelGroupInfo<'s>,
    slot: usize,
) -> Option<&'s str> {
    if !item.material_overrides.is_empty()
        && let Some(path) = item.material_overrides.get(&slot)
    {
        return Some(path);
    }
    info.material_paths.get(slot).map(String::as_str)
}

fn model_group_info<'s>(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    gpu: &mut GpuCache,
    scene: &'s Scene,
    mdl_path: &str,
) -> Result<ModelGroupInfo<'s>> {
    let model = gpu.get_or_load_model(device, assets, mdl_path)?;
    let meshes = model
        .meshes
        .iter()
        .enumerate()
        .map(|(mi, m)| (mi, usize::from(m.material_index)))
        .collect();
    let meta = scene.mdl_meta(mdl_path);
    let local_bounds = meta
        .filter(|m| {
            m.bounds_min.is_finite()
                && m.bounds_max.is_finite()
                && (m.bounds_max - m.bounds_min).length_squared() >= 1e-4
        })
        .map(|m| (m.bounds_min, m.bounds_max));
    Ok(ModelGroupInfo {
        meshes,
        local_bounds,
        material_paths: meta.map_or(&[], |m| m.material_paths.as_slice()),
    })
}

fn batch_instance(
    item: &DrawItem,
    local_bounds: Option<(Vec3, Vec3)>,
    bounds: (Vec3, Vec3, bool),
) -> BatchInstance {
    let (aabb_min, aabb_max, always_visible) = bounds;
    BatchInstance {
        world: item.world,
        prev_world: item.world,
        root_world: item.root_world,
        stain_linear: item.stain_linear,
        is_furniture: item.is_furniture,
        receives_room_brightness: item.receives_room_brightness,
        owner_furniture_id: item.owner_furniture_id,
        owner: item.owner,
        is_chandelier: item.is_chandelier,
        cast_dir_shadow: item.cast_dir_shadow,
        cast_omni_shadow: item.cast_omni_shadow,
        clip_distance: item.clip_distance,
        emissive_enabled: item.emissive_enabled,
        base_emissive_enabled: item.emissive_enabled,
        object_behavior: item.object_behavior.clone(),
        shaft_light: item.shaft_light,
        obset_emissive_weight: 1.0,
        emissive_override: item.emissive_override,
        base_visible: item.base_visible,
        editor_hidden: item.editor_hidden,
        shadow_dynamic: false,
        visible: item.visible && !item.editor_hidden,
        local_bounds,
        aabb_min,
        aabb_max,
        always_visible,
        is_animated: !item.anim_chain.is_empty(),
        anim_list_slot: None,
        anim_seed: item.anim_seed,
        anim_chain: item.anim_chain.clone(),
    }
}

/// Loads the scene's models and groups its draw items into batch keys.
pub(super) fn group_scene_draw_items(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    gpu: &mut GpuCache,
    scene: &Scene,
    collect_meta: bool,
    timings: &mut BatchLoadBreakdown,
) -> Result<GroupedSceneItems> {
    let mut clock = StageClock::start();
    gpu.prefetch_scene_models(device, assets, &scene.prefetch_manifest.mdls)?;
    timings.models_ms += clock.lap();
    assets.clear_mdl_staging();
    for (path, raw) in &scene.procedural_models {
        gpu.insert_procedural_model(device, path, raw)?;
    }
    let mut models: HashMap<&str, ModelGroupInfo<'_>> = HashMap::new();
    let mut grouper = KeyGrouper::<GroupPayload>::default();
    for item in &scene.draw_items {
        let mdl_path = item.mdl_path.as_str();
        if !models.contains_key(mdl_path) {
            let info = model_group_info(device, assets, gpu, scene, mdl_path)?;
            models.insert(mdl_path, info);
        }
        let info = &models[mdl_path];
        let bounds = if let Some((lmin, lmax)) = info.local_bounds {
            let (bmin, bmax) = transform_aabb(lmin, lmax, item.world, 0.15);
            (bmin, bmax, !bmin.is_finite() || !bmax.is_finite())
        } else {
            (Vec3::splat(-10000.0), Vec3::splat(10000.0), true)
        };
        for &(mi, slot) in &info.meshes {
            let Some(mtrl_path) = material_path(item, info, slot) else {
                continue;
            };
            if mtrl_path.is_empty() {
                continue;
            }
            let group = grouper.group_mut(mtrl_path, mdl_path, mi);
            group
                .instances
                .push(batch_instance(item, info.local_bounds, bounds));
            if collect_meta {
                group.default_stains.push(item.default_stain_linear);
            }
        }
    }
    let mut grouped = Vec::new();
    let mut default_stains = HashMap::new();
    for (key, group) in grouper.finish() {
        if collect_meta {
            default_stains.insert(key.clone(), group.default_stains);
        }
        grouped.push((key, group.instances));
    }
    timings.group_ms += clock.lap();
    Ok(GroupedSceneItems {
        grouped,
        default_stains,
    })
}
