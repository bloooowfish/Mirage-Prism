mod prepass;
#[path = "transparent_sort.rs"]
mod transparent_sort;
use std::collections::BTreeMap;
use transparent_sort::{
    MAX_INSTANCES_PER_DRAW, VisibleInstance, consecutive_batches, sort_back_to_front,
};

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::Renderer;
use super::culling::{Frustum, HiZOcclusion, dist_sq_point_to_aabb, transform_aabb};
use super::d3d_helpers::{dxbc_ps_output_count, dxbc_ps_uses_discard, update_dynamic_buffer};
use super::params::{pack_caustics_material_param, pack_decal_parameter_ex};
use super::types::{
    BatchInstance, BatchPass, PreparedBatch, PreparedSubPass, RenderOptions,
    encode_instance_sky_vis,
};
use crate::assets::GameAssets;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::gpu_cache::{CbRole, GpuCache, MaterialPassBinding, SysTexRole, VsSrvRole};
use crate::renderer::shaders::ShaderCache;
use crate::renderer::ssr::pack_water_instance_matrix;
use crate::scene::Scene;

#[derive(Clone, Copy)]
pub(super) struct VisibleBatchSpan {
    pub batch_idx: usize,
    pub start: usize,
    pub len: usize,
    pub dist_sq: f32,
}

#[derive(Default)]
struct PipelineBindCache {
    rs_ptr: usize,
    layout_ptr: usize,
    vs_ptr: usize,
    ps_ptr: usize,
    vb_key: (usize, [u32; 3], [u32; 3]),
    ib_ptr: usize,
}

#[expect(
    clippy::too_many_lines,
    reason = "remediation: split the legacy D3D11 pass and binding ownership"
)]
pub(super) fn build_prepared_batches(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    gpu: &mut GpuCache,
    scene: &Scene,
    water_refl_vs_bc: &[u8],
    water_caustics_vs_bc: &[u8],
) -> Result<(Vec<PreparedBatch>, usize)> {
    type BatchKey = (String, String, usize);
    let mut grouped: BTreeMap<BatchKey, Vec<BatchInstance>> = BTreeMap::new();
    for item in &scene.draw_items {
        let model = gpu.get_or_load_model(device, assets, &item.mdl_path)?;
        let mesh_metas: Vec<(usize, u16)> = model
            .meshes
            .iter()
            .enumerate()
            .map(|(mi, m)| (mi, m.material_index))
            .collect();
        let meta = scene.mdl_meta(&item.mdl_path);
        let local_bounds = if let Some(m) = meta
            && m.bounds_min.is_finite()
            && m.bounds_max.is_finite()
            && (m.bounds_max - m.bounds_min).length_squared() >= 1e-4
        {
            Some((m.bounds_min, m.bounds_max))
        } else {
            None
        };
        let (aabb_min, aabb_max, always_visible) = if let Some((lmin, lmax)) = local_bounds {
            let (bmin, bmax) = transform_aabb(lmin, lmax, item.world, 0.15);
            (bmin, bmax, !bmin.is_finite() || !bmax.is_finite())
        } else {
            (Vec3::splat(-10000.0), Vec3::splat(10000.0), true)
        };
        for (mi, mat_idx) in mesh_metas {
            let Some(mtrl_path) = scene.resolved_material_path(item, usize::from(mat_idx)) else {
                continue;
            };
            if mtrl_path.is_empty() {
                continue;
            }
            grouped
                .entry((mtrl_path, item.mdl_path.clone(), mi))
                .or_default()
                .push(BatchInstance {
                    world: item.world,
                    prev_world: item.world,
                    root_world: item.root_world,
                    stain_linear: item.stain_linear,
                    is_furniture: item.is_furniture,
                    owner_furniture_id: item.owner_furniture_id,
                    is_chandelier: item.is_chandelier,
                    cast_dir_shadow: item.cast_dir_shadow,
                    cast_omni_shadow: item.cast_omni_shadow,
                    clip_distance: item.clip_distance,
                    emissive_enabled: item.emissive_enabled,
                    base_emissive_enabled: item.emissive_enabled,
                    emissive_override: item.emissive_override,
                    base_visible: item.base_visible,
                    visible: item.visible,
                    local_bounds,
                    aabb_min,
                    aabb_max,
                    always_visible,
                    is_animated: !item.anim_chain.is_empty(),
                    anim_seed: item.anim_seed,
                    anim_chain: item.anim_chain.clone(),
                });
        }
    }

    let mut batches = Vec::with_capacity(grouped.len());
    let mut total_triangles = 0usize;
    for ((mtrl_path, mdl_path, mesh_idx), mut instances) in grouped {
        let enable_dither = instances.iter().any(|i| i.clip_distance >= 1.0);
        let movable = instances.iter().any(|i| !i.anim_chain.is_empty());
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
        let uses_prev_instancing = mat
            .vs_cbs
            .iter()
            .any(|&(_, role)| role == CbRole::PrevInstancing);
        if mat.is_lightshaft {
            for inst in &mut instances {
                inst.aabb_min -= Vec3::splat(4.5);
                inst.aabb_max += Vec3::splat(4.5);
            }
        }
        let mut batch_aabb_min = Vec3::splat(f32::INFINITY);
        let mut batch_aabb_max = Vec3::splat(f32::NEG_INFINITY);
        let mut any_always_visible = false;
        for inst in &instances {
            if inst.always_visible || !inst.anim_chain.is_empty() {
                any_always_visible = true;
            }
            batch_aabb_min = batch_aabb_min.min(inst.aabb_min);
            batch_aabb_max = batch_aabb_max.max(inst.aabb_max);
        }
        if !batch_aabb_min.is_finite() || !batch_aabb_max.is_finite() {
            any_always_visible = true;
            batch_aabb_min = Vec3::splat(-10000.0);
            batch_aabb_max = Vec3::splat(10000.0);
        }

        let vb = gpu.models[&mdl_path].vb.clone();
        let ib = gpu.models[&mdl_path].ib.clone();
        let mesh = &gpu.models[&mdl_path].meshes[mesh_idx];
        let layout = shaders.get_or_create_input_layout(
            device,
            &mat.shpk_path,
            mat.vs_index,
            &mesh.elements,
        )?;
        let shadow_layout = shaders.get_or_create_shadow_input_layout(device, &mesh.elements)?;
        let (ps_rt_count, uses_discard) = shaders
            .get_shpk(&mat.shpk_path)
            .and_then(|pkg| pkg.pixel_shaders.get(mat.ps_index as usize))
            .map(|stage| {
                (
                    dxbc_ps_output_count(&stage.bytecode),
                    dxbc_ps_uses_discard(&stage.bytecode),
                )
            })
            .unwrap_or((0, true));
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
            shaders.get_or_create_water_refl_input_layout(
                device,
                water_refl_vs_bc,
                &mesh.elements,
            )?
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

        total_triangles += (mesh.index_count as usize / 3) * instances.len();
        batches.push(PreparedBatch {
            vb,
            ib,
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
            uses_discard,
            is_transparent: mat.is_transparent,
            is_water: mat.is_water,
            is_lightshaft: mat.is_lightshaft,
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
            batch_aabb_min,
            batch_aabb_max,
            any_always_visible,
            instances,
        });
    }
    Ok((batches, total_triangles))
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group water SSR pass targets, buffers and draw filters"
)]
pub(super) fn draw_water_ssr_geometry(
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    cb_water_inst: &windows::Win32::Graphics::Direct3D11::ID3D11Buffer,
    batches: &[PreparedBatch],
    hiz: &HiZOcclusion,
    active_indices: &mut Vec<usize>,
    rs_cull_back: &windows::Win32::Graphics::Direct3D11::ID3D11RasterizerState,
    rs_cull_none: &windows::Win32::Graphics::Direct3D11::ID3D11RasterizerState,
    frustum: &Frustum,
    cam_pos: Vec3,
    use_hiz: bool,
    view: Mat4,
    show_furniture: bool,
) -> Result<()> {
    for batch in batches {
        let Some(layout) = batch.water_refl_layout.as_ref() else {
            continue;
        };
        if !batch.is_water || batch.mesh_index_count == 0 {
            continue;
        }
        collect_filtered_indices(
            batch,
            frustum,
            hiz,
            cam_pos,
            use_hiz,
            show_furniture,
            active_indices,
        );
        if active_indices.is_empty() {
            continue;
        }
        let rs = if batch.two_sided {
            rs_cull_none
        } else {
            rs_cull_back
        };
        // SAFETY: The reflection input layout matches the mesh. The three VB references, stream strides
        // and byte offsets each contain three entries.
        unsafe {
            ctx.RSSetState(rs);
            ctx.IASetInputLayout(layout);
            let vbs = [
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
            ];
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(batch.vb_strides.as_ptr()),
                Some(batch.vb_offsets.as_ptr()),
            );
            ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
        }
        for &inst_idx in active_indices.iter() {
            let inst_world = batch.instances[inst_idx].world;
            let bytes = pack_water_instance_matrix(view, inst_world);
            update_dynamic_buffer(ctx, cb_water_inst, &bytes)?;
            // SAFETY: The per-instance water matrix has been uploaded to VS slot 2 and the draw uses
            // the range of the currently bound u16 mesh index buffer.
            unsafe {
                ctx.VSSetConstantBuffers(2, Some(&[Some(cb_water_inst.clone())]));
                ctx.DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
            }
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group water caustics pass targets, buffers and draw filters"
)]
pub(super) fn draw_water_caustics_geometry(
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    cb_inst: &windows::Win32::Graphics::Direct3D11::ID3D11Buffer,
    cb_mat: Option<&windows::Win32::Graphics::Direct3D11::ID3D11Buffer>,
    batches: &[PreparedBatch],
    hiz: &HiZOcclusion,
    active_indices: &mut Vec<usize>,
    frustum: &Frustum,
    cam_pos: Vec3,
    use_hiz: bool,
    view: Mat4,
    show_furniture: bool,
) -> Result<usize> {
    let mut draws = 0usize;
    for batch in batches {
        let Some(layout) = batch.water_caustics_layout.as_ref() else {
            continue;
        };
        if !batch.is_water || batch.mesh_index_count == 0 {
            continue;
        }
        collect_filtered_indices(
            batch,
            frustum,
            hiz,
            cam_pos,
            use_hiz,
            show_furniture,
            active_indices,
        );
        if active_indices.is_empty() {
            continue;
        }
        if let Some(mat_cb) = cb_mat {
            let mat_bytes =
                pack_caustics_material_param(batch.caustics_refract_rgb, 0.0085, 0.0045);
            update_dynamic_buffer(ctx, mat_cb, &mat_bytes)?;
        }
        // SAFETY: The caustics layout and all three streams come from this water mesh. The retained u16
        // index buffer supplies its draw range.
        unsafe {
            ctx.IASetInputLayout(layout);
            let vbs = [
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
            ];
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(batch.vb_strides.as_ptr()),
                Some(batch.vb_offsets.as_ptr()),
            );
            ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
        }
        for &inst_idx in active_indices.iter() {
            let inst_world = batch.instances[inst_idx].world;
            let bytes = pack_water_instance_matrix(view, inst_world);
            update_dynamic_buffer(ctx, cb_inst, &bytes)?;
            // SAFETY: The water transform just uploaded corresponds to this instance of the bound
            // caustics mesh.
            unsafe {
                ctx.DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
            }
            draws += 1;
        }
    }
    Ok(draws)
}

fn build_prepared_subpass(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
    shpk_path: &str,
    elements: &[crate::assets::mdl::RawVertexElement],
    b: MaterialPassBinding,
) -> Result<PreparedSubPass> {
    let layout = shaders.get_or_create_input_layout(device, shpk_path, b.vs_index, elements)?;
    Ok(PreparedSubPass {
        layout,
        vs: b.vs,
        ps: b.ps,
        vs_sys_srvs: b.vs_sys_srvs,
        sys_tex_slots: b.sys_tex_slots,
        sys_sampler_slots: b.sys_sampler_slots,
        ps_srvs: b.ps_srvs,
        max_srv_slot: b.max_srv_slot,
        ps_samplers: b.ps_samplers,
        max_sampler_slot: b.max_sampler_slot,
        vs_cbs: b.vs_cbs,
        ps_cbs: b.ps_cbs,
    })
}

fn instance_dither_alpha(cam_pos: Vec3, inst: &BatchInstance) -> f32 {
    if inst.clip_distance >= 1.0 {
        let dist = dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max).sqrt();
        let fade_band = (inst.clip_distance * 0.15).clamp(0.5, 3.0);
        ((inst.clip_distance - dist) / fade_band).clamp(0.01, 1.0)
    } else {
        1.0
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group current-frame instance packing inputs"
)]
fn fill_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    view: Mat4,
    cam_pos: Vec3,
    level_scale: f32,
    sky_vis: f32,
    enable_housing_ssao: bool,
    elapsed_sec: f32,
) {
    scratch.fill(0.0);
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let inst = &instances[inst_idx];
        let mv_t = (view * inst.world).transpose();
        let off = ci * 24;
        scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
        scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
        scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
        scratch[off + 12] =
            encode_instance_sky_vis(sky_vis, inst.is_furniture, enable_housing_ssao);
        scratch[off + 13] = elapsed_sec; // m_WavingAnimTime (`bguvscroll.shpk`)
        scratch[off + 14] = (elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin(); // m_WavingAnimNoize
        scratch[off + 15] = instance_dither_alpha(cam_pos, inst); // m_DitherAlpha
        scratch[off + 16..off + 19].copy_from_slice(&inst.stain_linear);
        scratch[off + 19] = if !inst.emissive_enabled {
            0.0
        } else if inst.is_chandelier {
            level_scale
        } else {
            1.0
        };
        scratch[off + 20..off + 24].copy_from_slice(&inst.emissive_override);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group previous-frame instance packing inputs"
)]
fn fill_prev_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    prev_view: Mat4,
    cam_pos: Vec3,
    sky_vis: f32,
    enable_housing_ssao: bool,
    prev_elapsed_sec: f32,
) {
    scratch.fill(0.0);
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let inst = &instances[inst_idx];
        let mv_prev_t = (prev_view * inst.prev_world).transpose();
        let off = ci * 16;
        scratch[off..off + 4].copy_from_slice(&mv_prev_t.x_axis.to_array());
        scratch[off + 4..off + 8].copy_from_slice(&mv_prev_t.y_axis.to_array());
        scratch[off + 8..off + 12].copy_from_slice(&mv_prev_t.z_axis.to_array());
        scratch[off + 12] =
            encode_instance_sky_vis(sky_vis, inst.is_furniture, enable_housing_ssao);
        scratch[off + 13] = prev_elapsed_sec;
        scratch[off + 14] = (prev_elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin();
        scratch[off + 15] = instance_dither_alpha(cam_pos, inst);
    }
}

fn collect_filtered_indices(
    batch: &PreparedBatch,
    frustum: &Frustum,
    hiz: &HiZOcclusion,
    cam_pos: Vec3,
    use_hiz: bool,
    show_furniture: bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    if !batch.any_always_visible {
        if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
            return;
        }
        if use_hiz && hiz.is_aabb_occluded(batch.batch_aabb_min, batch.batch_aabb_max, cam_pos) {
            return;
        }
    }
    for (i, inst) in batch.instances.iter().enumerate() {
        if !inst.visible || (!show_furniture && inst.is_furniture) {
            continue;
        }
        if inst.clip_distance >= 1.0
            && dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
                > inst.clip_distance * inst.clip_distance
        {
            continue;
        }
        if !inst.always_visible {
            if !frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                continue;
            }
            if use_hiz
                && !inst.is_animated
                && hiz.is_aabb_occluded(inst.aabb_min, inst.aabb_max, cam_pos)
            {
                continue;
            }
        }
        out.push(i);
    }
}

impl Renderer {
    fn resolve_batch_cb(&self, batch: &PreparedBatch, role: CbRole) -> Option<ID3D11Buffer> {
        match role {
            CbRole::Camera => Some(self.scratch.cb_camera.clone()),
            CbRole::Instancing => Some(self.scratch.cb_instancing.clone()),
            CbRole::PrevInstancing => Some(self.scratch.cb_prev_instancing.clone()),
            CbRole::Material => Some(batch.material_cb.clone()),
            CbRole::PbrCommon => Some(self.scratch.cb_pbr_common.clone()),
            CbRole::Wetness => Some(self.scratch.cb_wetness.clone()),
            CbRole::WavingParam => Some(self.scratch.cb_waving.clone()),
            CbRole::PrevWavingParam => Some(self.scratch.cb_prev_waving.clone()),
            CbRole::DecalParam => Some(self.scratch.cb_decal.clone()),
            CbRole::Common => Some(self.scratch.cb_common.clone()),
            CbRole::AmbientParam => Some(self.scratch.cb_ambient_single.clone()),
            CbRole::AmbientExtra => Some(self.scratch.cb_ambient_extra_water.clone()),
            CbRole::WaterParam => Some(self.scratch.cb_water.clone()),
            CbRole::LightShaftParam => Some(self.scratch.cb_lightshaft_param.clone()),
            CbRole::LightShaftInst => Some(self.scratch.cb_lightshaft_inst.clone()),
            CbRole::Zero => Some(self.scratch.cb_pbr_zero.clone()),
        }
    }

    pub(super) fn bind_vs_sys_srvs(&self, vs_sys_srvs: &[(u32, VsSrvRole)]) {
        if vs_sys_srvs.is_empty() {
            return;
        }
        let mut srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let mut max_slot = 0u32;
        for &(slot, role) in vs_sys_srvs {
            if (slot as usize) < srvs.len() {
                let srv = match role {
                    VsSrvRole::JointMatrixArray | VsSrvRole::JointMatrixArrayPrev => {
                        self.states.srv_joint_identity.clone()
                    }
                };
                srvs[slot as usize] = Some(srv);
                max_slot = max_slot.max(slot + 1);
            }
        }
        if max_slot > 0 {
            // SAFETY: Only joint-palette slots within the four-entry SRV table contribute to the bound
            // prefix.
            unsafe {
                self.gpu
                    .ctx
                    .VSSetShaderResources(0, Some(&srvs[..max_slot as usize]));
            }
        }
    }

    pub(super) fn bind_batch_vs_cbs(&self, batch: &PreparedBatch) {
        let mut vs_cbs_arr: [Option<ID3D11Buffer>; 8] = Default::default();
        let mut max_vs_cb = 0u32;
        for &(slot, role) in &batch.vs_cbs {
            if (slot as usize) < 8 {
                vs_cbs_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_vs_cb = max_vs_cb.max(slot + 1);
            }
        }
        if max_vs_cb > 0 {
            // SAFETY: Only VS slots below eight contribute to max_vs_cb; the matching prefix owns the
            // resolved constant buffers.
            unsafe {
                self.gpu
                    .ctx
                    .VSSetConstantBuffers(0, Some(&vs_cbs_arr[..max_vs_cb as usize]));
            }
        }
        self.bind_vs_sys_srvs(&batch.vs_sys_srvs);
    }

    pub(super) fn bind_batch_cbs(&self, batch: &PreparedBatch) {
        self.bind_batch_vs_cbs(batch);

        let mut ps_cbs_arr: [Option<ID3D11Buffer>; 8] = Default::default();
        let mut max_ps_cb = 0u32;
        for &(slot, role) in &batch.ps_cbs {
            if (slot as usize) < 8 {
                ps_cbs_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_ps_cb = max_ps_cb.max(slot + 1);
            }
        }
        if max_ps_cb > 0 {
            // SAFETY: The pixel-stage constant-buffer array is populated from validated slot numbers
            // and its prefix ends at the highest populated slot.
            unsafe {
                self.gpu
                    .ctx
                    .PSSetConstantBuffers(0, Some(&ps_cbs_arr[..max_ps_cb as usize]));
            }
        }
    }

    fn resolve_sys_srv(&self, role: SysTexRole) -> ID3D11ShaderResourceView {
        match role {
            SysTexRole::Depth => self.gpu.targets.depth_copy_srv.clone(),
            SysTexRole::VPosition => self.gpu.targets.view_pos_srv.clone(),
            SysTexRole::LightDiffuse => {
                if self.gpu.bank1_active {
                    self.gpu.bank1.light_diff_srv.clone()
                } else {
                    self.gpu.targets.light_diff_srv.clone()
                }
            }
            SysTexRole::LightSpecular => {
                if self.gpu.bank1_active {
                    self.gpu.bank1.light_spec_srv.clone()
                } else {
                    self.gpu.targets.light_spec_srv.clone()
                }
            }
            SysTexRole::ReflectionArray => self.scene_gpu.reflection_srv.clone(),
            SysTexRole::ReflectionCube => self.scene_gpu.reflection_cube_srv.clone(),
            SysTexRole::WaterReflectionMap => self.ssr.water_reflection_srv().clone(),
            SysTexRole::RefractionMap => self.gpu.targets.hdr_copy_srv.clone(),
            SysTexRole::Caustics3D => self.states.sys_tex.caustics_3d.clone(),
            SysTexRole::Caustics02 => self.states.sys_tex.caustics02.clone(),
            SysTexRole::WaterFresnel => self.states.sys_tex.fresnel.clone(),
            SysTexRole::WaterDistortion => self.states.sys_tex.distortion.clone(),
            SysTexRole::WaterNoise => self.states.sys_tex.noise.clone(),
            SysTexRole::Dither => self.states.sys_tex.dither.clone(),
            SysTexRole::BlueNoise => self
                .states
                .sys_tex
                .blue_noise_for_frame(self.history.frame_index)
                .clone(),
            SysTexRole::SssKernel => self.states.sys_tex.sss_kernel.clone(),
        }
    }

    fn resolve_sys_sampler(&self, role: SysTexRole) -> ID3D11SamplerState {
        match role {
            SysTexRole::Depth
            | SysTexRole::VPosition
            | SysTexRole::LightDiffuse
            | SysTexRole::LightSpecular => self.states.point_clamp.clone(),
            SysTexRole::ReflectionArray
            | SysTexRole::ReflectionCube
            | SysTexRole::WaterReflectionMap
            | SysTexRole::RefractionMap
            | SysTexRole::WaterFresnel
            | SysTexRole::SssKernel => self.states.linear_clamp.clone(),
            SysTexRole::Caustics3D
            | SysTexRole::Caustics02
            | SysTexRole::WaterDistortion
            | SysTexRole::WaterNoise => self.states.linear_wrap.clone(),
            SysTexRole::Dither | SysTexRole::BlueNoise => self.states.point_wrap.clone(),
        }
    }

    fn prepare_batch_pipeline_cached(
        &self,
        batch: &PreparedBatch,
        options: RenderOptions,
        bind_ps: bool,
        cache: &mut PipelineBindCache,
    ) {
        let rs = if options.debug_mode == 7 {
            &self.states.raster.wireframe
        } else if batch.two_sided {
            &self.states.raster.cull_none
        } else {
            &self.states.raster.cull_back
        };

        let rs_ptr = rs.as_raw() as usize;
        let layout_ptr = batch.layout.as_raw() as usize;
        let vs_ptr = batch.vs.as_raw() as usize;
        let ps_ptr = if bind_ps {
            batch.ps.as_raw() as usize
        } else {
            0
        };
        let vb_key = (
            batch.vb.as_raw() as usize,
            batch.vb_offsets,
            batch.vb_strides,
        );
        let ib_ptr = batch.ib.as_raw() as usize;

        // SAFETY: The batch retains its VS, PS, layout, u16 index buffer and all three vertex streams.
        // Its stride and offset arrays each match the stream count.
        unsafe {
            if cache.rs_ptr != rs_ptr {
                self.gpu.ctx.RSSetState(rs);
                cache.rs_ptr = rs_ptr;
            }
            if cache.layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(&batch.layout);
                cache.layout_ptr = layout_ptr;
            }
            if cache.vb_key != vb_key {
                let vbs = [
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                ];
                self.gpu.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                cache.vb_key = vb_key;
            }
            if cache.ib_ptr != ib_ptr {
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                cache.ib_ptr = ib_ptr;
            }
            if cache.vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(&batch.vs, None);
                cache.vs_ptr = vs_ptr;
            }
            if bind_ps && cache.ps_ptr != ps_ptr {
                self.gpu.ctx.PSSetShader(&batch.ps, None);
                cache.ps_ptr = ps_ptr;
            }
        }

        if bind_ps {
            self.bind_batch_cbs(batch);
        } else {
            self.bind_batch_vs_cbs(batch);
        }
    }

    pub(super) fn has_visible_forward_batches(
        &self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
        kind: &str,
    ) -> bool {
        for batch in &self.scene_gpu.batches {
            if batch.mesh_index_count == 0 {
                continue;
            }
            let matches = match kind {
                "water" => batch.is_water,
                "transparent" => batch.is_transparent && !batch.is_water && !batch.is_lightshaft,
                "lightshaft" => batch.is_lightshaft,
                "decal" => batch.is_decal,
                _ => false,
            };
            if !matches {
                continue;
            }
            if !batch.any_always_visible {
                if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                    continue;
                }
                if use_hiz
                    && self.scene_gpu.hiz.is_aabb_occluded(
                        batch.batch_aabb_min,
                        batch.batch_aabb_max,
                        cam_pos,
                    )
                {
                    continue;
                }
            }
            for inst in &batch.instances {
                if !inst.visible || (!show_furniture && inst.is_furniture) {
                    continue;
                }
                if inst.always_visible
                    || (frustum.intersects_aabb(inst.aabb_min, inst.aabb_max)
                        && (!use_hiz
                            || inst.is_animated
                            || !self.scene_gpu.hiz.is_aabb_occluded(
                                inst.aabb_min,
                                inst.aabb_max,
                                cam_pos,
                            )))
                {
                    return true;
                }
            }
        }
        false
    }

    fn bind_ps_with_sys(
        &self,
        base_srvs: &[Option<windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView>; 16],
        base_samps: &[Option<windows::Win32::Graphics::Direct3D11::ID3D11SamplerState>; 16],
        max_srv: u32,
        max_samp: u32,
        sys_tex_slots: &[(u32, SysTexRole)],
        sys_sampler_slots: &[(u32, SysTexRole)],
    ) {
        let mut srvs = base_srvs.clone();
        let mut samps = base_samps.clone();
        let mut srv_n = max_srv;
        let mut samp_n = max_samp;
        for &(slot, role) in sys_tex_slots {
            let s = slot as usize;
            if s < 16 {
                srvs[s] = Some(self.resolve_sys_srv(role));
                srv_n = srv_n.max(slot + 1);
            }
        }
        for &(slot, role) in sys_sampler_slots {
            let s = slot as usize;
            if s < 16 {
                samps[s] = Some(self.resolve_sys_sampler(role));
                samp_n = samp_n.max(slot + 1);
            }
        }
        // SAFETY: System overrides are restricted to the 16-entry PS resource and sampler arrays; the
        // binding slices end at the highest accepted slot.
        unsafe {
            if srv_n > 0 {
                self.gpu
                    .ctx
                    .PSSetShaderResources(0, Some(&srvs[..srv_n as usize]));
            }
            if samp_n > 0 {
                self.gpu
                    .ctx
                    .PSSetSamplers(0, Some(&samps[..samp_n as usize]));
            }
        }
    }

    fn bind_cb_list(
        &self,
        batch: &PreparedBatch,
        vs_cbs: &[(u32, CbRole)],
        ps_cbs: &[(u32, CbRole)],
    ) {
        let mut vs_arr: [Option<windows::Win32::Graphics::Direct3D11::ID3D11Buffer>; 8] =
            Default::default();
        let mut max_vs = 0u32;
        for &(slot, role) in vs_cbs {
            if (slot as usize) < 8 {
                vs_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_vs = max_vs.max(slot + 1);
            }
        }
        let mut ps_arr: [Option<windows::Win32::Graphics::Direct3D11::ID3D11Buffer>; 8] =
            Default::default();
        let mut max_ps = 0u32;
        for &(slot, role) in ps_cbs {
            if (slot as usize) < 8 {
                ps_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_ps = max_ps.max(slot + 1);
            }
        }
        // SAFETY: VS and PS slot indices are bounded independently by their local constant-buffer
        // arrays before binding each prefix.
        unsafe {
            if max_vs > 0 {
                self.gpu
                    .ctx
                    .VSSetConstantBuffers(0, Some(&vs_arr[..max_vs as usize]));
            }
            if max_ps > 0 {
                self.gpu
                    .ctx
                    .PSSetConstantBuffers(0, Some(&ps_arr[..max_ps as usize]));
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_material_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        prev_view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        options: RenderOptions,
        pass_kind: BatchPass,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let mut visible = Vec::new();
        for (batch_idx, batch) in self.scene_gpu.batches.iter().enumerate() {
            let matches_pass = match pass_kind {
                BatchPass::Opaque => !batch.is_transparent && !batch.is_decal,
                BatchPass::Transparent => {
                    batch.is_transparent && !batch.is_water && !batch.is_lightshaft
                }
            };
            if batch.mesh_index_count == 0 || !matches_pass {
                continue;
            }
            collect_filtered_indices(
                batch,
                frustum,
                &self.scene_gpu.hiz,
                cam_pos,
                use_hiz,
                options.show_furniture,
                &mut self.scratch.active_indices_scratch,
            );
            for &instance_idx in &self.scratch.active_indices_scratch {
                let inst = &batch.instances[instance_idx];
                let center = if inst.local_bounds.is_some() && !inst.always_visible {
                    0.5 * inst.aabb_min + 0.5 * inst.aabb_max
                } else {
                    inst.world.w_axis.truncate()
                };
                visible.push(VisibleInstance::new(batch_idx, instance_idx, center, view));
            }
        }
        if pass_kind == BatchPass::Transparent {
            sort_back_to_front(&mut visible);
        }
        let mut indices = [0; MAX_INSTANCES_PER_DRAW];
        for run in consecutive_batches(&visible) {
            let batch_idx = run[0].batch_idx;
            let (mesh_index_count, mesh_start_index, uses_prev) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, true, &mut cache);
                if pass_kind == BatchPass::Transparent && !batch.sys_tex_slots.is_empty() {
                    self.bind_ps_with_sys(
                        &batch.ps_srvs,
                        &batch.ps_samplers,
                        batch.max_srv_slot,
                        batch.max_sampler_slot,
                        &batch.sys_tex_slots,
                        &batch.sys_sampler_slots,
                    );
                } else {
                    if batch.max_srv_slot > 0 {
                        // SAFETY: The prepared material owns the PS SRV prefix through max_srv_slot,
                        // including any intentionally empty entries.
                        unsafe {
                            self.gpu.ctx.PSSetShaderResources(
                                0,
                                Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                            );
                        }
                    }
                    if batch.max_sampler_slot > 0 {
                        // SAFETY: The prepared material owns the sampler prefix for its pixel shader
                        // through max_sampler_slot.
                        unsafe {
                            self.gpu.ctx.PSSetSamplers(
                                0,
                                Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                            );
                        }
                    }
                }
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.uses_prev_instancing,
                )
            };

            for chunk in run.chunks(MAX_INSTANCES_PER_DRAW) {
                let count = chunk.len();
                for (dst, src) in indices.iter_mut().zip(chunk) {
                    *dst = src.instance_idx;
                }
                fill_instance_chunk(
                    &indices[..count],
                    &self.scene_gpu.batches[batch_idx].instances,
                    &mut self.scratch.instance_scratch,
                    view,
                    cam_pos,
                    level_scale,
                    sky_vis,
                    options.enable_housing_ssao,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_instancing,
                    cast_slice(&self.scratch.instance_scratch),
                )?;
                if uses_prev {
                    fill_prev_instance_chunk(
                        &indices[..count],
                        &self.scene_gpu.batches[batch_idx].instances,
                        &mut self.scratch.prev_instance_scratch,
                        prev_view,
                        cam_pos,
                        sky_vis,
                        options.enable_housing_ssao,
                        prev_elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_prev_instancing,
                        cast_slice(&self.scratch.prev_instance_scratch),
                    )?;
                }
                // SAFETY: The instance count is at most 33 and matches the uploaded transform chunk;
                // this mesh supplies the bound index range.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
            }
        }
        Ok(draws)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_water_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        use_water_rlr: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut order: Vec<(usize, f32)> = self
            .scene_gpu
            .batches
            .iter()
            .enumerate()
            .filter(|(_, b)| b.is_water && b.mesh_index_count > 0)
            .map(|(i, b)| {
                let c = 0.5 * (b.batch_aabb_min + b.batch_aabb_max);
                (i, c.distance_squared(cam_pos))
            })
            .collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        for (batch_idx, _) in order {
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    options.show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            if active_len > 1 {
                let instances = &self.scene_gpu.batches[batch_idx].instances;
                self.scratch.active_indices_scratch.sort_by(|&a, &b| {
                    let da = dist_sq_point_to_aabb(
                        cam_pos,
                        instances[a].aabb_min,
                        instances[a].aabb_max,
                    );
                    let db = dist_sq_point_to_aabb(
                        cam_pos,
                        instances[b].aabb_min,
                        instances[b].aabb_max,
                    );
                    db.total_cmp(&da)
                });
            }

            let uses_single_inst = {
                let batch = &self.scene_gpu.batches[batch_idx];
                let rs = if options.debug_mode == 7 {
                    &self.states.raster.wireframe
                } else if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                // SAFETY: All three water VB slots share the retained mesh buffer and have individual
                // stride/offset entries; its indices use R16_UINT.
                unsafe {
                    self.gpu.ctx.RSSetState(rs);
                    let vbs = [
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                    ];
                    self.gpu.ctx.IASetVertexBuffers(
                        0,
                        3,
                        Some(vbs.as_ptr()),
                        Some(batch.vb_strides.as_ptr()),
                        Some(batch.vb_offsets.as_ptr()),
                    );
                    self.gpu
                        .ctx
                        .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                }

                if use_water_rlr && let Some(sub) = batch.water_rlr.as_ref() {
                    // SAFETY: The reflection-enabled water subpass binds the input layout and both
                    // shaders prepared together for that permutation.
                    unsafe {
                        self.gpu.ctx.IASetInputLayout(&sub.layout);
                        self.gpu.ctx.VSSetShader(&sub.vs, None);
                        self.gpu.ctx.PSSetShader(&sub.ps, None);
                    }
                    self.bind_cb_list(batch, &sub.vs_cbs, &sub.ps_cbs);
                    self.bind_vs_sys_srvs(&sub.vs_sys_srvs);
                    self.bind_ps_with_sys(
                        &sub.ps_srvs,
                        &sub.ps_samplers,
                        sub.max_srv_slot,
                        sub.max_sampler_slot,
                        &sub.sys_tex_slots,
                        &sub.sys_sampler_slots,
                    );
                    sub.vs_cbs
                        .iter()
                        .any(|&(_, role)| role == CbRole::LightShaftInst)
                } else {
                    // SAFETY: The fallback water path uses the layout and vertex/pixel shaders from the
                    // same prepared material batch.
                    unsafe {
                        self.gpu.ctx.IASetInputLayout(&batch.layout);
                        self.gpu.ctx.VSSetShader(&batch.vs, None);
                        self.gpu.ctx.PSSetShader(&batch.ps, None);
                    }
                    self.bind_cb_list(batch, &batch.vs_cbs, &batch.ps_cbs);
                    self.bind_vs_sys_srvs(&batch.vs_sys_srvs);
                    self.bind_ps_with_sys(
                        &batch.ps_srvs,
                        &batch.ps_samplers,
                        batch.max_srv_slot,
                        batch.max_sampler_slot,
                        &batch.sys_tex_slots,
                        &batch.sys_sampler_slots,
                    );
                    batch
                        .vs_cbs
                        .iter()
                        .any(|&(_, role)| role == CbRole::LightShaftInst)
                }
            };

            let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
            if uses_single_inst {
                for si in 0..active_len {
                    let inst_idx = self.scratch.active_indices_scratch[si];
                    let inst_world = self.scene_gpu.batches[batch_idx].instances[inst_idx].world;
                    let mv_t = (view * inst_world).transpose();
                    let mut rows = [[0.0f32; 4]; 10];
                    rows[0] = mv_t.x_axis.to_array();
                    rows[1] = mv_t.y_axis.to_array();
                    rows[2] = mv_t.z_axis.to_array();
                    rows[3] = [1.0, 1.0, 1.0, 1.0];
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_lightshaft_inst,
                        cast_slice(&rows),
                    )?;
                    // SAFETY: The single-instance water shader has the current mesh transform uploaded
                    // and uses the range of its bound index buffer.
                    unsafe {
                        self.gpu
                            .ctx
                            .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                    }
                    draws += 1;
                }
            } else {
                let mut off = 0usize;
                while off < active_len {
                    let count = (active_len - off).min(33);
                    fill_instance_chunk(
                        &self.scratch.active_indices_scratch[off..off + count],
                        &self.scene_gpu.batches[batch_idx].instances,
                        &mut self.scratch.instance_scratch,
                        view,
                        cam_pos,
                        level_scale,
                        sky_vis,
                        options.enable_housing_ssao,
                        elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_instancing,
                        cast_slice(&self.scratch.instance_scratch),
                    )?;
                    // SAFETY: This water draw uses at most 33 visible transforms written into the
                    // current instancing buffer.
                    unsafe {
                        self.gpu.ctx.DrawIndexedInstanced(
                            mesh_index_count,
                            count as u32,
                            mesh_start_index,
                            0,
                            0,
                        );
                    }
                    draws += 1;
                    off += count;
                }
            }
        }
        Ok(draws)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_water_subpass_batches(
        &mut self,
        is_light_semi: bool,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        for batch_idx in 0..self.scene_gpu.batches.len() {
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                let has_sub = if is_light_semi {
                    batch.water_light_semi.is_some()
                } else {
                    batch.water_g_semi.is_some()
                };
                if !batch.is_water || batch.mesh_index_count == 0 || !has_sub {
                    continue;
                }
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    options.show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            let (mesh_index_count, mesh_start_index) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                let sub = if is_light_semi {
                    batch.water_light_semi.as_ref().unwrap()
                } else {
                    batch.water_g_semi.as_ref().unwrap()
                };
                let rs = if options.debug_mode == 7 {
                    &self.states.raster.wireframe
                } else if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                // SAFETY: The semitransparent subpass layout and shaders match the batch; three live
                // VB, stride and offset entries describe its mesh.
                unsafe {
                    self.gpu.ctx.RSSetState(rs);
                    self.gpu.ctx.IASetInputLayout(&sub.layout);
                    let vbs = [
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                    ];
                    self.gpu.ctx.IASetVertexBuffers(
                        0,
                        3,
                        Some(vbs.as_ptr()),
                        Some(batch.vb_strides.as_ptr()),
                        Some(batch.vb_offsets.as_ptr()),
                    );
                    self.gpu
                        .ctx
                        .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                    self.gpu.ctx.VSSetShader(&sub.vs, None);
                    self.gpu.ctx.PSSetShader(&sub.ps, None);
                }
                self.bind_cb_list(batch, &sub.vs_cbs, &sub.ps_cbs);
                self.bind_vs_sys_srvs(&sub.vs_sys_srvs);
                self.bind_ps_with_sys(
                    &sub.ps_srvs,
                    &sub.ps_samplers,
                    sub.max_srv_slot,
                    sub.max_sampler_slot,
                    &sub.sys_tex_slots,
                    &sub.sys_sampler_slots,
                );
                (batch.mesh_index_count, batch.mesh_start_index)
            };

            let mut off = 0usize;
            while off < active_len {
                let count = (active_len - off).min(33);
                fill_instance_chunk(
                    &self.scratch.active_indices_scratch[off..off + count],
                    &self.scene_gpu.batches[batch_idx].instances,
                    &mut self.scratch.instance_scratch,
                    view,
                    cam_pos,
                    level_scale,
                    sky_vis,
                    options.enable_housing_ssao,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_instancing,
                    cast_slice(&self.scratch.instance_scratch),
                )?;
                // SAFETY: The Bank 1 subpass uses the prepared mesh index range and at most 33
                // just-uploaded instance records.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
                off += count;
            }
        }
        Ok(draws)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_lightshaft_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        shaft_gain: f32,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let d = eval_env.daylight_factor.clamp(0.0, 1.0);
        let base_rgb = [
            0.16 + (1.0 - 0.16) * d,
            0.24 + (0.93 - 0.24) * d,
            0.40 + (0.80 - 0.40) * d,
        ];
        let (shaft_rgb, shaft_gain) = if eval_env.lightshaft_present {
            (
                [
                    base_rgb[0] * eval_env.lightshaft_color[0],
                    base_rgb[1] * eval_env.lightshaft_color[1],
                    base_rgb[2] * eval_env.lightshaft_color[2],
                ],
                shaft_gain * eval_env.lightshaft_scale.clamp(0.25, 3.0),
            )
        } else {
            (base_rgb, shaft_gain)
        };
        for batch_idx in 0..self.scene_gpu.batches.len() {
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                if !batch.is_lightshaft || batch.mesh_index_count == 0 {
                    continue;
                }
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                // SAFETY: The shaft mesh supplies three stream offsets and strides, its own index
                // buffer and the layout for its VS.
                unsafe {
                    self.gpu.ctx.IASetInputLayout(&batch.layout);
                    let vbs = [
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                        Some(batch.vb.clone()),
                    ];
                    self.gpu.ctx.IASetVertexBuffers(
                        0,
                        3,
                        Some(vbs.as_ptr()),
                        Some(batch.vb_strides.as_ptr()),
                        Some(batch.vb_offsets.as_ptr()),
                    );
                    self.gpu
                        .ctx
                        .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                    self.gpu.ctx.VSSetShader(&batch.vs, None);
                    self.gpu.ctx.PSSetShader(&batch.ps, None);
                }
                self.bind_batch_cbs(batch);
                if batch.max_srv_slot > 0 {
                    // SAFETY: The shaft material SRV prefix is bounded by the prepared shader slot
                    // array.
                    unsafe {
                        self.gpu.ctx.PSSetShaderResources(
                            0,
                            Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                        );
                    }
                }
                if batch.max_sampler_slot > 0 {
                    // SAFETY: The shaft shader sampler prefix is borrowed from the same prepared
                    // material.
                    unsafe {
                        self.gpu.ctx.PSSetSamplers(
                            0,
                            Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                        );
                    }
                }
            }
            let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let inst_world = self.scene_gpu.batches[batch_idx].instances[inst_idx].world;
                let c0 = inst_world.x_axis.truncate();
                let c1 = inst_world.y_axis.truncate();
                let c2 = inst_world.z_axis.truncate();
                let sx_inst = c0.length().max(0.01);
                let sy_inst = c1.length().max(0.01);
                let sz_inst = c2.length().max(0.01);
                let rx = (c0 / sx_inst).normalize_or(Vec3::X);
                let ry = (c1 / sy_inst).normalize_or(Vec3::Y);
                let rz = (c2 / sz_inst).normalize_or(Vec3::Z);
                let rot = Mat4::from_cols(rx.extend(0.0), ry.extend(0.0), rz.extend(0.0), Vec4::W);

                let sun_local = (rot.inverse() * Vec4::from((-eval_env.sun_dir, 0.0))).truncate();
                let z_denom = sun_local.z.abs().max(0.45);
                let sx = (sun_local.x / z_denom).clamp(-0.28, 0.28);
                let sy = (sun_local.y / z_denom).clamp(-0.68, -0.45);
                let rz_l = (sx.cos() * sy.cos()).max(0.30);
                let ray_local = Vec3::new(sx.sin(), sy.sin(), rz_l).normalize();
                let beam_dir = (rot * Vec4::from((ray_local, 0.0)))
                    .truncate()
                    .normalize_or(rz);

                let ls_param: [[f32; 4]; 2] = [
                    [beam_dir.x, beam_dir.y, beam_dir.z, elapsed_sec * 0.25],
                    [1.0, 1.0, 1.0, 1.0],
                ];
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_param,
                    cast_slice(&ls_param),
                )?;

                let mut rows = [[0.0f32; 4]; 10];
                write_mat4_rows(&mut rows, 0, inst_world, 3);
                write_mat4_rows(&mut rows, 3, rot, 3);
                rows[6] = [sx_inst, sy_inst, sz_inst, 4.0];
                rows[7] = [
                    shaft_rgb[0] * shaft_gain,
                    shaft_rgb[1] * shaft_gain,
                    shaft_rgb[2] * shaft_gain,
                    1.0,
                ];
                rows[8] = [1.0; 4];
                rows[9] = [1.0; 4];
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_inst,
                    cast_slice(&rows),
                )?;
                // SAFETY: The shaft instance constants have been uploaded and the draw uses the bound
                // shaft mesh's start index and count.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }

    pub(super) fn draw_decal_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        for batch_idx in 0..self.scene_gpu.batches.len() {
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                if !batch.is_decal || batch.mesh_index_count == 0 {
                    continue;
                }
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    options.show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            let (mesh_index_count, mesh_start_index, decal_param, decal_mat0, decal_mat1) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, true, &mut cache);
                if !batch.sys_tex_slots.is_empty() {
                    self.bind_ps_with_sys(
                        &batch.ps_srvs,
                        &batch.ps_samplers,
                        batch.max_srv_slot,
                        batch.max_sampler_slot,
                        &batch.sys_tex_slots,
                        &batch.sys_sampler_slots,
                    );
                } else {
                    if batch.max_srv_slot > 0 {
                        // SAFETY: The decal pass binds the prepared material's bounded PS resource
                        // prefix while the batch remains borrowed.
                        unsafe {
                            self.gpu.ctx.PSSetShaderResources(
                                0,
                                Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                            );
                        }
                    }
                    if batch.max_sampler_slot > 0 {
                        // SAFETY: The decal sampler slots end at the highest slot recorded in this
                        // material's local sampler table.
                        unsafe {
                            self.gpu.ctx.PSSetSamplers(
                                0,
                                Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                            );
                        }
                    }
                }
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.decal_param,
                    batch.decal_mat0,
                    batch.decal_mat1,
                )
            };
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let inst = &self.scene_gpu.batches[batch_idx].instances[inst_idx];
                let mut param = decal_param;
                param[2] = instance_dither_alpha(cam_pos, inst);
                let mat0 = [
                    decal_mat0[0] * inst.stain_linear[0],
                    decal_mat0[1] * inst.stain_linear[1],
                    decal_mat0[2] * inst.stain_linear[2],
                    decal_mat0[3],
                ];
                let mat1 = if inst.emissive_enabled {
                    decal_mat1
                } else {
                    [0.0; 4]
                };
                let decal_bytes =
                    pack_decal_parameter_ex(inst.world, view, proj, param, mat0, mat1);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_decal, &decal_bytes)?;
                // SAFETY: The bound decal mesh index range is drawn after uploading this instance's
                // projector and material constants.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
