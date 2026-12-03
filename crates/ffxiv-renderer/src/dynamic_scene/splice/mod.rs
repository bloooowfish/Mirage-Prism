mod owner_patch;
mod replace;
mod transaction;
mod vram_gc;

pub(super) use self::owner_patch::{remove_owner, remove_owners_batch};
pub(super) use self::replace::replace_scene;
pub use self::transaction::{
    DynamicSceneTransaction, OwnerPatchPrepareSpec, PreparedMaterialSwap, PreparedOwnerPatch,
};
pub(super) use self::vram_gc::gc_gpu_cache_if_needed;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::renderer::Renderer;
use crate::renderer::batches::compile::{PreparedBatchCompileSpec, compile_prepared_batch};
use crate::renderer::gpu_cache::{GpuMaterial, GpuModel};
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::{BatchInstance, PreparedBatch};

/// Soft VRAM texture cache cap (256 MiB) for path-based LRU GC during dynamic scene edits.
pub(super) const GPU_CACHE_SOFT_CAP_TEX_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct SingleBatchSpec<'a> {
    pub(super) device: &'a ID3D11Device,
    pub(super) shaders: &'a mut ShaderCache,
    pub(super) mdl: &'a GpuModel,
    pub(super) mesh_idx: usize,
    pub(super) mat: GpuMaterial,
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
        water_refl_vs_bc,
        water_caustics_vs_bc,
    } = spec;
    #[cfg(any(test, feature = "test-hooks"))]
    super::test_failures::check(super::test_failures::FailurePoint::BatchLayout)?;
    compile_prepared_batch(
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
        None,
    )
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
    renderer.mark_static_dirty();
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
