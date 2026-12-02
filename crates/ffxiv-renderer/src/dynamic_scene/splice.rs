use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};

use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::renderer::batches::{
    build_prepared_batches, build_prepared_subpass, compute_enable_dither,
};
use crate::renderer::character::{PreparedLiveCharacterActor, PublishedCharacterMeta};
use crate::renderer::culling::transform_aabb;
use crate::renderer::d3d_helpers::{dxbc_ps_output_count, dxbc_ps_uses_discard};
use crate::renderer::dynamic_scene::handles::{
    BatchKey, BatchMeta, InstanceRef, LightRef, OwnerGpuHandle, merge_bounds,
    recompute_batch_bounds, recompute_handle_aabb, safe_inverse,
};
use crate::renderer::gpu_cache::{CbRole, GpuMaterial, GpuModel};
use crate::renderer::omni_shadow::local_shadow_two_sided;
use crate::renderer::scene_gpu::{
    compute_light_flicker_amp, light_flicker_amplitudes, load_light_gobos,
};
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::{BatchInstance, PreparedBatch};
use crate::renderer::vfx::{PreparedVfxInstances, VfxLiveIo};
use crate::scene::{
    DrawItem, MdlQuickMeta, OwnerTag, Scene, SceneLight, SingleObjectScene, VfxInstance,
};

/// Soft VRAM texture cache cap (256 MiB) for path-based LRU GC during dynamic scene edits.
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
    #[cfg(any(test, feature = "test-hooks"))]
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
        cutout_sampler_uv_mode: mat.cutout_sampler_uv_mode,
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
        ps_sampler_uv_modes: mat.ps_sampler_uv_modes,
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
    if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_ref() {
        renderer.stats.unique_mdls = rt.gpu.models.len();
        renderer.stats.unique_mtrls = rt.gpu.materials.len();
        renderer.stats.unique_texs = rt.gpu.textures.len();
        renderer.stats.total_tex_bytes = rt.gpu.total_tex_bytes;
        renderer.stats.skipped_materials = rt.gpu.skipped_materials.len();
    }
}

pub(super) fn gc_gpu_cache_if_needed(renderer: &mut Renderer, max_tex_bytes: usize) {
    let Some(rt) = renderer.scene_gpu.dynamic_scene.as_ref() else {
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

    if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
        rt.gpu
            .gc_unreferenced(&mdl_refs, &mtrl_refs, &tex_refs, max_tex_bytes);
    }
}

pub(super) fn remove_owner(renderer: &mut Renderer, owner: OwnerTag) -> bool {
    remove_owner_inner(renderer, owner, false)
}

fn remove_owner_inner(
    renderer: &mut Renderer,
    owner: OwnerTag,
    keep_character_actor: bool,
) -> bool {
    let Some(mut handle) = renderer
        .scene_gpu
        .dynamic_scene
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

    handle
        .instances
        .sort_unstable_by_key(|iref| (iref.batch_idx, Reverse(iref.inst_idx)));

    let mut buckets_dirty = false;
    {
        let scene_gpu = &mut renderer.scene_gpu;
        if let Some(rt) = scene_gpu.dynamic_scene.as_mut() {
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
        if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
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
    owner: OwnerTag,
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
            .dynamic_scene
            .as_mut()
            .expect("dynamic scene during publication");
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
    owner: OwnerTag,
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
struct PreparedBatches {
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

    fn install(&self, renderer: &mut Renderer, key: &BatchKey) -> (usize, bool) {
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

fn bg_change_batches_for_owner(
    renderer: &Renderer,
    owner: OwnerTag,
) -> Vec<(usize, BatchKey, String)> {
    let Some(rt) = renderer.scene_gpu.dynamic_scene.as_ref() else {
        return Vec::new();
    };
    let Some(handle) = rt.index.handles.get(&owner) else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    for iref in &handle.instances {
        if seen.iter().any(|(bi, _, _)| *bi == iref.batch_idx) {
            continue;
        }
        if let Some(Some(meta)) = rt.index.batch_meta.get(iref.batch_idx)
            && meta.is_bg_change_slot
        {
            seen.push((
                iref.batch_idx,
                meta.key.clone(),
                meta.default_mtrl_path.clone(),
            ));
        }
    }
    seen
}

fn move_owner_instances_to_batch(
    renderer: &mut Renderer,
    owner: OwnerTag,
    bi: usize,
    dst_bi: usize,
) {
    let mut matching_refs: Vec<(usize, usize)> = renderer
        .scene_gpu
        .dynamic_scene
        .as_ref()
        .and_then(|rt| rt.index.handles.get(&owner))
        .map(|h| {
            h.instances
                .iter()
                .enumerate()
                .filter_map(|(ref_idx, iref)| {
                    (iref.batch_idx == bi).then_some((ref_idx, iref.inst_idx))
                })
                .collect()
        })
        .unwrap_or_default();
    matching_refs.sort_unstable_by_key(|&(_, inst_idx)| Reverse(inst_idx));

    let scene_gpu = &mut renderer.scene_gpu;
    let rt = scene_gpu
        .dynamic_scene
        .as_mut()
        .expect("dynamic_scene active");
    for (ref_idx, inst_idx) in matching_refs {
        let Some(mut inst) = rt.index.swap_remove_instance(
            bi,
            inst_idx,
            &mut scene_gpu.batches,
            &mut scene_gpu.animated_batch_instances,
            &mut scene_gpu.animated_batches,
        ) else {
            continue;
        };
        let new_inst_idx = scene_gpu.batches[dst_bi].instances.len();
        if !inst.anim_chain.is_empty() || inst.object_behavior.is_some() {
            let anim_slot = scene_gpu.animated_batch_instances.len();
            scene_gpu
                .animated_batch_instances
                .push((dst_bi, new_inst_idx));
            inst.anim_list_slot = Some(anim_slot);
            if !scene_gpu.animated_batches.contains(&dst_bi) {
                scene_gpu.animated_batches.push(dst_bi);
            }
        }
        scene_gpu.batches[dst_bi].instances.push(inst);
        if let Some(handle) = rt.index.handles.get_mut(&owner) {
            handle.instances[ref_idx].batch_idx = dst_bi;
            handle.instances[ref_idx].inst_idx = new_inst_idx;
        }
    }
    recompute_batch_bounds(&mut scene_gpu.batches[dst_bi]);
}

/// Inputs for preparing an atomic GPU replacement of one dynamic owner.
pub struct OwnerPatchPrepareSpec {
    pub owner: OwnerTag,
    pub world: Mat4,
    pub built: SingleObjectScene,
    pub hidden: bool,
    pub vfx_disabled: bool,
    pub replace_shell_collision: bool,
    pub alloc_synth_owner_id: bool,
}

/// Pre-uploaded GPU resources ready for infallible atomic publication of one owner.
pub struct PreparedOwnerPatch {
    owner: OwnerTag,
    world: Mat4,
    hidden: bool,
    vfx_disabled: bool,
    replace_shell_collision: bool,
    alloc_synth_owner_id: bool,
    built: SingleObjectScene,
    meshes: Vec<PreparedMesh>,
    gobos: Vec<Option<ID3D11ShaderResourceView>>,
    vfx: Option<PreparedVfxInstances>,
    character: Option<PreparedLiveCharacterActor>,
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
    pub(super) fn new(renderer: &Renderer) -> Self {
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
            replace_shell_collision,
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
            replace_shell_collision,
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

fn publish_owner_patch(
    renderer: &mut Renderer,
    batches: &PreparedBatches,
    obj: PreparedOwnerPatch,
) {
    let PreparedOwnerPatch {
        owner,
        world: owner_world,
        hidden,
        vfx_disabled,
        replace_shell_collision,
        alloc_synth_owner_id,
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
    if replace_shell_collision {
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
            alloc_synth_owner_id.then(|| {
                renderer
                    .scene_gpu
                    .dynamic_scene
                    .as_mut()
                    .expect("dynamic_scene active")
                    .index
                    .alloc_synth_owner_id()
            })
        });

    let mut handle = OwnerGpuHandle::new(owner_world, owner_furn_id);
    handle.editor_hidden = hidden;
    handle.placeholder_local_bounds = built
        .missing_placeholder
        .then_some((built.bounds_min, built.bounds_max));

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
        let (ch, bounds, owner_local) = renderer.publish_prepared_character(prepared_char);
        handle.character_handle = Some(ch);
        if handle.instances.is_empty() || !handle.has_valid_bounds() {
            handle.world_aabb = bounds.world_aabb;
            handle.local_aabb = owner_local;
        } else {
            handle.world_aabb = merge_bounds(handle.world_aabb, bounds.world_aabb);
            handle.local_aabb = merge_bounds(handle.local_aabb, owner_local);
        }
    }
    if !handle.has_valid_bounds()
        && built.bounds_min.is_finite()
        && built.bounds_max.is_finite()
        && built.bounds_min.x <= built.bounds_max.x
    {
        handle.world_aabb = (built.bounds_min, built.bounds_max);
        let local = transform_aabb(
            built.bounds_min,
            built.bounds_max,
            safe_inverse(owner_world),
            0.0,
        );
        if local.0.is_finite() && local.1.is_finite() {
            handle.local_aabb = local;
        }
    }
    if !handle.editor_hidden && handle.has_valid_bounds() {
        renderer
            .scene_gpu
            .shadow_changes
            .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
    }

    if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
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

pub(super) fn replace_scene(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    scene: Scene,
) -> Result<()> {
    if renderer.scene_gpu.dynamic_scene.is_none() {
        return Ok(());
    }
    let device = renderer.gpu.device.clone();
    let ctx = renderer.gpu.ctx.clone();

    let new_cube_paths = scene.env.unique_env_map_paths();
    let old_cube_paths = renderer.scene_gpu.env.unique_env_map_paths();
    let cubemaps = if new_cube_paths != old_cube_paths {
        Some(crate::renderer::load_scene_cubemaps(
            &device,
            &ctx,
            assets,
            &renderer.states.linear_clamp,
            &new_cube_paths,
        )?)
    } else {
        None
    };
    #[cfg(any(test, feature = "test-hooks"))]
    super::test_failures::check(super::test_failures::FailurePoint::Rebuild)?;

    let water_refl_bc = renderer.ssr.water_refl_vs_bytecode.clone();
    let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode().to_vec();

    let (mut batches, initial_meta, light_gobo_srvs) = {
        let rt = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .expect("dynamic_scene active");
        let mut meta = Vec::new();
        let (batches, _total_tris) = build_prepared_batches(
            &device,
            assets,
            &mut renderer.shaders,
            &mut rt.gpu,
            &scene,
            (&water_refl_bc, &water_caustics_bc),
            Some(&mut meta),
        )?;
        let gobos = load_light_gobos(&device, assets, &mut rt.gpu, &scene);
        (batches, meta, gobos)
    };

    let (animated_batch_instances, animated_batches, animated_lights) =
        crate::renderer::collect_animated_indices_and_tag(&mut batches, &scene.point_lights);
    let light_flicker_amp = light_flicker_amplitudes(&scene);
    let light_alive = vec![true; scene.point_lights.len()];
    let owner_worlds: HashMap<OwnerTag, Mat4> = scene.owner_worlds.clone();

    let prepared_vfx = {
        let rt = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .expect("dynamic_scene active");
        let mut vfx_io = VfxLiveIo {
            device: &device,
            assets,
            gpu: &mut rt.gpu,
        };
        renderer
            .vfx
            .prepare_instances(&mut vfx_io, &scene.vfx_instances, 0)?
    };
    let prepared_characters = renderer.prepare_all_characters(assets, &scene.characters)?;

    let scene_diag = if scene.bounds_min.is_finite() && scene.bounds_max.is_finite() {
        (scene.bounds_max - scene.bounds_min).length()
    } else {
        100.0
    };
    let (batch_metas, default_stains): (Vec<BatchMeta>, Vec<Vec<[f32; 3]>>) = initial_meta
        .into_iter()
        .map(|m| {
            (
                BatchMeta {
                    key: m.key,
                    is_bg_change_slot: m.is_bg_change_slot,
                    default_mtrl_path: m.default_mtrl_path,
                    texture_paths: m.texture_paths,
                },
                m.default_stains,
            )
        })
        .unzip();

    renderer.check_dynamic_device_status()?;
    renderer
        .vfx
        .publish_all_instances(prepared_vfx, &owner_worlds);
    let published_characters = renderer.publish_all_characters(prepared_characters);
    if let Some((reflection_srv, reflection_cube_srv, mapping)) = cubemaps {
        renderer.scene_gpu.has_cubemap = mapping.has_cubemap();
        renderer.scene_gpu.reflection_srv = reflection_srv;
        renderer.scene_gpu.reflection_cube_srv = reflection_cube_srv;
        renderer.scene_gpu.reflection_mapping = mapping;
    }

    let vfx_disabled_owners = scene.vfx_disabled_owners;
    let missing_owners = scene.missing_owners;
    let missing_hidden_owners = scene.missing_hidden_owners;
    let missing_placeholder_bounds = scene.missing_placeholder_bounds;
    renderer.scene_gpu.batches = batches;
    renderer.scene_gpu.scene_lights = scene.point_lights;
    renderer.scene_gpu.light_alive = light_alive;
    renderer.scene_gpu.light_gobo_srvs = light_gobo_srvs;
    renderer.scene_gpu.light_flicker_amp = light_flicker_amp;
    renderer.scene_gpu.animated_batch_instances = animated_batch_instances;
    renderer.scene_gpu.animated_batches = animated_batches;
    renderer.scene_gpu.animated_lights = animated_lights;
    renderer.scene_gpu.default_weather_id = scene.env.active_weather_id;
    renderer.scene_gpu.env = scene.env;
    renderer.scene_gpu.weather_catalog = scene.weather_catalog;
    renderer.scene_gpu.bounds_min = scene.bounds_min;
    renderer.scene_gpu.bounds_max = scene.bounds_max;
    renderer.scene_gpu.shell_collision = scene.shell_collision;
    renderer.scene_gpu.territory_id = scene.territory_id;
    renderer.scene_gpu.cached_dir_shadow = None;
    renderer.scene_gpu.last_sgb_anim_eval = None;
    renderer.scene_gpu.shadow_changes.clear();
    renderer.scene_gpu.anim_motion_epoch = renderer.scene_gpu.anim_motion_epoch.wrapping_add(1);

    sync_rebuilt_dynamic_index(
        renderer,
        scene_diag,
        batch_metas,
        &default_stains,
        &owner_worlds,
        &published_characters,
        (
            &vfx_disabled_owners,
            &missing_owners,
            &missing_hidden_owners,
            &missing_placeholder_bounds,
        ),
    );
    if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
        rt.mdl_meta_cache = scene.mdl_meta_cache;
        rt.light_clips = scene.light_clips;
        rt.gpu.clear_prefetch_cache();
    }

    assets.clear_raw_cache();
    assets.cap_reader_pool(8);
    renderer.omni_shadows.reset_all();
    renderer.scratch.invalidate_buckets();
    renderer.scene_gpu.hiz.invalidate();
    renderer.post.reset_history();
    renderer.gtao.reset_history();
    renderer.history.reset_view();
    gc_gpu_cache_if_needed(renderer, GPU_CACHE_SOFT_CAP_TEX_BYTES);
    refresh_stats(renderer);
    Ok(())
}

type RebuiltOwnerFlags<'a> = (
    &'a HashSet<OwnerTag>,
    &'a HashSet<OwnerTag>,
    &'a HashSet<OwnerTag>,
    &'a HashMap<OwnerTag, (Vec3, Vec3)>,
);

fn sync_rebuilt_dynamic_index(
    renderer: &mut Renderer,
    scene_diag: f32,
    batch_metas: Vec<BatchMeta>,
    default_stains: &[Vec<[f32; 3]>],
    owner_worlds: &HashMap<OwnerTag, Mat4>,
    published_characters: &[PublishedCharacterMeta],
    flags: RebuiltOwnerFlags<'_>,
) {
    let (vfx_disabled_owners, missing_owners, missing_hidden_owners, missing_placeholder_bounds) =
        flags;
    let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() else {
        return;
    };
    rt.index.scene_diag = scene_diag;
    rt.index.populate_initial(
        &renderer.scene_gpu.batches,
        batch_metas,
        default_stains,
        &renderer.scene_gpu.scene_lights,
        owner_worlds,
    );
    super::register_character_handles(&mut rt.index, published_characters);
    for (&owner, handle) in &mut rt.index.handles {
        handle.has_vfx = renderer.vfx.has_owner(owner);
        handle.vfx_disabled = vfx_disabled_owners.contains(&owner);
        if handle.has_vfx && (handle.editor_hidden || handle.vfx_disabled) {
            renderer.vfx.set_owner_hidden(owner, true);
        }
    }
    for &owner in missing_owners {
        let world = owner_worlds.get(&owner).copied().unwrap_or(Mat4::IDENTITY);
        let mut handle = OwnerGpuHandle::new(world, None);
        handle.placeholder_local_bounds = Some(
            missing_placeholder_bounds
                .get(&owner)
                .copied()
                .unwrap_or((Vec3::new(-0.32, 0.0, -0.32), Vec3::new(0.32, 0.64, 0.32))),
        );
        handle.editor_hidden = missing_hidden_owners.contains(&owner);
        recompute_handle_aabb(&mut handle, &renderer.scene_gpu.batches);
        rt.index.handles.insert(owner, handle);
    }
}
