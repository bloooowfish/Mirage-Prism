use std::cmp::Reverse;

use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::refresh_stats;
use super::transaction::{PreparedBatches, PreparedMesh, PreparedOwnerPatch};
use crate::renderer::Renderer;
use crate::renderer::character::PreparedLiveCharacterActor;
use crate::renderer::culling::transform_aabb;
use crate::renderer::dynamic_scene::handles::{
    BatchKey, InstanceRef, LightRef, OwnerGpuHandle, merge_bounds, recompute_batch_bounds,
    recompute_handle_aabb, safe_inverse,
};
use crate::renderer::scene_gpu::compute_light_flicker_amp;
use crate::renderer::types::BatchInstance;
use crate::scene::{DrawItem, OwnerTag, SceneLight, VfxInstance};

pub(in crate::dynamic_scene) fn remove_owner(renderer: &mut Renderer, owner: OwnerTag) -> bool {
    remove_owner_inner(renderer, owner, false)
}

pub(in crate::dynamic_scene) fn remove_owners_batch(
    renderer: &mut Renderer,
    owners: &[OwnerTag],
) -> usize {
    if owners.is_empty() {
        return 0;
    }
    if owners.len() == 1 {
        return usize::from(remove_owner(renderer, owners[0]));
    }
    let mut removed = 0usize;
    let mut buckets_dirty = false;
    let mut removed_lights = std::collections::HashSet::new();
    let mut vfx_owners = std::collections::HashSet::new();
    for &owner in owners {
        let Some(handle) = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .and_then(|rt| rt.index.handles.remove(&owner))
        else {
            continue;
        };
        removed += 1;
        if handle.has_vfx {
            vfx_owners.insert(owner);
        }
        teardown_removed_handle(
            renderer,
            handle,
            false,
            &mut buckets_dirty,
            Some(&mut removed_lights),
        );
    }
    if removed == 0 {
        return 0;
    }
    if !removed_lights.is_empty() {
        renderer
            .scene_gpu
            .animated_lights
            .retain(|idx| !removed_lights.contains(idx));
    }
    if !vfx_owners.is_empty() {
        renderer.vfx.remove_owners(&vfx_owners);
    }
    finalize_owner_removals(renderer, buckets_dirty);
    removed
}

fn teardown_removed_handle(
    renderer: &mut Renderer,
    mut handle: super::super::handles::OwnerGpuHandle,
    keep_character_actor: bool,
    buckets_dirty: &mut bool,
    mut batch_removed_lights: Option<&mut std::collections::HashSet<usize>>,
) {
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
                    *buckets_dirty = true;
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
        if let Some(set) = batch_removed_lights.as_deref_mut() {
            set.insert(li);
        } else {
            renderer.scene_gpu.animated_lights.retain(|&idx| idx != li);
        }
        renderer.omni_shadows.evict_light(li);
        renderer.scene_gpu.shadow_changes.lights.push(li);
        renderer.omni_shadows.light_cache.mark_dirty(li);
    }
}

fn finalize_owner_removals(renderer: &mut Renderer, buckets_dirty: bool) {
    if buckets_dirty {
        renderer.scratch.invalidate_buckets();
    }
    renderer.scene_gpu.last_sgb_anim_eval = None;
    renderer.scene_gpu.hiz.invalidate();
    renderer.scene_gpu.bump_motion_epoch(true);
    renderer.post.reset_history();
    renderer.gtao.reset_history();
    refresh_stats(renderer);
}

fn remove_owner_inner(
    renderer: &mut Renderer,
    owner: OwnerTag,
    keep_character_actor: bool,
) -> bool {
    let Some(handle) = renderer
        .scene_gpu
        .dynamic_scene
        .as_mut()
        .and_then(|rt| rt.index.handles.remove(&owner))
    else {
        return false;
    };

    let has_vfx = handle.has_vfx;
    let mut buckets_dirty = false;
    teardown_removed_handle(
        renderer,
        handle,
        keep_character_actor,
        &mut buckets_dirty,
        None,
    );

    if has_vfx {
        renderer.vfx.remove_owner(owner);
    }
    finalize_owner_removals(renderer, buckets_dirty);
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

pub(super) fn bg_change_batches_for_owner(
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

pub(super) fn move_owner_instances_to_batch(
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

pub(super) fn publish_owner_patch(
    renderer: &mut Renderer,
    batches: &PreparedBatches,
    obj: PreparedOwnerPatch,
) {
    let PreparedOwnerPatch {
        owner,
        world: owner_world,
        hidden,
        vfx_disabled,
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
    renderer.scene_gpu.bump_motion_epoch(true);
    renderer.post.reset_history();
    renderer.gtao.reset_history();
}
