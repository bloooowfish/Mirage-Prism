use glam::{Mat4, Vec3, Vec4};

use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::renderer::culling::transform_aabb;
use crate::renderer::dynamic_scene::handles::{
    merge_bounds, recompute_batch_bounds, recompute_handle_aabb,
};
use crate::renderer::types::BatchInstance;
use crate::scene::{OwnerTag, SceneLight};

fn recompute_instance_aabb(inst: &mut BatchInstance, is_lightshaft: bool) {
    let Some((lmin, lmax)) = inst.local_bounds else {
        return;
    };
    let (mut bmin, mut bmax) = transform_aabb(lmin, lmax, inst.world, 0.15);
    if is_lightshaft {
        bmin -= Vec3::splat(4.5);
        bmax += Vec3::splat(4.5);
    }
    if bmin.is_finite() && bmax.is_finite() {
        inst.aabb_min = bmin;
        inst.aabb_max = bmax;
    }
}

fn apply_light_world(light: &mut SceneLight, world: Mat4) {
    light.world = world;
    light.position = (world * Vec4::W).truncate();
    light.direction = (world * Vec4::Z).truncate().normalize_or(Vec3::NEG_Y);
    let c0 = world.x_axis.truncate();
    let c1 = world.y_axis.truncate();
    let c2 = world.z_axis.truncate();
    light.world_scale = ((c0.length() + c1.length() + c2.length()) / 3.0).max(0.1);
    light.plane_extents = [c0.length().max(0.01), c1.length().max(0.01)];
}

pub(super) fn apply_begin_drag(renderer: &mut Renderer, owners: &[OwnerTag]) {
    let scene_gpu = &mut renderer.scene_gpu;
    let Some(rt) = scene_gpu.dynamic_scene.as_mut() else {
        return;
    };
    for &owner in owners {
        let Some(handle) = rt.index.handles.get_mut(&owner) else {
            continue;
        };
        if handle.dragging {
            continue;
        }
        handle.dragging = true;
        for iref in &handle.instances {
            if let Some(inst) = scene_gpu
                .batches
                .get_mut(iref.batch_idx)
                .and_then(|b| b.instances.get_mut(iref.inst_idx))
            {
                inst.shadow_dynamic = true;
            }
        }
        if !handle.editor_hidden && handle.has_valid_bounds() {
            scene_gpu
                .shadow_changes
                .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
        }
    }
}

pub(super) fn apply_end_drag(renderer: &mut Renderer, owners: &[OwnerTag]) {
    let scene_gpu = &mut renderer.scene_gpu;
    let Some(rt) = scene_gpu.dynamic_scene.as_mut() else {
        return;
    };
    for &owner in owners {
        let Some(handle) = rt.index.handles.get_mut(&owner) else {
            continue;
        };
        if !handle.dragging {
            continue;
        }
        handle.dragging = false;
        for iref in &handle.instances {
            if let Some(inst) = scene_gpu
                .batches
                .get_mut(iref.batch_idx)
                .and_then(|b| b.instances.get_mut(iref.inst_idx))
            {
                inst.shadow_dynamic = false;
            }
        }
        if !handle.editor_hidden && handle.has_valid_bounds() {
            scene_gpu
                .shadow_changes
                .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
        }
    }
}

pub(super) fn apply_set_transform(
    renderer: &mut Renderer,
    owner: OwnerTag,
    new_world: Mat4,
    teleport: bool,
) {
    let (character_handle, has_instances) = {
        let scene_gpu = &mut renderer.scene_gpu;
        let Some(rt) = scene_gpu.dynamic_scene.as_mut() else {
            return;
        };
        let Some(handle) = rt.index.handles.get_mut(&owner) else {
            return;
        };
        handle.owner_world = new_world;
        let dragging = handle.dragging;
        let owner_furn_id = handle.owner_furniture_id;
        let character_handle = handle.character_handle;
        let has_instances = !handle.instances.is_empty();
        let mut touched_batches: Vec<usize> = Vec::with_capacity(handle.instances.len());
        let mut any_animated = false;

        for iref in &handle.instances {
            let Some(batch) = scene_gpu.batches.get_mut(iref.batch_idx) else {
                continue;
            };
            let is_lightshaft = batch.is_lightshaft;
            let is_transparent = batch.is_transparent;
            let Some(inst) = batch.instances.get_mut(iref.inst_idx) else {
                continue;
            };
            let old_bounds = (inst.aabb_min, inst.aabb_max);
            let inst_world = new_world * iref.local_in_owner;
            if inst.is_animated {
                inst.root_world = new_world * iref.local_root_in_owner;
                if teleport {
                    inst.prev_world = inst_world;
                    inst.world = inst_world;
                }
                any_animated = true;
            } else {
                inst.prev_world = if teleport { inst_world } else { inst.world };
                inst.world = inst_world;
            }
            recompute_instance_aabb(inst, is_lightshaft);
            if !touched_batches.contains(&iref.batch_idx) {
                touched_batches.push(iref.batch_idx);
            }
            if inst.visible && inst.cast_omni_shadow && !inst.is_chandelier && !is_transparent {
                let new_bounds = (inst.aabb_min, inst.aabb_max);
                if dragging || inst.is_animated {
                    scene_gpu.shadow_changes.caster(
                        owner_furn_id,
                        Some(old_bounds),
                        Some(new_bounds),
                    );
                } else {
                    scene_gpu
                        .shadow_changes
                        .retire_static_caster(owner_furn_id, old_bounds);
                    scene_gpu
                        .shadow_changes
                        .retire_static_caster(owner_furn_id, new_bounds);
                }
            }
        }

        for bi in touched_batches {
            if let Some(batch) = scene_gpu.batches.get_mut(bi) {
                recompute_batch_bounds(batch);
            }
        }
        recompute_handle_aabb(handle, &scene_gpu.batches);

        for lref in &handle.lights {
            let Some(light) = scene_gpu.scene_lights.get_mut(lref.light_idx) else {
                continue;
            };
            if !light.anim_chain.is_empty() {
                light.root_world = new_world * lref.local_root_in_owner;
                any_animated = true;
            }
            apply_light_world(light, new_world * lref.local_in_owner);
            scene_gpu.shadow_changes.lights.push(lref.light_idx);
            renderer.omni_shadows.light_cache.mark_dirty(lref.light_idx);
        }

        if handle.has_vfx {
            renderer.vfx.set_owner_transform(owner, new_world);
        }
        if any_animated {
            scene_gpu.last_sgb_anim_eval = None;
        }
        scene_gpu.hiz.invalidate();
        scene_gpu.anim_motion_epoch = scene_gpu.anim_motion_epoch.wrapping_add(1);
        renderer.history.reset_convergence();
        (character_handle, has_instances)
    };
    if let Some(ch) = character_handle
        && let Some(bounds) = renderer.set_character_transform(ch, new_world, teleport)
    {
        let char_local = renderer
            .character_owner_local_aabb(ch)
            .unwrap_or(bounds.local_aabb);
        if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut()
            && let Some(handle) = rt.index.handles.get_mut(&owner)
        {
            if has_instances && handle.has_valid_bounds() {
                handle.world_aabb = merge_bounds(handle.world_aabb, bounds.world_aabb);
                handle.local_aabb = merge_bounds(handle.local_aabb, char_local);
            } else {
                handle.world_aabb = bounds.world_aabb;
                handle.local_aabb = char_local;
            }
        }
    }
    if teleport {
        renderer.post.reset_history();
        renderer.gtao.reset_history();
    }
}

pub(super) fn apply_set_hidden(renderer: &mut Renderer, owner: OwnerTag, hidden: bool) {
    let character_handle = {
        let scene_gpu = &mut renderer.scene_gpu;
        let Some(rt) = scene_gpu.dynamic_scene.as_mut() else {
            return;
        };
        let Some(handle) = rt.index.handles.get_mut(&owner) else {
            return;
        };
        if handle.editor_hidden == hidden {
            return;
        }
        handle.editor_hidden = hidden;
        let character_handle = handle.character_handle;
        let mut any_animated = false;

        for iref in &handle.instances {
            if let Some(inst) = scene_gpu
                .batches
                .get_mut(iref.batch_idx)
                .and_then(|b| b.instances.get_mut(iref.inst_idx))
            {
                inst.editor_hidden = hidden;
                inst.visible = inst.base_visible && !hidden;
                if inst.is_animated || inst.object_behavior.is_some() {
                    any_animated = true;
                }
            }
        }
        if handle.has_valid_bounds() {
            scene_gpu
                .shadow_changes
                .retire_static_caster(handle.owner_furniture_id, handle.world_aabb);
        }
        for lref in &handle.lights {
            if let Some(light) = scene_gpu.scene_lights.get_mut(lref.light_idx) {
                light.editor_hidden = hidden;
                light.visible = light.base_visible && light.base_light_active && !hidden;
                if !light.anim_chain.is_empty() {
                    any_animated = true;
                }
                scene_gpu.shadow_changes.lights.push(lref.light_idx);
                renderer.omni_shadows.light_cache.mark_dirty(lref.light_idx);
            }
        }
        if handle.has_vfx {
            renderer
                .vfx
                .set_owner_hidden(owner, hidden || handle.vfx_disabled);
        }
        if any_animated {
            scene_gpu.last_sgb_anim_eval = None;
        }
        scene_gpu.hiz.invalidate();
        scene_gpu.anim_motion_epoch = scene_gpu.anim_motion_epoch.wrapping_add(1);
        character_handle
    };
    if let Some(ch) = character_handle {
        renderer.set_character_visible(ch, !hidden);
    }
}

pub(super) fn apply_set_vfx_disabled(renderer: &mut Renderer, owner: OwnerTag, vfx_disabled: bool) {
    let scene_gpu = &mut renderer.scene_gpu;
    let Some(rt) = scene_gpu.dynamic_scene.as_mut() else {
        return;
    };
    let Some(handle) = rt.index.handles.get_mut(&owner) else {
        return;
    };
    if handle.vfx_disabled == vfx_disabled {
        return;
    }
    handle.vfx_disabled = vfx_disabled;
    if handle.has_vfx {
        renderer
            .vfx
            .set_owner_hidden(owner, handle.editor_hidden || vfx_disabled);
    }
}

pub(super) fn apply_set_stain(
    renderer: &mut Renderer,
    assets: &GameAssets,
    owner: OwnerTag,
    stain: u8,
) {
    let scene_gpu = &mut renderer.scene_gpu;
    let Some(rt) = scene_gpu.dynamic_scene.as_ref() else {
        return;
    };
    let Some(handle) = rt.index.handles.get(&owner) else {
        return;
    };
    let stain_rgb = (stain != 0).then(|| assets.stain_rgb(stain));
    for iref in &handle.instances {
        if let Some(inst) = scene_gpu
            .batches
            .get_mut(iref.batch_idx)
            .and_then(|b| b.instances.get_mut(iref.inst_idx))
        {
            inst.stain_linear = stain_rgb.unwrap_or(iref.default_stain_linear);
        }
    }
}
