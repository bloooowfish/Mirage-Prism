use std::collections::HashMap;

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::owner_patch::{
    bg_change_batches_for_owner, move_owner_instances_to_batch, publish_owner_patch,
};
use super::{
    GPU_CACHE_SOFT_CAP_TEX_BYTES, SingleBatchSpec, create_prepared_batch, gc_gpu_cache_if_needed,
    refresh_stats,
};
use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::renderer::batches::compute_enable_dither;
use crate::renderer::character::PreparedLiveCharacterActor;
use crate::renderer::dynamic_scene::handles::{BatchKey, BatchMeta, recompute_batch_bounds};
use crate::renderer::types::PreparedBatch;
use crate::renderer::vfx::{PreparedVfxInstances, VfxLiveIo};
use crate::scene::{DrawItem, MdlQuickMeta, OwnerTag, SingleObjectScene};

#[derive(Default)]
pub(super) struct PreparedBatches {
    templates: HashMap<BatchKey, (PreparedBatch, BatchMeta)>,
}

impl PreparedBatches {
    fn prepare(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        key: &BatchKey,
        is_bg_change_slot: bool,
        default_mtrl_path: String,
    ) -> Result<bool> {
        if self.templates.contains_key(key) {
            return Ok(true);
        }
        let device = renderer.gpu.device.clone();
        let water_refl_bc = &renderer.ssr.water_refl_vs_bytecode;
        let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode();

        let (batch, texture_paths) = {
            let rt = renderer
                .scene_gpu
                .dynamic_scene
                .as_mut()
                .expect("dynamic_scene active");
            let Some(mat) = rt
                .gpu
                .get_or_load_material_variant(
                    &device,
                    assets,
                    &mut renderer.shaders,
                    &key.mtrl_path,
                    key.enable_dither,
                    key.movable,
                )?
                .cloned()
            else {
                return Ok(false);
            };
            let texture_paths = mat.texture_paths.clone();
            let mdl = rt.gpu.get_or_load_model(&device, assets, &key.mdl_path)?;
            let spec = SingleBatchSpec {
                device: &device,
                shaders: &mut renderer.shaders,
                mdl,
                mesh_idx: key.mesh_idx,
                mat,
                water_refl_vs_bc: water_refl_bc,
                water_caustics_vs_bc: water_caustics_bc,
            };
            (create_prepared_batch(spec, Vec::new())?, texture_paths)
        };

        let meta = BatchMeta {
            key: key.clone(),
            is_bg_change_slot,
            default_mtrl_path,
            texture_paths,
        };
        self.templates.insert(key.clone(), (batch, meta));
        Ok(true)
    }

    pub(super) fn install(&self, renderer: &mut Renderer, key: &BatchKey) -> (usize, bool) {
        if let Some(&idx) = renderer
            .scene_gpu
            .dynamic_scene
            .as_ref()
            .and_then(|rt| rt.index.batch_key_to_idx.get(key))
        {
            return (idx, false);
        }
        let (batch, meta) = self.templates[key].clone();
        let current_len = renderer.scene_gpu.batches.len();
        let (batch_idx, reused) = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .expect("dynamic_scene active")
            .index
            .alloc_batch_slot(meta, current_len);
        if reused && batch_idx < renderer.scene_gpu.batches.len() {
            renderer.scene_gpu.batches[batch_idx] = batch;
        } else {
            renderer.scene_gpu.batches.push(batch);
        }
        (batch_idx, true)
    }

    fn replace_material(&self, renderer: &mut Renderer, bi: usize, old: &BatchKey, new: &BatchKey) {
        let (mut batch, meta) = self.templates[new].clone();
        batch.instances = std::mem::take(&mut renderer.scene_gpu.batches[bi].instances);
        recompute_batch_bounds(&mut batch);
        renderer.scene_gpu.batches[bi] = batch;
        let rt = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .expect("dynamic scene during publication");
        rt.index.batch_key_to_idx.remove(old);
        rt.index.batch_key_to_idx.insert(new.clone(), bi);
        rt.index.batch_meta[bi] = Some(meta);
    }
}

pub(super) struct PreparedMesh {
    pub(super) item: usize,
    pub(super) key: BatchKey,
    pub(super) local_bounds: Option<(Vec3, Vec3)>,
}

fn resolved_item_material(
    item: &DrawItem,
    meta: Option<&MdlQuickMeta>,
    slot: usize,
) -> Option<(String, String, bool)> {
    let default_mtrl = meta
        .and_then(|m| m.material_paths.get(slot))
        .cloned()
        .unwrap_or_default();
    let is_bg_change = meta.is_some_and(|m| usize::from(m.bg_change_material_index) == slot);
    let resolved = item
        .material_overrides
        .get(&slot)
        .cloned()
        .unwrap_or_else(|| default_mtrl.clone());
    if resolved.is_empty() {
        return None;
    }
    Some((resolved, default_mtrl, is_bg_change))
}

fn prepare_meshes(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    draw_items: &[DrawItem],
    batches: &mut PreparedBatches,
) -> Result<Vec<PreparedMesh>> {
    let mut meshes = Vec::new();
    let device = renderer.gpu.device.clone();
    let scene_diag = renderer
        .scene_gpu
        .dynamic_scene
        .as_ref()
        .map_or(100.0, |rt| rt.index.scene_diag);

    for (item_index, item) in draw_items.iter().enumerate() {
        let mesh_metas: Vec<(usize, u16)> = {
            let rt = renderer
                .scene_gpu
                .dynamic_scene
                .as_mut()
                .expect("dynamic_scene active");
            let model = rt.gpu.get_or_load_model(&device, assets, &item.mdl_path)?;
            model
                .meshes
                .iter()
                .enumerate()
                .map(|(mi, m)| (mi, m.material_index))
                .collect()
        };
        let local_bounds = renderer
            .scene_gpu
            .dynamic_scene
            .as_ref()
            .and_then(|rt| rt.mdl_meta_cache.get(&item.mdl_path))
            .and_then(|m| {
                (m.bounds_min.is_finite()
                    && m.bounds_max.is_finite()
                    && (m.bounds_max - m.bounds_min).length_squared() >= 1e-4)
                    .then_some((m.bounds_min, m.bounds_max))
            });
        for (mi, mat_idx) in mesh_metas {
            let resolved = {
                let rt = renderer
                    .scene_gpu
                    .dynamic_scene
                    .as_ref()
                    .expect("dynamic_scene active");
                resolved_item_material(
                    item,
                    rt.mdl_meta_cache.get(&item.mdl_path),
                    usize::from(mat_idx),
                )
            };
            let Some((mtrl_path, default_mtrl_path, is_bg_change_slot)) = resolved else {
                continue;
            };
            let movable = !item.anim_chain.is_empty();
            let has_add_data = renderer
                .scene_gpu
                .dynamic_scene
                .as_ref()
                .is_some_and(|rt| rt.gpu.material_has_additional_data(assets, &mtrl_path));
            let enable_dither =
                compute_enable_dither(has_add_data, movable, item.clip_distance, scene_diag);
            let key = BatchKey {
                mtrl_path,
                mdl_path: item.mdl_path.clone(),
                mesh_idx: mi,
                enable_dither,
                movable,
            };
            if batches.prepare(renderer, assets, &key, is_bg_change_slot, default_mtrl_path)? {
                meshes.push(PreparedMesh {
                    item: item_index,
                    key,
                    local_bounds,
                });
            }
        }
    }
    Ok(meshes)
}

/// Inputs for preparing an atomic GPU replacement of one dynamic owner.
pub struct OwnerPatchPrepareSpec {
    pub owner: OwnerTag,
    pub world: Mat4,
    pub built: SingleObjectScene,
    pub hidden: bool,
    pub vfx_disabled: bool,
    pub alloc_synth_owner_id: bool,
}

/// Pre-uploaded GPU resources ready for infallible atomic publication of one owner.
pub struct PreparedOwnerPatch {
    pub(super) owner: OwnerTag,
    pub(super) world: Mat4,
    pub(super) hidden: bool,
    pub(super) vfx_disabled: bool,
    pub(super) alloc_synth_owner_id: bool,
    pub(super) built: SingleObjectScene,
    pub(super) meshes: Vec<PreparedMesh>,
    pub(super) gobos: Vec<Option<ID3D11ShaderResourceView>>,
    pub(super) vfx: Option<PreparedVfxInstances>,
    pub(super) character: Option<PreparedLiveCharacterActor>,
}

/// Pre-uploaded GPU material-swap plan for one owner's `bg_change_slot` meshes.
pub struct PreparedMaterialSwap {
    owner: OwnerTag,
    override_mtrl: Option<String>,
}

/// Two-phase atomic transaction that prepares all fallible GPU resources before committing
/// any mutations to the live `Renderer` scene state.
pub struct DynamicSceneTransaction {
    batches: PreparedBatches,
    next_seed: usize,
}

impl DynamicSceneTransaction {
    pub(in crate::dynamic_scene) fn new(renderer: &Renderer) -> Self {
        Self {
            batches: PreparedBatches::default(),
            next_seed: renderer.vfx.next_seed_index(),
        }
    }

    pub fn prepare_owner_patch(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        spec: OwnerPatchPrepareSpec,
    ) -> Result<PreparedOwnerPatch> {
        let OwnerPatchPrepareSpec {
            owner,
            world,
            built,
            hidden,
            vfx_disabled,
            alloc_synth_owner_id,
        } = spec;
        let meshes = prepare_meshes(renderer, assets, &built.draw_items, &mut self.batches)?;
        let (gobos, vfx) = {
            let rt = renderer
                .scene_gpu
                .dynamic_scene
                .as_mut()
                .expect("dynamic scene enabled");
            let device = &renderer.gpu.device;
            let gobos = built
                .point_lights
                .iter()
                .map(|l| {
                    l.texture_path
                        .as_deref()
                        .and_then(|p| rt.gpu.get_or_load_texture(device, assets, p).ok())
                })
                .collect();
            let vfx = if built.vfx_instances.is_empty() {
                None
            } else {
                let mut io = VfxLiveIo {
                    device,
                    assets,
                    gpu: &mut rt.gpu,
                };
                let vfx = renderer.vfx.prepare_instances(
                    &mut io,
                    &built.vfx_instances,
                    self.next_seed,
                )?;
                self.next_seed = vfx.next_seed_index();
                Some(vfx)
            };
            (gobos, vfx)
        };
        let character = if let Some(mut chara_spec) = built.character.clone() {
            chara_spec.world = world;
            chara_spec.visible = !hidden;
            let existing_handle = renderer
                .scene_gpu
                .dynamic_scene
                .as_ref()
                .and_then(|rt| rt.index.handles.get(&owner))
                .and_then(|h| h.character_handle);
            Some(renderer.prepare_character_actor(assets, existing_handle, &chara_spec)?)
        } else {
            None
        };
        Ok(PreparedOwnerPatch {
            owner,
            world,
            hidden,
            vfx_disabled,
            alloc_synth_owner_id,
            built,
            meshes,
            gobos,
            vfx,
            character,
        })
    }

    pub fn prepare_owner_material_swap(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        owner: OwnerTag,
        override_mtrl: Option<String>,
    ) -> Result<PreparedMaterialSwap> {
        for (_, base, default) in bg_change_batches_for_owner(renderer, owner) {
            let mtrl = override_mtrl.as_ref().unwrap_or(&default);
            if mtrl.is_empty() {
                continue;
            }
            let key = BatchKey {
                mtrl_path: mtrl.clone(),
                ..base
            };
            anyhow::ensure!(
                self.batches
                    .prepare(renderer, assets, &key, true, default)?,
                "Unavailable material {}",
                key.mtrl_path
            );
        }
        Ok(PreparedMaterialSwap {
            owner,
            override_mtrl,
        })
    }

    pub fn publish_owner_patch(&self, renderer: &mut Renderer, patch: PreparedOwnerPatch) {
        publish_owner_patch(renderer, &self.batches, patch);
    }

    pub fn publish_owner_material_swap(&self, renderer: &mut Renderer, swap: PreparedMaterialSwap) {
        let PreparedMaterialSwap {
            owner,
            override_mtrl,
        } = swap;
        let candidate_batches = bg_change_batches_for_owner(renderer, owner);
        let mut changed = false;
        for (bi, old_key, default_mtrl) in candidate_batches {
            let target_mtrl = override_mtrl
                .clone()
                .unwrap_or_else(|| default_mtrl.clone());
            if target_mtrl.is_empty() || target_mtrl == old_key.mtrl_path {
                continue;
            }
            let new_key = BatchKey {
                mtrl_path: target_mtrl,
                ..old_key.clone()
            };
            let exclusive = renderer.scene_gpu.batches[bi]
                .instances
                .iter()
                .all(|inst| inst.owner == owner);
            let key_taken = renderer
                .scene_gpu
                .dynamic_scene
                .as_ref()
                .is_some_and(|rt| rt.index.batch_key_to_idx.contains_key(&new_key));

            if exclusive && !key_taken {
                self.batches
                    .replace_material(renderer, bi, &old_key, &new_key);
            } else {
                let (dst, _) = self.batches.install(renderer, &new_key);
                move_owner_instances_to_batch(renderer, owner, bi, dst);
            }
            changed = true;
        }
        if changed {
            renderer.scratch.invalidate_buckets();
            renderer.scene_gpu.hiz.invalidate();
            renderer.post.reset_history();
            renderer.gtao.reset_history();
        }
    }

    pub fn finish_commit(self, renderer: &mut Renderer, assets: &mut GameAssets) {
        drop(self);
        if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
            rt.gpu.clear_prefetch_cache();
        }
        assets.trim_raw_cache(64);
        assets.cap_reader_pool(8);
        gc_gpu_cache_if_needed(renderer, GPU_CACHE_SOFT_CAP_TEX_BYTES);
        refresh_stats(renderer);
    }
}
