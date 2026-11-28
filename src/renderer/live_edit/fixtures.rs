use std::cmp::Reverse;
use std::collections::HashMap;

use anyhow::Result;
use glam::Mat4;

use crate::assets::GameAssets;
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::Renderer;
use crate::renderer::batches::build_prepared_batches;
use crate::renderer::live_edit::handles::{
    BatchKey, BatchMeta, is_wall_or_floor_slot, recompute_batch_bounds, wall_or_floor_category,
};
use crate::renderer::live_edit::splice::{
    GPU_CACHE_SOFT_CAP_TEX_BYTES, PreparedBatches, PreparedObject, ResourcePlan,
    gc_gpu_cache_if_needed, refresh_stats,
};
use crate::renderer::scene_gpu::{light_flicker_amplitudes, load_light_gobos};
use crate::renderer::vfx::VfxLiveIo;
use crate::scene::Scene;
use crate::scene::ids::{FixtureSlot, SceneOwner};

fn move_wall_floor_instances(renderer: &mut Renderer, owner: SceneOwner, bi: usize, dst_bi: usize) {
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
}

fn wall_floor_batches(renderer: &Renderer, owner: SceneOwner) -> Vec<(usize, BatchKey, String)> {
    let Some(rt) = renderer.scene_gpu.live_edit.as_ref() else {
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

pub(super) struct WallMaterialChange {
    owner: SceneOwner,
    override_mtrl: Option<String>,
}

pub(super) enum PreparedFixture {
    Material(WallMaterialChange),
    Mount(Box<PreparedObject>),
}

pub(super) fn prepare_fixture(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    plan: &mut ResourcePlan,
    slot: FixtureSlot,
    fixture_id: u32,
    stain: u8,
) -> Result<PreparedFixture> {
    let owner = SceneOwner::Fixture(slot);
    if is_wall_or_floor_slot(slot) {
        let override_mtrl = if fixture_id == 0 {
            None
        } else {
            Some(
                wall_or_floor_category(slot)
                    .and_then(|category| assets.interior_fixture_mtrl(fixture_id, category))
                    .ok_or_else(|| {
                        anyhow::anyhow!("No material for {slot:?} fixture {fixture_id}")
                    })?,
            )
        };
        for (_, base, default) in wall_floor_batches(renderer, owner) {
            let mtrl = override_mtrl.as_ref().unwrap_or(&default);
            if mtrl.is_empty() {
                continue;
            }
            let key = BatchKey {
                mtrl_path: mtrl.clone(),
                ..base
            };
            anyhow::ensure!(
                plan.batches
                    .prepare(renderer, assets, &key, true, default)?,
                "Unavailable fixture material {}",
                key.mtrl_path
            );
        }
        return Ok(PreparedFixture::Material(WallMaterialChange {
            owner,
            override_mtrl,
        }));
    }
    let rt = renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .expect("live editing enabled");
    let built = Scene::build_fixture_mounts(
        assets,
        &rt.light_clips,
        &mut rt.mdl_meta_cache,
        slot,
        fixture_id,
        stain,
        &rt.fixture_mounts,
    )?;
    Ok(PreparedFixture::Mount(Box::new(plan.object(
        renderer,
        assets,
        owner,
        Mat4::IDENTITY,
        built,
        (false, false),
    )?)))
}

pub(super) fn publish_wall_material(
    renderer: &mut Renderer,
    batches: &PreparedBatches,
    plan: WallMaterialChange,
) {
    let WallMaterialChange {
        owner,
        override_mtrl,
    } = plan;
    let candidate_batches = wall_floor_batches(renderer, owner);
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
            .live_edit
            .as_ref()
            .is_some_and(|rt| rt.index.batch_key_to_idx.contains_key(&new_key));

        if exclusive && !key_taken {
            batches.replace_material(renderer, bi, &old_key, &new_key);
        } else {
            let (dst, _) = batches.install(renderer, &new_key);
            move_wall_floor_instances(renderer, owner, bi, dst);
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
    #[cfg(test)]
    super::test_failures::check(super::test_failures::FailurePoint::Rebuild)?;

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

    let prepared_vfx = {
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

    renderer.live_device_status()?;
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

    sync_rebuilt_live_index(
        renderer,
        input,
        scene_diag,
        batch_metas,
        &default_stains,
        &owner_worlds,
        &published_characters,
    );
    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        rt.mdl_meta_cache = scene.mdl_meta_cache;
        rt.light_clips = scene.light_clips;
        rt.fixture_mounts = scene.fixture_mounts;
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

fn sync_rebuilt_live_index(
    renderer: &mut Renderer,
    input: &SceneInput,
    scene_diag: f32,
    batch_metas: Vec<BatchMeta>,
    default_stains: &[Vec<[f32; 3]>],
    owner_worlds: &HashMap<SceneOwner, Mat4>,
    published_characters: &[crate::renderer::character::PublishedCharacterMeta],
) {
    let Some(rt) = renderer.scene_gpu.live_edit.as_mut() else {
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
}
