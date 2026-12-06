//! Grouping of scene draw items into `(material, model, mesh)` batches.
//!
//! An outdoor scene has tens of thousands of draw items over a few hundred models. Keying a
//! `BTreeMap` by owned path strings cloned and compared two long strings per mesh of every
//! item. [`KeyGrouper`] instead interns the borrowed paths to integer IDs, groups by a hash of
//! those, and sorts the few thousand finished groups by their path keys once. The resulting
//! group order and the instance order inside each group are the same as the `BTreeMap` gave.
//! The instances themselves are built per group afterwards ([`super::group_fill`]).

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use anyhow::Result;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::super::culling::transform_aabb;
use super::super::types::BatchInstance;
use super::group_fill::{build_groups, group_members};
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
    /// Index of the group of `(mtrl, mdl, mesh)` for [`Self::group_at_mut`], creating it empty
    /// on first use. Indices stay valid until [`Self::finish`].
    pub(crate) fn slot(&mut self, mtrl: &'s str, mdl: &'s str, mesh: usize) -> usize {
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
        slot
    }

    /// The group at an index returned by [`Self::slot`].
    pub(crate) fn group_at_mut(&mut self, slot: usize) -> &mut G {
        &mut self.groups[slot].1
    }

    /// Number of groups created so far; [`Self::slot`] indices are below it.
    pub(crate) fn group_count(&self) -> usize {
        self.groups.len()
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
    /// Group of each mesh (parallel to `meshes`) for items without an override for its slot,
    /// filled on first use so the paths are hashed once per model rather than once per item.
    default_groups: Vec<Option<usize>>,
    local_bounds: Option<(Vec3, Vec3)>,
    /// Material paths from the model's quick metadata (empty without metadata).
    material_paths: &'s [String],
}

fn model_group_info<'s>(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    gpu: &mut GpuCache,
    scene: &'s Scene,
    mdl_path: &str,
) -> Result<ModelGroupInfo<'s>> {
    let model = gpu.get_or_load_model(device, assets, mdl_path)?;
    let meshes: Vec<(usize, usize)> = model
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
        default_groups: vec![None; meshes.len()],
        meshes,
        local_bounds,
        material_paths: meta.map_or(&[], |m| m.material_paths.as_slice()),
    })
}

/// World bounds of `item` and whether it must always be drawn (no usable model bounds).
fn item_world_bounds(local_bounds: Option<(Vec3, Vec3)>, item: &DrawItem) -> (Vec3, Vec3, bool) {
    if let Some((lmin, lmax)) = local_bounds {
        let (bmin, bmax) = transform_aabb(lmin, lmax, item.world, 0.15);
        (bmin, bmax, !bmin.is_finite() || !bmax.is_finite())
    } else {
        (Vec3::splat(-10000.0), Vec3::splat(10000.0), true)
    }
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
    let mut model_index: HashMap<&str, usize> = HashMap::new();
    let mut infos: Vec<ModelGroupInfo<'_>> = Vec::new();
    let mut item_models: Vec<u32> = Vec::with_capacity(scene.draw_items.len());
    let mut assignments: Vec<(u32, u32)> = Vec::with_capacity(scene.draw_items.len() * 2);
    let mut grouper = KeyGrouper::<GroupPayload>::default();
    for (item_idx, item) in scene.draw_items.iter().enumerate() {
        let mdl_path = item.mdl_path.as_str();
        let model = match model_index.entry(mdl_path) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                infos.push(model_group_info(device, assets, gpu, scene, mdl_path)?);
                *e.insert(infos.len() - 1)
            }
        };
        item_models.push(model as u32);
        let info = &mut infos[model];
        for (k, &(mi, slot)) in info.meshes.iter().enumerate() {
            let override_path = if item.material_overrides.is_empty() {
                None
            } else {
                item.material_overrides.get(&slot)
            };
            let group_slot = if let Some(path) = override_path {
                if path.is_empty() {
                    continue;
                }
                grouper.slot(path, mdl_path, mi)
            } else if let Some(cached) = info.default_groups[k] {
                cached
            } else {
                let Some(path) = info.material_paths.get(slot).filter(|p| !p.is_empty()) else {
                    continue;
                };
                let created = grouper.slot(path, mdl_path, mi);
                info.default_groups[k] = Some(created);
                created
            };
            assignments.push((group_slot as u32, item_idx as u32));
        }
    }
    let members = group_members(&assignments, grouper.group_count());
    let payloads = build_groups(&members, |g| {
        let items = &members.items[members.ranges[g].clone()];
        let instances = items
            .iter()
            .map(|&i| {
                let item = &scene.draw_items[i as usize];
                let local_bounds = infos[item_models[i as usize] as usize].local_bounds;
                batch_instance(item, local_bounds, item_world_bounds(local_bounds, item))
            })
            .collect();
        let default_stains = if collect_meta {
            items
                .iter()
                .map(|&i| scene.draw_items[i as usize].default_stain_linear)
                .collect()
        } else {
            Vec::new()
        };
        GroupPayload {
            instances,
            default_stains,
        }
    });
    for (slot, payload) in payloads.into_iter().enumerate() {
        *grouper.group_at_mut(slot) = payload;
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
