use std::collections::{HashMap, HashSet};

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::{GPU_CACHE_SOFT_CAP_TEX_BYTES, gc_gpu_cache_if_needed, refresh_stats};
use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::renderer::batches::{BatchBuildInputs, build_prepared_batches};
use crate::renderer::character::{PreparedLiveCharacterActor, PublishedCharacterMeta};
use crate::renderer::dynamic_scene::handles::{BatchMeta, OwnerGpuHandle, recompute_handle_aabb};
use crate::renderer::gpu_cache::EnvSlicePlan;
use crate::renderer::scene_gpu::{light_flicker_amplitudes, load_light_gobos};
use crate::renderer::types::PreparedBatch;
use crate::renderer::vfx::{PreparedVfxInstances, VfxLiveIo};
use crate::scene::{OwnerTag, Scene};

struct RebuiltScenePayload {
    scene: Scene,
    cubemaps: Option<(
        ID3D11ShaderResourceView,
        ID3D11ShaderResourceView,
        EnvSlicePlan,
    )>,
    batches: Vec<PreparedBatch>,
    light_gobo_srvs: Vec<Option<ID3D11ShaderResourceView>>,
    animated_batch_instances: Vec<(usize, usize)>,
    animated_batches: Vec<usize>,
    animated_lights: Vec<usize>,
    light_flicker_amp: Vec<f32>,
    light_alive: Vec<bool>,
    owner_worlds: HashMap<OwnerTag, Mat4>,
    prepared_vfx: PreparedVfxInstances,
    prepared_characters: Vec<PreparedLiveCharacterActor>,
    scene_diag: f32,
    batch_metas: Vec<BatchMeta>,
    default_stains: Vec<Vec<[f32; 3]>>,
}

pub(in crate::dynamic_scene) fn replace_scene(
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
            renderer.states.copy_env_location_cs.as_ref(),
        )?)
    } else {
        None
    };
    #[cfg(any(test, feature = "test-hooks"))]
    crate::renderer::dynamic_scene::test_failures::check(
        crate::renderer::dynamic_scene::test_failures::FailurePoint::Rebuild,
    )?;

    let water_refl_bc = renderer.ssr.water_refl_vs_bytecode.clone();
    let water_caustics_bc = renderer.water_caustics.prism_vs_bytecode().to_vec();

    pre_upload_vram_gc(renderer, &scene);

    let (mut batches, initial_meta, light_gobo_srvs) = {
        let rt = renderer
            .scene_gpu
            .dynamic_scene
            .as_mut()
            .expect("dynamic_scene active");
        let mut meta = Vec::new();
        let build = build_prepared_batches(
            &device,
            assets,
            &mut renderer.shaders,
            &mut rt.gpu,
            &scene,
            BatchBuildInputs {
                water_vs: (&water_refl_bc, &water_caustics_bc),
                scene_prefetch: None,
                meta_out: Some(&mut meta),
            },
        )?;
        let gobos = load_light_gobos(&device, assets, &mut rt.gpu, &scene);
        (build.batches, meta, gobos)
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
    commit_rebuilt_scene(
        renderer,
        assets,
        RebuiltScenePayload {
            scene,
            cubemaps,
            batches,
            light_gobo_srvs,
            animated_batch_instances,
            animated_batches,
            animated_lights,
            light_flicker_amp,
            light_alive,
            owner_worlds,
            prepared_vfx,
            prepared_characters,
            scene_diag,
            batch_metas,
            default_stains,
        },
    );
    Ok(())
}

fn commit_rebuilt_scene(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    payload: RebuiltScenePayload,
) {
    let RebuiltScenePayload {
        scene,
        cubemaps,
        batches,
        light_gobo_srvs,
        animated_batch_instances,
        animated_batches,
        animated_lights,
        light_flicker_amp,
        light_alive,
        owner_worlds,
        prepared_vfx,
        prepared_characters,
        scene_diag,
        batch_metas,
        default_stains,
    } = payload;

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
    renderer.scene_gpu.default_weather_id = scene.env.active.weather_id;
    renderer.scene_gpu.env = scene.env;
    renderer.scene_gpu.weather_catalog = scene.weather_catalog;
    renderer.scene_gpu.bounds_min = scene.bounds_min;
    renderer.scene_gpu.bounds_max = scene.bounds_max;
    renderer.scene_gpu.territory_id = scene.territory_id;
    renderer.scene_gpu.cached_dir_shadow = None;
    renderer.scene_gpu.last_sgb_anim_eval = None;
    renderer.scene_gpu.shadow_changes.clear();
    renderer.scene_gpu.bump_motion_epoch(true);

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

    assets.trim_raw_cache(256);
    assets.clear_mdl_staging();
    assets.cap_reader_pool(8);
    renderer.omni_shadows.reset_all();
    renderer.scratch.invalidate_buckets();
    renderer.scene_gpu.hiz.invalidate();
    renderer.post.reset_history();
    renderer.gtao.reset_history();
    renderer.history.reset_view();
    gc_gpu_cache_if_needed(renderer, GPU_CACHE_SOFT_CAP_TEX_BYTES);
    refresh_stats(renderer);
}

fn pre_upload_vram_gc(renderer: &mut Renderer, next_scene: &Scene) {
    let soft_budget = GPU_CACHE_SOFT_CAP_TEX_BYTES / 2;
    let Some(rt) = renderer.scene_gpu.dynamic_scene.as_ref() else {
        return;
    };
    if rt.gpu.total_tex_bytes <= soft_budget {
        return;
    }

    let mut active_mdls: HashSet<String> =
        next_scene.prefetch_manifest.mdls.iter().cloned().collect();
    let mut active_mtrls: HashSet<(String, bool, bool)> = HashSet::new();
    let mut active_texs: HashSet<String> = HashSet::new();
    for light in &next_scene.point_lights {
        if let Some(path) = &light.texture_path {
            active_texs.insert(path.clone());
        }
    }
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
            .gc_unreferenced(&mdl_refs, &mtrl_refs, &tex_refs, soft_budget);
    }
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
    crate::renderer::dynamic_scene::register_character_handles(&mut rt.index, published_characters);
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
