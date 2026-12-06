mod bind_cache;
mod cb_slots;
pub(crate) mod compile;
mod group;
pub(crate) mod group_fill;
#[cfg(test)]
pub(crate) mod instance_pack;
#[cfg(not(test))]
mod instance_pack;
mod opaque_cull;
mod opaque_forward;
mod prepass;
mod transparent_sort;
mod water_lightshaft;

use std::collections::HashMap;

use anyhow::Result;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use self::compile::{PreparedBatchCompileSpec, compile_prepared_batch};
use self::group::{GroupedSceneItems, RawBatchKey, group_scene_draw_items};
use super::types::{BatchInstance, PreparedBatch};
use crate::assets::GameAssets;
use crate::renderer::gpu_cache::{GpuCache, SceneAssetPrefetch};
use crate::renderer::profiler::{BatchLoadBreakdown, StageClock};
use crate::renderer::shaders::ShaderCache;
use crate::scene::Scene;

pub(crate) use bind_cache::{apply_cb_stage_bindings, bind_vertex_buffers_raw, with_raw_com_slice};
#[cfg(test)]
pub(crate) use cb_slots::{CbBindOp, next_cb_bind_op};
pub(crate) use cb_slots::{CbSlotState, CbStageBindings};
#[cfg(test)]
pub(crate) use group::KeyGrouper;
pub(super) use opaque_cull::OpaqueCullChunk;
pub(super) use transparent_sort::TransparentScratch;
pub(crate) use water_lightshaft::{
    WaterCausticsDrawArgs, WaterSsrDrawArgs, WaterVisibleSet, draw_water_caustics_geometry,
    draw_water_ssr_geometry,
};

#[derive(Clone, Copy)]
pub(super) struct VisibleBatchSpan {
    pub batch_idx: usize,
    pub start: usize,
    pub len: usize,
    pub dist_sq: f32,
    pub chunk_start: u32,
    pub chunk_count: u32,
}

pub(super) struct InitialBatchMeta {
    pub(super) key: super::dynamic_scene::BatchKey,
    pub(super) is_bg_change_slot: bool,
    pub(super) default_mtrl_path: String,
    pub(super) texture_paths: Vec<String>,
    pub(super) default_stains: Vec<[f32; 3]>,
}

pub(super) fn compute_enable_dither(
    has_add_data: bool,
    movable: bool,
    clip_distance: f32,
    scene_diag: f32,
) -> bool {
    if !has_add_data && !movable {
        clip_distance >= 1.0
    } else if clip_distance < 1.0 {
        false
    } else {
        let fade_band = (clip_distance * 0.15).clamp(0.5, 3.0);
        clip_distance - fade_band <= scene_diag + 4.0
    }
}

fn instance_needs_dither(inst: &BatchInstance, scene_diag: f32) -> bool {
    if inst.clip_distance < 1.0 {
        return false;
    }
    let fade_band = (inst.clip_distance * 0.15).clamp(0.5, 3.0);
    // Dither clip only discards when distance exceeds `clip_distance - fade_band`.
    // Inside a bounded scene whose diagonal is strictly below that threshold,
    // `m_DitherAlpha` stays 1.0 everywhere, so the non-dither PS is bit-identical
    // while preserving hardware Early-Z, depth prepass, and depth-only shadows.
    inst.clip_distance - fade_band <= scene_diag + 4.0
}

/// Per-scene inputs of [`build_prepared_batches`] besides the device and caches.
pub(crate) struct BatchBuildInputs<'a> {
    /// Water reflection and caustics VS bytecode, for input layouts.
    pub water_vs: (&'a [u8], &'a [u8]),
    /// Background decode adopted after models are loaded and draw items grouped.
    pub scene_prefetch: Option<&'a SceneAssetPrefetch>,
    /// Receives the dynamic scene's initial batch metadata when set.
    pub meta_out: Option<&'a mut Vec<InitialBatchMeta>>,
}

/// Output of [`build_prepared_batches`].
pub(crate) struct PreparedBatchBuild {
    pub batches: Vec<PreparedBatch>,
    pub total_triangles: usize,
    pub timings: BatchLoadBreakdown,
}

fn push_initial_batch_meta(
    out: &mut Vec<InitialBatchMeta>,
    scene: &Scene,
    grouped_default_stains: &mut HashMap<RawBatchKey, Vec<[f32; 3]>>,
    key: super::dynamic_scene::BatchKey,
    material_index: u16,
    texture_paths: Vec<String>,
) {
    let slot = usize::from(material_index);
    let mdl_meta = scene.mdl_meta(&key.mdl_path);
    let is_bg_change_slot =
        mdl_meta.is_some_and(|m| usize::from(m.bg_change_material_index) == slot);
    let default_mtrl_path = mdl_meta
        .and_then(|m| m.material_paths.get(slot))
        .cloned()
        .unwrap_or_default();
    let default_stains = grouped_default_stains
        .remove(&(key.mtrl_path.clone(), key.mdl_path.clone(), key.mesh_idx))
        .unwrap_or_default();
    out.push(InitialBatchMeta {
        key,
        is_bg_change_slot,
        default_mtrl_path,
        texture_paths,
        default_stains,
    });
}

pub(super) fn build_prepared_batches(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    gpu: &mut GpuCache,
    scene: &Scene,
    inputs: BatchBuildInputs<'_>,
) -> Result<PreparedBatchBuild> {
    let BatchBuildInputs {
        water_vs: (water_refl_vs_bc, water_caustics_vs_bc),
        scene_prefetch,
        mut meta_out,
    } = inputs;
    let collect_meta = meta_out.is_some();
    let mut timings = BatchLoadBreakdown::default();
    let GroupedSceneItems {
        grouped,
        mut default_stains,
    } = group_scene_draw_items(device, assets, gpu, scene, collect_meta, &mut timings)?;
    // Model loading and grouping never read the decode, so it keeps running in the background
    // until materials are needed.
    let mut wait_clock = StageClock::start();
    gpu.adopt_scene_prefetch(shaders, scene_prefetch.and_then(SceneAssetPrefetch::take));
    timings.prefetch_wait_ms = wait_clock.lap();

    let scene_diag = if scene.bounds_min.is_finite() && scene.bounds_max.is_finite() {
        (scene.bounds_max - scene.bounds_min).length()
    } else {
        f32::INFINITY
    };
    gpu.ensure_scene_materials_prefetched(
        device,
        assets,
        shaders,
        &scene.prefetch_manifest.mtrls,
        &mut timings,
    )?;
    let mut compile_clock = StageClock::start();
    let mut ps_discard_cache: HashMap<(String, u32), Option<u32>> = HashMap::new();
    let mut mtrl_has_add_cache: HashMap<String, bool> = HashMap::new();
    let mut batches = Vec::with_capacity(grouped.len());
    let mut total_triangles = 0usize;
    for ((mtrl_path, mdl_path, mesh_idx), mut instances) in grouped {
        let movable = instances.iter().any(|i| !i.anim_chain.is_empty());
        let has_add_data = *mtrl_has_add_cache
            .entry(mtrl_path.clone())
            .or_insert_with(|| gpu.material_has_additional_data(assets, &mtrl_path));
        // Preserve `build_bg_scene_overrides` entry (detail maps) when `!has_add_data && !movable`;
        // otherwise drop unused dither-clip PS variants when no instance can enter the fade band.
        let enable_dither = if !has_add_data && !movable {
            instances.iter().any(|i| i.clip_distance >= 1.0)
        } else {
            instances
                .iter()
                .any(|i| instance_needs_dither(i, scene_diag))
        };
        let Some(mat) = gpu
            .get_or_load_material_variant(
                device,
                assets,
                shaders,
                &mtrl_path,
                enable_dither,
                movable,
            )?
            .cloned()
        else {
            continue;
        };
        if mat.is_lightshaft {
            for inst in &mut instances {
                inst.aabb_min -= Vec3::splat(4.5);
                inst.aabb_max += Vec3::splat(4.5);
            }
        }
        let mdl = &gpu.models[&mdl_path];
        let mesh = &mdl.meshes[mesh_idx];
        let material_index = mesh.material_index;
        let index_count = mesh.index_count;
        let texture_paths = if collect_meta {
            mat.texture_paths.clone()
        } else {
            Vec::new()
        };
        let batch = compile_prepared_batch(
            PreparedBatchCompileSpec {
                device,
                shaders,
                mdl,
                mesh_idx,
                mat,
                water_refl_vs_bc,
                water_caustics_vs_bc,
            },
            instances,
            Some(&mut ps_discard_cache),
        )?;
        if let Some(out) = meta_out.as_deref_mut() {
            push_initial_batch_meta(
                out,
                scene,
                &mut default_stains,
                super::dynamic_scene::BatchKey {
                    mtrl_path,
                    mdl_path,
                    mesh_idx,
                    enable_dither,
                    movable,
                },
                material_index,
                texture_paths,
            );
        }
        total_triangles += (index_count as usize / 3) * batch.instances.len();
        batches.push(batch);
    }
    timings.compile_ms += compile_clock.lap();
    Ok(PreparedBatchBuild {
        batches,
        total_triangles,
        timings,
    })
}
