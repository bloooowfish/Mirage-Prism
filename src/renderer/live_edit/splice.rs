use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::editor::delta::ObjectBuildSpec;
use crate::renderer::Renderer;
use crate::renderer::batches::{build_prepared_subpass, compute_enable_dither};
use crate::renderer::character::PreparedLiveCharacterActor;
use crate::renderer::culling::transform_aabb;
use crate::renderer::d3d_helpers::{dxbc_ps_output_count, dxbc_ps_uses_discard};
use crate::renderer::gpu_cache::{CbRole, GpuMaterial, GpuModel};
use crate::renderer::live_edit::handles::{
    BatchKey, BatchMeta, InstanceRef, LightRef, ObjectGpuHandle, recompute_batch_bounds,
    recompute_handle_aabb, safe_inverse,
};
use crate::renderer::omni_shadow::local_shadow_two_sided;
use crate::renderer::scene_gpu::compute_light_flicker_amp;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::{BatchInstance, PreparedBatch};
use crate::renderer::vfx::{PreparedVfxInstances, VfxLiveIo};
use crate::scene::ids::SceneOwner;
use crate::scene::{DrawItem, MdlQuickMeta, Scene, SceneLight, SingleObjectScene, VfxInstance};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};

/// Soft VRAM texture cache cap (256 MiB) for path-based LRU GC during live editing.
pub(super) const GPU_CACHE_SOFT_CAP_TEX_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct SingleBatchSpec<'a> {
    pub(super) device: &'a ID3D11Device,
    pub(super) shaders: &'a mut ShaderCache,
    pub(super) mdl: &'a GpuModel,
    pub(super) mesh_idx: usize,
    pub(super) mat: GpuMaterial,
    pub(super) enable_dither: bool,
    pub(super) water_refl_vs_bc: &'a [u8],
    pub(super) water_caustics_vs_bc: &'a [u8],
}

pub(super) fn create_prepared_batch(
    spec: SingleBatchSpec<'_>,
    instances: Vec<BatchInstance>,
) -> Result<PreparedBatch> {
    let SingleBatchSpec {
        device,
        shaders,
        mdl,
        mesh_idx,
        mat,
        enable_dither,
        water_refl_vs_bc,
        water_caustics_vs_bc,
    } = spec;
    let mesh = &mdl.meshes[mesh_idx];
    #[cfg(test)]
    super::test_failures::check(super::test_failures::FailurePoint::BatchLayout)?;
    let layout =
        shaders.get_or_create_input_layout(device, &mat.shpk_path, mat.vs_index, &mesh.elements)?;
    let shadow_layout = shaders.get_or_create_shadow_input_layout(device, &mesh.elements)?;
    let (ps_rt_count, uses_discard) = shaders
        .get_shpk(&mat.shpk_path)
        .and_then(|pkg| pkg.pixel_shaders.bytecode(mat.ps_index as usize))
        .map_or((0, true), |bc| {
            (dxbc_ps_output_count(bc), dxbc_ps_uses_discard(bc))
        });
    let shadow_cutout_layout = if uses_discard && mat.cutout_srv.is_some() {
        shaders.get_or_create_shadow_cutout_input_layout(device, &mesh.elements)?
    } else {
        None
    };
    let water_g_semi = mat
        .water_g_semi
        .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
        .transpose()?;
    let water_light_semi = mat
        .water_light_semi
        .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
        .transpose()?;
    let water_rlr = mat
        .water_rlr
        .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
        .transpose()?;
    let water_refl_layout = if mat.is_water {
        shaders.get_or_create_water_refl_input_layout(device, water_refl_vs_bc, &mesh.elements)?
    } else {
        None
    };
    let water_caustics_layout = if mat.is_water {
        shaders.get_or_create_water_caustics_input_layout(
            device,
            water_caustics_vs_bc,
            &mesh.elements,
        )?
    } else {
        None
    };
    let uses_prev_instancing = mat
        .vs_cbs
        .iter()
        .any(|&(_, role)| role == CbRole::PrevInstancing);
    let mut batch = PreparedBatch {
        vb: mdl.vb.clone(),
        ib: mdl.ib.clone(),
        layout,
        shadow_layout,
        shadow_cutout_layout,
        cutout_srv: mat.cutout_srv,
        cutout_sampler: mat.cutout_sampler,
        mesh_start_index: mesh.start_index,
        mesh_index_count: mesh.index_count,
        vb_offsets: mesh.vertex_buffer_offsets,
        vb_strides: mesh.vertex_buffer_strides.map(u32::from),
        material_cb: mat.material_cb,
        vs: mat.vs,
        ps: mat.ps,
        two_sided: mat.two_sided,
        local_shadow_two_sided: local_shadow_two_sided(
            mesh.category,
            mat.two_sided,
            mat.shadow_material_selector,
        ),
        uses_discard,
        is_transparent: mat.is_transparent,
        is_water: mat.is_water,
        is_lightshaft: mat.is_lightshaft,
        directional_shaft: mat.is_lightshaft && mat.vs_index == 1,
        is_decal: mat.is_decal,
        uses_prev_instancing,
        has_dither_clip: enable_dither && uses_discard,
        caustics_refract_rgb: mat.caustics_refract_rgb,
        decal_param: mat.decal_param,
        decal_mat0: mat.decal_mat0,
        decal_mat1: mat.decal_mat1,
        vs_sys_srvs: mat.vs_sys_srvs,
        sys_tex_slots: mat.sys_tex_slots,
        sys_sampler_slots: mat.sys_sampler_slots,
        ps_rt_count,
        ps_srvs: mat.ps_srvs,
        max_srv_slot: mat.max_srv_slot,
        ps_samplers: mat.ps_samplers,
        max_sampler_slot: mat.max_sampler_slot,
        vs_cbs: mat.vs_cbs,
        ps_cbs: mat.ps_cbs,
        water_g_semi,
        water_light_semi,
        water_rlr,
        water_refl_layout,
        water_caustics_layout,
        batch_aabb_min: Vec3::ZERO,
        batch_aabb_max: Vec3::ZERO,
        any_always_visible: false,
        instances,
    };
    recompute_batch_bounds(&mut batch);
    Ok(batch)
}

pub(super) fn refresh_stats(renderer: &mut Renderer) {
    let draw_calls: usize = renderer
        .scene_gpu
        .batches
        .iter()
        .map(|b| b.instances.len().div_ceil(33))
        .sum();
    let triangles: usize = renderer
        .scene_gpu
        .batches
        .iter()
        .map(|b| (b.mesh_index_count as usize / 3) * b.instances.len())
        .sum();
    let (vs_count, ps_count) = renderer.shaders.shader_stage_counts();
    renderer.stats.draw_calls = draw_calls;
    renderer.stats.triangles = triangles;
    renderer.stats.shpk_count = renderer.shaders.shpk_count();
    renderer.stats.vs_count = vs_count;
    renderer.stats.ps_count = ps_count;
    if let Some(rt) = renderer.scene_gpu.live_edit.as_ref() {
        renderer.stats.unique_mdls = rt.gpu.models.len();
        renderer.stats.unique_mtrls = rt.gpu.materials.len();
        renderer.stats.unique_texs = rt.gpu.textures.len();
        renderer.stats.total_tex_bytes = rt.gpu.total_tex_bytes;
        renderer.stats.skipped_materials = rt.gpu.skipped_materials.len();
    }
}

pub(super) fn gc_gpu_cache_if_needed(renderer: &mut Renderer, max_tex_bytes: usize) {
    let Some(rt) = renderer.scene_gpu.live_edit.as_ref() else {
        return;
    };
    if rt.gpu.total_tex_bytes <= max_tex_bytes {
        return;
    }

    let mut active_mdls: HashSet<String> = HashSet::new();
    let mut active_mtrls: HashSet<(String, bool, bool)> = HashSet::new();
    let mut active_texs: HashSet<String> = HashSet::new();

    for (bi, batch) in renderer.scene_gpu.batches.iter().enumerate() {
        if batch.instances.is_empty() {
            continue;
        }
        if let Some(Some(meta)) = rt.index.batch_meta.get(bi) {
            active_mdls.insert(meta.key.mdl_path.clone());
            active_mtrls.insert((
                meta.key.mtrl_path.clone(),
                meta.key.enable_dither,
                meta.key.movable,
            ));
            for tex in &meta.texture_paths {
                active_texs.insert(tex.clone());
            }
        }
    }
    for (li, light) in renderer.scene_gpu.scene_lights.iter().enumerate() {
        if renderer
            .scene_gpu
            .light_alive
            .get(li)
            .copied()
            .unwrap_or(true)
            && let Some(path) = &light.texture_path
        {
            active_texs.insert(path.clone());
        }
    }
    renderer.vfx.collect_active_texture_paths(&mut active_texs);
    if let Some(chara) = renderer.scene_gpu.characters.as_ref() {
        chara.collect_pinned_asset_paths(&mut active_mdls, &mut active_mtrls, &mut active_texs);
    }

    let mdl_refs: HashSet<&str> = active_mdls.iter().map(String::as_str).collect();
    let mtrl_refs: HashSet<(&str, bool, bool)> = active_mtrls
        .iter()
        .map(|(p, d, m)| (p.as_str(), *d, *m))
        .collect();
    let tex_refs: HashSet<&str> = active_texs.iter().map(String::as_str).collect();

    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        rt.gpu
            .gc_unreferenced(&mdl_refs, &mtrl_refs, &tex_refs, max_tex_bytes);
    }
}

pub(super) fn remove_owner(renderer: &mut Renderer, owner: SceneOwner) -> bool {
    remove_owner_inner(renderer, owner, false)
}

fn remove_owner_inner(
    renderer: &mut Renderer,
    owner: SceneOwner,
    keep_character_actor: bool,
) -> bool {
    let Some(mut handle) = renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .and_then(|rt| rt.index.handles.remove(&owner))
    else {
        return false;
    };

    if !keep_character_actor && let Some(ch) = handle.character_handle {
        renderer.remove_character(ch);
    }

    if !handle.editor_hidden && handle.has_valid_bounds() {
        renderer
            .scene_gpu
            .shadow_changes
            .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
    }

    // Remove highest `inst_idx` per batch first so `swap_remove` never moves an unremoved
    // instance belonging to this same owner.
    handle
        .instances
        .sort_unstable_by_key(|iref| (iref.batch_idx, Reverse(iref.inst_idx)));

    let mut buckets_dirty = false;
    {
        let scene_gpu = &mut renderer.scene_gpu;
        if let Some(rt) = scene_gpu.live_edit.as_mut() {
            for iref in &handle.instances {
                let was_non_empty = scene_gpu
                    .batches
                    .get(iref.batch_idx)
                    .is_some_and(|b| !b.instances.is_empty());
                let _ = rt.index.swap_remove_instance(
                    iref.batch_idx,
                    iref.inst_idx,
                    &mut scene_gpu.batches,
                    &mut scene_gpu.animated_batch_instances,
                    &mut scene_gpu.animated_batches,
                );
                if was_non_empty
                    && scene_gpu
                        .batches
                        .get(iref.batch_idx)
                        .is_some_and(|b| b.instances.is_empty())
                {
                    buckets_dirty = true;
                }
            }
        }
    }

    for lref in &handle.lights {
        let li = lref.light_idx;
        if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
            rt.index
                .tombstone_light_slot(li, &mut renderer.scene_gpu.light_alive);
        }
        if let Some(light) = renderer.scene_gpu.scene_lights.get_mut(li) {
            light.visible = false;
            light.editor_hidden = true;
            light.bg_shadow_enabled = false;
            light.anim_chain.clear();
        }
        if let Some(gobo) = renderer.scene_gpu.light_gobo_srvs.get_mut(li) {
            *gobo = None;
        }
        if let Some(amp) = renderer.scene_gpu.light_flicker_amp.get_mut(li) {
            *amp = 0.0;
        }
        renderer.scene_gpu.animated_lights.retain(|&idx| idx != li);
        renderer.omni_shadows.evict_light(li);
        renderer.scene_gpu.shadow_changes.lights.push(li);
        renderer.omni_shadows.light_cache.mark_dirty(li);
    }

    if handle.has_vfx {
        renderer.vfx.remove_owner(owner);
    }
    if buckets_dirty {
        renderer.scratch.invalidate_buckets();
    }
    renderer.scene_gpu.last_sgb_anim_eval = None;
    renderer.scene_gpu.hiz.invalidate();
    renderer.scene_gpu.anim_motion_epoch = renderer.scene_gpu.anim_motion_epoch.wrapping_add(1);
    renderer.post.reset_history();
    renderer.gtao.reset_history();
    refresh_stats(renderer);
    true
}

#[derive(Clone, Copy)]
struct SpliceOwnerCtx {
    owner: SceneOwner,
    inv_owner: Mat4,
    hidden: bool,
    owner_furn_id: Option<u32>,
}

fn splice_lights(
    renderer: &mut Renderer,
    gobos: Vec<Option<ID3D11ShaderResourceView>>,
    ctx: SpliceOwnerCtx,
    lights: Vec<SceneLight>,
    vfx_instances: &[VfxInstance],
) -> (Vec<usize>, Vec<LightRef>) {
    let mut light_remap = Vec::with_capacity(lights.len());
    let mut light_refs = Vec::with_capacity(lights.len());

    for (mut light, gobo_srv) in lights.into_iter().zip(gobos) {
        light.owner = ctx.owner;
        if light.owner_furniture_id.is_none() {
            light.owner_furniture_id = ctx.owner_furn_id;
        }
        if ctx.hidden {
            light.editor_hidden = true;
            light.visible = false;
        }
        let local_in_owner = ctx.inv_owner * light.world;
        let local_root_in_owner = ctx.inv_owner * light.root_world;
        let flicker = compute_light_flicker_amp(&light, vfx_instances);
        let is_anim = !light.anim_chain.is_empty();

        let scene_gpu = &mut renderer.scene_gpu;
        let rt = scene_gpu
            .live_edit
            .as_mut()
            .expect("live edit during publication");
        let (li, reused) = rt.index.alloc_light_slot(&mut scene_gpu.light_alive);

        if reused && li < renderer.scene_gpu.scene_lights.len() {
            renderer.scene_gpu.scene_lights[li] = light;
            renderer.scene_gpu.light_gobo_srvs[li] = gobo_srv;
            renderer.scene_gpu.light_flicker_amp[li] = flicker;
        } else {
            renderer.scene_gpu.scene_lights.push(light);
            renderer.scene_gpu.light_gobo_srvs.push(gobo_srv);
            renderer.scene_gpu.light_flicker_amp.push(flicker);
        }
        if is_anim && !renderer.scene_gpu.animated_lights.contains(&li) {
            renderer.scene_gpu.animated_lights.push(li);
        }
        renderer.scene_gpu.shadow_changes.lights.push(li);
        renderer.omni_shadows.light_cache.mark_dirty(li);
        light_remap.push(li);
        light_refs.push(LightRef {
            light_idx: li,
            local_in_owner,
            local_root_in_owner,
        });
    }
    (light_remap, light_refs)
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

fn make_batch_instance(
    item: &DrawItem,
    owner: SceneOwner,
    owner_furn_id: Option<u32>,
    hidden: bool,
    shaft_light: Option<usize>,
    local_bounds: Option<(Vec3, Vec3)>,
) -> BatchInstance {
    let (aabb_min, aabb_max, always_visible) = if let Some((lmin, lmax)) = local_bounds {
        let (bmin, bmax) = transform_aabb(lmin, lmax, item.world, 0.15);
        (bmin, bmax, !bmin.is_finite() || !bmax.is_finite())
    } else {
        (Vec3::splat(-10000.0), Vec3::splat(10000.0), true)
    };
    BatchInstance {
        world: item.world,
        prev_world: item.world,
        root_world: item.root_world,
        stain_linear: item.stain_linear,
        is_furniture: item.is_furniture,
        receives_room_brightness: item.receives_room_brightness,
        owner_furniture_id: item.owner_furniture_id.or(owner_furn_id),
        owner,
        is_chandelier: item.is_chandelier,
        cast_dir_shadow: item.cast_dir_shadow,
        cast_omni_shadow: item.cast_omni_shadow,
        clip_distance: item.clip_distance,
        emissive_enabled: item.emissive_enabled,
        base_emissive_enabled: item.emissive_enabled,
        object_behavior: item.object_behavior.clone(),
        shaft_light,
        obset_emissive_weight: 1.0,
        emissive_override: item.emissive_override,
        base_visible: item.base_visible,
        editor_hidden: hidden,
        shadow_dynamic: false,
        visible: item.visible && !hidden,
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

#[derive(Default)]
pub(super) struct PreparedBatches {
    // Each template has zero instances. Keys, rather than slots, survive preceding edits in the same transaction.
    templates: HashMap<BatchKey, (PreparedBatch, BatchMeta)>,
}

impl PreparedBatches {
    pub(super) fn prepare(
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
                .live_edit
                .as_mut()
                .expect("live_edit active");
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
                enable_dither: key.enable_dither,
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
            .live_edit
            .as_ref()
            .and_then(|rt| rt.index.batch_key_to_idx.get(key))
        {
            return (idx, false);
        }
        let (batch, meta) = self.templates[key].clone();
        let current_len = renderer.scene_gpu.batches.len();
        let (batch_idx, reused) = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit active")
            .index
            .alloc_batch_slot(meta, current_len);
        if reused && batch_idx < renderer.scene_gpu.batches.len() {
            renderer.scene_gpu.batches[batch_idx] = batch;
        } else {
            renderer.scene_gpu.batches.push(batch);
        }
        (batch_idx, true)
    }

    pub(super) fn replace_material(
        &self,
        renderer: &mut Renderer,
        bi: usize,
        old: &BatchKey,
        new: &BatchKey,
    ) {
        let (mut batch, meta) = self.templates[new].clone();
        batch.instances = std::mem::take(&mut renderer.scene_gpu.batches[bi].instances);
        recompute_batch_bounds(&mut batch);
        renderer.scene_gpu.batches[bi] = batch;
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live edit during publication");
        rt.index.batch_key_to_idx.remove(old);
        rt.index.batch_key_to_idx.insert(new.clone(), bi);
        rt.index.batch_meta[bi] = Some(meta);
    }
}

struct PreparedMesh {
    item: usize,
    key: BatchKey,
    local_bounds: Option<(Vec3, Vec3)>,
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
        .live_edit
        .as_ref()
        .map_or(100.0, |rt| rt.index.scene_diag);

    for (item_index, item) in draw_items.iter().enumerate() {
        let mesh_metas: Vec<(usize, u16)> = {
            let rt = renderer
                .scene_gpu
                .live_edit
                .as_mut()
                .expect("live_edit active");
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
            .live_edit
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
                    .live_edit
                    .as_ref()
                    .expect("live_edit active");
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
                .live_edit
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

fn publish_meshes(
    renderer: &mut Renderer,
    batches: &PreparedBatches,
    ctx: SpliceOwnerCtx,
    draw_items: &[DrawItem],
    meshes: Vec<PreparedMesh>,
    light_remap: &[usize],
    instances_out: &mut Vec<InstanceRef>,
) -> bool {
    let mut buckets_dirty = false;
    for mesh in meshes {
        let item = &draw_items[mesh.item];
        let local_bounds = mesh.local_bounds;
        let shaft_light = item
            .shaft_light
            .and_then(|index| light_remap.get(index).copied());
        let (batch_idx, created) = batches.install(renderer, &mesh.key);
        buckets_dirty |= created;
        let mut inst = make_batch_instance(
            item,
            ctx.owner,
            ctx.owner_furn_id,
            ctx.hidden,
            shaft_light,
            local_bounds,
        );
        let batch = &mut renderer.scene_gpu.batches[batch_idx];
        if batch.is_lightshaft {
            inst.aabb_min -= Vec3::splat(4.5);
            inst.aabb_max += Vec3::splat(4.5);
        }
        let needs_anim = !inst.anim_chain.is_empty() || inst.object_behavior.is_some();
        let inst_idx = batch.instances.len();
        if needs_anim {
            let anim_slot = renderer.scene_gpu.animated_batch_instances.len();
            renderer
                .scene_gpu
                .animated_batch_instances
                .push((batch_idx, inst_idx));
            inst.anim_list_slot = Some(anim_slot);
            if !renderer.scene_gpu.animated_batches.contains(&batch_idx) {
                renderer.scene_gpu.animated_batches.push(batch_idx);
            }
        }
        batch.instances.push(inst);
        recompute_batch_bounds(batch);
        instances_out.push(InstanceRef {
            batch_idx,
            inst_idx,
            local_in_owner: ctx.inv_owner * item.world,
            local_root_in_owner: ctx.inv_owner * item.root_world,
            default_stain_linear: item.default_stain_linear,
        });
    }
    buckets_dirty
}
pub(super) struct PreparedObject {
    owner: SceneOwner,
    world: Mat4,
    hidden: bool,
    vfx_disabled: bool,
    built: SingleObjectScene,
    meshes: Vec<PreparedMesh>,
    gobos: Vec<Option<ID3D11ShaderResourceView>>,
    vfx: Option<PreparedVfxInstances>,
    character: Option<PreparedLiveCharacterActor>,
}

pub(super) struct ResourcePlan {
    pub(super) batches: PreparedBatches,
    next_seed: usize,
}

impl ResourcePlan {
    pub(super) fn new(renderer: &Renderer) -> Self {
        Self {
            batches: PreparedBatches::default(),
            next_seed: renderer.vfx.next_seed_index(),
        }
    }

    pub(super) fn object(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        owner: SceneOwner,
        world: Mat4,
        built: SingleObjectScene,
        flags: (bool, bool),
    ) -> Result<PreparedObject> {
        let meshes = prepare_meshes(renderer, assets, &built.draw_items, &mut self.batches)?;
        let (gobos, vfx) = {
            let rt = renderer
                .scene_gpu
                .live_edit
                .as_mut()
                .expect("live editing enabled");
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
        let character = if let Some(mut spec) = built.character.clone() {
            spec.world = world;
            spec.visible = !flags.0;
            let existing_handle = renderer
                .scene_gpu
                .live_edit
                .as_ref()
                .and_then(|rt| rt.index.handles.get(&owner))
                .and_then(|h| h.character_handle);
            Some(renderer.prepare_character_actor(assets, existing_handle, &spec)?)
        } else {
            None
        };
        Ok(PreparedObject {
            owner,
            world,
            hidden: flags.0,
            vfx_disabled: flags.1,
            built,
            meshes,
            gobos,
            vfx,
            character,
        })
    }
}

pub(super) fn publish_object(
    renderer: &mut Renderer,
    batches: &PreparedBatches,
    obj: PreparedObject,
) {
    let PreparedObject {
        owner,
        world: owner_world,
        hidden,
        vfx_disabled,
        built,
        meshes,
        gobos,
        vfx,
        character,
    } = obj;
    let keep_character = character
        .as_ref()
        .is_some_and(PreparedLiveCharacterActor::is_replacing);
    remove_owner_inner(renderer, owner, keep_character);
    if matches!(owner, SceneOwner::Fixture(_)) {
        renderer
            .scene_gpu
            .shell_collision
            .replace_owner(owner, &built.shell_collision);
    }
    let inv_owner = safe_inverse(owner_world);
    let owner_furn_id = built
        .draw_items
        .iter()
        .find_map(|d| d.owner_furniture_id)
        .or_else(|| built.point_lights.iter().find_map(|l| l.owner_furniture_id))
        .or_else(|| {
            matches!(owner, SceneOwner::Placed(_)).then(|| {
                renderer
                    .scene_gpu
                    .live_edit
                    .as_mut()
                    .expect("live_edit active")
                    .index
                    .alloc_synth_owner_id()
            })
        });

    let mut handle = ObjectGpuHandle::new(owner_world, owner_furn_id);
    handle.editor_hidden = hidden;
    handle.is_placeholder = built.missing_placeholder;

    let owner_ctx = SpliceOwnerCtx {
        owner,
        inv_owner,
        hidden,
        owner_furn_id,
    };
    let (light_remap, light_refs) = splice_lights(
        renderer,
        gobos,
        owner_ctx,
        built.point_lights,
        &built.vfx_instances,
    );
    handle.lights = light_refs;
    let buckets_dirty = publish_meshes(
        renderer,
        batches,
        owner_ctx,
        &built.draw_items,
        meshes,
        &light_remap,
        &mut handle.instances,
    );
    handle.vfx_disabled = vfx_disabled;
    if let Some(prepared) = vfx {
        handle.has_vfx = renderer
            .vfx
            .publish_owner_instances(owner, owner_world, prepared);
        if (hidden || vfx_disabled) && handle.has_vfx {
            renderer.vfx.set_owner_hidden(owner, true);
        }
    }
    recompute_handle_aabb(&mut handle, &renderer.scene_gpu.batches);
    if let Some(prepared_char) = character {
        let (ch, bounds) = renderer.publish_prepared_character(prepared_char);
        handle.character_handle = Some(ch);
        if handle.instances.is_empty() || !handle.has_valid_bounds() {
            handle.world_aabb = bounds.world_aabb;
        } else {
            handle.world_aabb = (
                handle.world_aabb.0.min(bounds.world_aabb.0),
                handle.world_aabb.1.max(bounds.world_aabb.1),
            );
        }
    }
    if !handle.has_valid_bounds()
        && built.bounds_min.is_finite()
        && built.bounds_max.is_finite()
        && built.bounds_min.x <= built.bounds_max.x
    {
        handle.world_aabb = (built.bounds_min, built.bounds_max);
    }
    if !handle.editor_hidden && handle.has_valid_bounds() {
        renderer
            .scene_gpu
            .shadow_changes
            .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
    }

    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        rt.index.handles.insert(owner, handle);
    }

    if buckets_dirty {
        renderer.scratch.invalidate_buckets();
    }
    renderer.scene_gpu.last_sgb_anim_eval = None;
    renderer.scene_gpu.hiz.invalidate();
    renderer.scene_gpu.anim_motion_epoch = renderer.scene_gpu.anim_motion_epoch.wrapping_add(1);
    renderer.post.reset_history();
    renderer.gtao.reset_history();
}

pub(super) fn prepare_placed(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    plan: &mut ResourcePlan,
    spec: &ObjectBuildSpec,
) -> Result<PreparedObject> {
    let owner = SceneOwner::Placed(spec.id);
    let rt = renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .expect("live editing enabled");
    let built =
        Scene::build_single_object(assets, &rt.light_clips, &mut rt.mdl_meta_cache, owner, spec)?;
    plan.object(
        renderer,
        assets,
        owner,
        spec.world,
        built,
        (spec.hidden, spec.vfx_disabled),
    )
}
