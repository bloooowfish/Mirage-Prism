use std::collections::HashMap;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::renderer::d3d_helpers::dxbc_ps_discard_count;
use crate::renderer::dynamic_scene::handles::recompute_batch_bounds;
use crate::renderer::gpu_cache::{CbRole, GpuMaterial, GpuModel, MaterialPassBinding, SysTexRole};
use crate::renderer::omni_shadow::local_shadow_two_sided;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::{BatchInstance, DiscardMode, PreparedBatch, PreparedSubPass};

pub(crate) struct PreparedBatchCompileSpec<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) shaders: &'a mut ShaderCache,
    pub(crate) mdl: &'a GpuModel,
    pub(crate) mesh_idx: usize,
    pub(crate) mat: GpuMaterial,
    pub(crate) water_refl_vs_bc: &'a [u8],
    pub(crate) water_caustics_vs_bc: &'a [u8],
}

pub(crate) fn build_prepared_subpass(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
    shpk_path: &str,
    elements: &[crate::assets::mdl::RawVertexElement],
    binding: MaterialPassBinding,
) -> Result<PreparedSubPass> {
    let layout =
        shaders.get_or_create_input_layout(device, shpk_path, binding.vs_index, elements)?;
    Ok(PreparedSubPass {
        layout,
        vs: binding.vs,
        ps: binding.ps,
        vs_sys_srvs: binding.vs_sys_srvs,
        sys_tex_slots: binding.sys_tex_slots,
        sys_sampler_slots: binding.sys_sampler_slots,
        ps_srvs: binding.ps_srvs,
        max_srv_slot: binding.max_srv_slot,
        ps_samplers: binding.ps_samplers,
        ps_sampler_uv_modes: binding.ps_sampler_uv_modes,
        max_sampler_slot: binding.max_sampler_slot,
        vs_cbs: binding.vs_cbs,
        ps_cbs: binding.ps_cbs,
    })
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) fn classify_discard_mode(
    ps_discard_count: Option<u32>,
    has_dither_sys_tex: bool,
    non_dither_discard_count: Option<Option<u32>>,
) -> DiscardMode {
    match ps_discard_count {
        Some(0) => DiscardMode::None,
        Some(1) if has_dither_sys_tex && non_dither_discard_count == Some(Some(0)) => {
            DiscardMode::DitherOnly
        }
        _ => DiscardMode::Always,
    }
}

fn cached_ps_discard_count(
    shaders: &mut ShaderCache,
    cache: &mut Option<&mut HashMap<(String, u32), Option<u32>>>,
    shpk_path: &str,
    ps_index: u32,
) -> Option<u32> {
    let lookup = |s: &mut ShaderCache| {
        s.get_shpk(shpk_path)
            .and_then(|pkg| pkg.pixel_shaders.bytecode(ps_index as usize))
            .and_then(dxbc_ps_discard_count)
    };
    if let Some(map) = cache.as_deref_mut() {
        *map.entry((shpk_path.to_owned(), ps_index))
            .or_insert_with(|| lookup(shaders))
    } else {
        lookup(shaders)
    }
}

pub(crate) fn compile_prepared_batch(
    spec: PreparedBatchCompileSpec<'_>,
    instances: Vec<BatchInstance>,
    mut ps_discard_cache: Option<&mut HashMap<(String, u32), Option<u32>>>,
) -> Result<PreparedBatch> {
    let PreparedBatchCompileSpec {
        device,
        shaders,
        mdl,
        mesh_idx,
        mat,
        water_refl_vs_bc,
        water_caustics_vs_bc,
    } = spec;
    let mesh = &mdl.meshes[mesh_idx];
    let layout =
        shaders.get_or_create_input_layout(device, &mat.shpk_path, mat.vs_index, &mesh.elements)?;
    let shadow_layout = shaders.get_or_create_shadow_input_layout(device, &mesh.elements)?;
    let ps_discard_count =
        cached_ps_discard_count(shaders, &mut ps_discard_cache, &mat.shpk_path, mat.ps_index);
    let has_dither_sys_tex = mat
        .sys_tex_slots
        .iter()
        .any(|&(_, role)| role == SysTexRole::Dither);
    let non_dither_discard_count = if ps_discard_count == Some(1) && has_dither_sys_tex {
        mat.non_dither_ps_index.map(|nd_ps| {
            cached_ps_discard_count(shaders, &mut ps_discard_cache, &mat.shpk_path, nd_ps)
        })
    } else {
        None
    };
    let discard_mode = classify_discard_mode(
        ps_discard_count,
        has_dither_sys_tex,
        non_dither_discard_count,
    );
    let uses_discard = discard_mode != DiscardMode::None;
    let pipeline_sort_key = (
        fnv1a_64(mat.shpk_path.as_bytes()),
        mat.vs_index,
        mat.ps_index,
        fnv1a_64(
            mat.texture_paths
                .first()
                .map_or("", String::as_str)
                .as_bytes(),
        ),
    );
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
        discard_mode,
        uses_discard,
        pipeline_sort_key,
        is_transparent: mat.is_transparent,
        is_water: mat.is_water,
        is_lightshaft: mat.is_lightshaft,
        directional_shaft: mat.is_lightshaft && mat.vs_index == 1,
        is_decal: mat.is_decal,
        uses_prev_instancing,
        caustics_refract_rgb: mat.caustics_refract_rgb,
        decal_param: mat.decal_param,
        decal_mat0: mat.decal_mat0,
        decal_mat1: mat.decal_mat1,
        vs_sys_srvs: mat.vs_sys_srvs,
        sys_tex_slots: mat.sys_tex_slots,
        sys_sampler_slots: mat.sys_sampler_slots,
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
        batch_aabb_min: glam::Vec3::ZERO,
        batch_aabb_max: glam::Vec3::ZERO,
        any_always_visible: false,
        any_unbounded: false,
        instances,
    };
    recompute_batch_bounds(&mut batch);
    Ok(batch)
}
