use std::cmp::Reverse;
use std::collections::HashMap;

use anyhow::Result;
use glam::Mat4;

use crate::assets::GameAssets;
use crate::db::StoredHouseInterior;
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::Renderer;
use crate::renderer::batches::build_prepared_batches;
use crate::renderer::d3d_helpers::create_black_cube_array_srv;
use crate::renderer::gpu_cache::{EnvSlicePlan, load_multi_cubemap_array_srv};
use crate::renderer::live_edit::handles::{
    BatchKey, BatchMeta, is_wall_or_floor_slot, recompute_batch_bounds, wall_or_floor_category,
};
use crate::renderer::live_edit::splice::{
    GPU_CACHE_SOFT_CAP_TEX_BYTES, SingleBatchSpec, create_prepared_batch, gc_gpu_cache_if_needed,
    refresh_stats, remove_owner, replace_batch_material, splice_single_object,
};
use crate::renderer::scene_gpu::{light_flicker_amplitudes, load_light_gobos};
use crate::renderer::vfx::VfxLiveIo;
use crate::scene::Scene;
use crate::scene::ids::{FixtureSlot, SceneOwner};

fn update_stored_interior_slot(
    interior: &mut StoredHouseInterior,
    slot: FixtureSlot,
    fixture_id: u32,
    stain: u8,
) {
    match slot {
        FixtureSlot::GroundWalls => interior.ground_walls = fixture_id,
        FixtureSlot::GroundFloor => interior.ground_floor = fixture_id,
        FixtureSlot::GroundChandelier => interior.ground_chandelier = fixture_id,
        FixtureSlot::TopWalls => interior.top_walls = fixture_id,
        FixtureSlot::TopFloor => interior.top_floor = fixture_id,
        FixtureSlot::TopChandelier => interior.top_chandelier = fixture_id,
        FixtureSlot::CellarWalls => interior.cellar_walls = fixture_id,
        FixtureSlot::CellarFloor => interior.cellar_floor = fixture_id,
        FixtureSlot::CellarChandelier => interior.cellar_chandelier = fixture_id,
        FixtureSlot::GrandChandelier => interior.grand_chandelier = fixture_id,
        FixtureSlot::InteriorWindow => {
            interior.window_style = fixture_id as u16;
            interior.window_stain = stain;
        }
        FixtureSlot::InteriorDoor => {
            interior.door_style = fixture_id as u16;
            interior.door_stain = stain;
        }
        FixtureSlot::Exterior(_) => {}
    }
}

fn swap_wall_floor_batch_in_place(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    bi: usize,
    old_key: &BatchKey,
    new_key: BatchKey,
) -> Result<bool> {
    let device = renderer.gpu.device.clone();
    let water_refl_bc = renderer.ssr.water_refl_vs_bytecode.clone();
    let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode().to_vec();

    let (mat, texture_paths) = {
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
                &new_key.mtrl_path,
                new_key.enable_dither,
                new_key.movable,
            )?
            .cloned()
        else {
            return Ok(false);
        };
        let texture_paths = mat.texture_paths.clone();
        (mat, texture_paths)
    };

    let rt = renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .expect("live_edit active");
    let mdl = rt
        .gpu
        .get_or_load_model(&device, assets, &new_key.mdl_path)?;
    let spec = SingleBatchSpec {
        device: &device,
        shaders: &mut renderer.shaders,
        mdl,
        mesh_idx: new_key.mesh_idx,
        mat,
        enable_dither: new_key.enable_dither,
        water_refl_vs_bc: &water_refl_bc,
        water_caustics_vs_bc: &water_caustics_bc,
    };
    replace_batch_material(spec, &mut renderer.scene_gpu.batches[bi])?;

    if rt.index.batch_key_to_idx.get(old_key) == Some(&bi) {
        rt.index.batch_key_to_idx.remove(old_key);
    }
    rt.index.batch_key_to_idx.insert(new_key.clone(), bi);
    if let Some(Some(meta)) = rt.index.batch_meta.get_mut(bi) {
        meta.key = new_key;
        meta.texture_paths = texture_paths;
    }
    Ok(true)
}

fn split_wall_floor_batch_instances(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    owner: SceneOwner,
    bi: usize,
    new_key: BatchKey,
    default_mtrl_path: String,
) -> Result<bool> {
    let dst_bi = if let Some(&existing) = renderer
        .scene_gpu
        .live_edit
        .as_ref()
        .and_then(|rt| rt.index.batch_key_to_idx.get(&new_key))
    {
        existing
    } else {
        let device = renderer.gpu.device.clone();
        let water_refl_bc = renderer.ssr.water_refl_vs_bytecode.clone();
        let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode().to_vec();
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
                    &new_key.mtrl_path,
                    new_key.enable_dither,
                    new_key.movable,
                )?
                .cloned()
            else {
                return Ok(false);
            };
            let texture_paths = mat.texture_paths.clone();
            let mdl = rt
                .gpu
                .get_or_load_model(&device, assets, &new_key.mdl_path)?;
            let spec = SingleBatchSpec {
                device: &device,
                shaders: &mut renderer.shaders,
                mdl,
                mesh_idx: new_key.mesh_idx,
                mat,
                enable_dither: new_key.enable_dither,
                water_refl_vs_bc: &water_refl_bc,
                water_caustics_vs_bc: &water_caustics_bc,
            };
            (create_prepared_batch(spec, Vec::new())?, texture_paths)
        };
        let meta = BatchMeta {
            key: new_key,
            is_bg_change_slot: true,
            default_mtrl_path,
            texture_paths,
        };
        let cur_len = renderer.scene_gpu.batches.len();
        let (slot, reused) = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit active")
            .index
            .alloc_batch_slot(meta, cur_len);
        if reused && slot < renderer.scene_gpu.batches.len() {
            renderer.scene_gpu.batches[slot] = batch;
        } else {
            renderer.scene_gpu.batches.push(batch);
        }
        slot
    };

    let mut matching_refs: Vec<(usize, usize)> = renderer
        .scene_gpu
        .live_edit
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
    let rt = scene_gpu.live_edit.as_mut().expect("live_edit active");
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
    Ok(true)
}

fn hot_swap_wall_or_floor(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    slot: FixtureSlot,
    fixture_id: u32,
) -> Result<()> {
    let owner = SceneOwner::Fixture(slot);
    let override_mtrl = if fixture_id == 0 {
        None
    } else {
        wall_or_floor_category(slot).and_then(|cat| assets.interior_fixture_mtrl(fixture_id, cat))
    };

    let candidate_batches: Vec<(usize, BatchKey, String)> = {
        let Some(rt) = renderer.scene_gpu.live_edit.as_ref() else {
            return Ok(());
        };
        let Some(handle) = rt.index.handles.get(&owner) else {
            return Ok(());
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
    };

    let mut changed = false;
    let mut buckets_dirty = false;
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
            .live_edit
            .as_ref()
            .is_some_and(|rt| rt.index.batch_key_to_idx.contains_key(&new_key));

        if exclusive && !key_taken {
            if swap_wall_floor_batch_in_place(renderer, assets, bi, &old_key, new_key)? {
                changed = true;
                buckets_dirty = true;
            }
        } else if split_wall_floor_batch_instances(
            renderer,
            assets,
            owner,
            bi,
            new_key,
            default_mtrl,
        )? {
            changed = true;
            buckets_dirty = true;
        }
    }

    if changed {
        if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
            rt.gpu.clear_prefetch_cache();
        }
        if buckets_dirty {
            renderer.scratch.invalidate_buckets();
        }
        renderer.scene_gpu.hiz.invalidate();
        renderer.post.reset_history();
        renderer.gtao.reset_history();
        gc_gpu_cache_if_needed(renderer, GPU_CACHE_SOFT_CAP_TEX_BYTES);
        refresh_stats(renderer);
    }
    Ok(())
}

pub(super) fn apply_set_fixture_style(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    slot: FixtureSlot,
    fixture_id: u32,
    stain: u8,
) -> Result<()> {
    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        update_stored_interior_slot(&mut rt.interior, slot, fixture_id, stain);
    } else {
        return Ok(());
    }

    if is_wall_or_floor_slot(slot) {
        return hot_swap_wall_or_floor(renderer, assets, slot, fixture_id);
    }

    let built = {
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit active");
        Scene::build_fixture_mounts(
            assets,
            &rt.light_clips,
            &mut rt.mdl_meta_cache,
            slot,
            fixture_id,
            stain,
            &rt.fixture_mounts,
        )?
    };
    let owner = SceneOwner::Fixture(slot);
    renderer
        .scene_gpu
        .shell_collision
        .replace_owner(owner, &built.shell_collision);
    remove_owner(renderer, owner);
    splice_single_object(renderer, assets, owner, Mat4::IDENTITY, false, built)
}

pub(super) fn rebuild_shell(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    input: &SceneInput,
) -> Result<()> {
    if renderer.scene_gpu.live_edit.is_none() {
        return Ok(());
    }
    let scene = Scene::build_from_input(assets, input)?;
    let device = renderer.gpu.device.clone();
    let ctx = renderer.gpu.ctx.clone();

    let new_cube_paths = scene.env.unique_env_map_paths();
    let old_cube_paths = renderer.scene_gpu.env.unique_env_map_paths();
    if new_cube_paths != old_cube_paths {
        let (reflection_srv, reflection_cube_srv, reflection_mapping) =
            match load_multi_cubemap_array_srv(
                &device,
                &ctx,
                assets,
                &renderer.states.linear_clamp,
                &new_cube_paths,
            ) {
                Ok(result) => result,
                Err(err) => {
                    eprintln!(
                        "[live_edit] warning: cubemap reload failed ({new_cube_paths:?}): {err:#}"
                    );
                    let (arr_srv, cube_srv) = create_black_cube_array_srv(&device)?;
                    (arr_srv, cube_srv, EnvSlicePlan::default())
                }
            };
        renderer.scene_gpu.has_cubemap = reflection_mapping.has_cubemap();
        renderer.scene_gpu.reflection_srv = reflection_srv;
        renderer.scene_gpu.reflection_cube_srv = reflection_cube_srv;
        renderer.scene_gpu.reflection_mapping = reflection_mapping;
    }

    let water_refl_bc = renderer.ssr.water_refl_vs_bytecode.clone();
    let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode().to_vec();

    let (mut batches, _total_tris, initial_meta, light_gobo_srvs) = {
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit active");
        let mut meta = Vec::new();
        let (batches, total_tris) = build_prepared_batches(
            &device,
            assets,
            &mut renderer.shaders,
            &mut rt.gpu,
            &scene,
            (&water_refl_bc, &water_caustics_bc),
            Some(&mut meta),
        )?;
        let gobos = load_light_gobos(&device, assets, &mut rt.gpu, &scene);
        (batches, total_tris, meta, gobos)
    };

    let (animated_batch_instances, animated_batches, animated_lights) =
        crate::renderer::collect_animated_indices_and_tag(&mut batches, &scene.point_lights);
    let light_flicker_amp = light_flicker_amplitudes(&scene);
    let light_alive = vec![true; scene.point_lights.len()];
    let owner_worlds: HashMap<SceneOwner, Mat4> = scene.owner_worlds.clone();

    {
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit active");
        let mut vfx_io = VfxLiveIo {
            device: &device,
            assets,
            gpu: &mut rt.gpu,
        };
        renderer
            .vfx
            .replace_all_instances(&mut vfx_io, &scene.vfx_instances, &owner_worlds)?;
    }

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

    renderer.scene_gpu.batches = batches;
    renderer.scene_gpu.scene_lights = scene.point_lights;
    renderer.scene_gpu.light_alive = light_alive;
    renderer.scene_gpu.light_gobo_srvs = light_gobo_srvs;
    renderer.scene_gpu.light_flicker_amp = light_flicker_amp;
    renderer.scene_gpu.animated_batch_instances = animated_batch_instances;
    renderer.scene_gpu.animated_batches = animated_batches;
    renderer.scene_gpu.animated_lights = animated_lights;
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

    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        rt.index.scene_diag = scene_diag;
        rt.index.populate_initial(
            &renderer.scene_gpu.batches,
            batch_metas,
            &default_stains,
            &renderer.scene_gpu.scene_lights,
            &owner_worlds,
        );
        for (&owner, handle) in &mut rt.index.handles {
            handle.has_vfx = renderer.vfx.has_owner(owner);
        }
        for o in &input.objects {
            if o.vfx_disabled {
                let owner = SceneOwner::Placed(o.id);
                if let Some(handle) = rt.index.handles.get_mut(&owner) {
                    handle.vfx_disabled = true;
                    if handle.has_vfx {
                        renderer.vfx.set_owner_hidden(owner, true);
                    }
                }
            }
        }
        rt.mdl_meta_cache = scene.mdl_meta_cache;
        rt.light_clips = scene.light_clips;
        rt.fixture_mounts = scene.fixture_mounts;
        rt.interior = input.interior.clone();
        rt.active_scope = input.scope;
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
