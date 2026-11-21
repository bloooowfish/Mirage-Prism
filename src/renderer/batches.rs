use std::collections::BTreeMap;

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::Renderer;
use super::d3d_helpers::{dxbc_ps_output_count, update_dynamic_buffer};
use super::types::{BatchInstance, BatchPass, PreparedBatch, RenderOptions};
use crate::assets::GameAssets;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::gpu_cache::{CbRole, GpuCache, SysTexRole};
use crate::renderer::shaders::ShaderCache;
use crate::scene::Scene;

pub(super) fn build_prepared_batches(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    gpu: &mut GpuCache,
    scene: &Scene,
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
                    stain_linear: item.stain_linear,
                    is_furniture: item.is_furniture,
                    is_chandelier: item.is_chandelier,
                });
        }
    }

    let mut batches = Vec::with_capacity(grouped.len());
    let mut total_triangles = 0usize;
    for ((mtrl_path, mdl_path, mesh_idx), instances) in grouped {
        let Some(mat) = gpu
            .get_or_load_material(device, assets, shaders, &mtrl_path)?
            .cloned()
        else {
            continue;
        };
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
        let ps_rt_count = shaders
            .get_shpk(&mat.shpk_path)
            .and_then(|pkg| pkg.pixel_shaders.get(mat.ps_index as usize))
            .map(|stage| dxbc_ps_output_count(&stage.bytecode))
            .unwrap_or(0);

        total_triangles += (mesh.index_count as usize / 3) * instances.len();
        batches.push(PreparedBatch {
            vb,
            ib,
            layout,
            shadow_layout,
            mesh_start_index: mesh.start_index,
            mesh_index_count: mesh.index_count,
            vb_offsets: mesh.vertex_buffer_offsets,
            vb_strides: mesh.vertex_buffer_strides.map(u32::from),
            material_cb: mat.material_cb,
            vs: mat.vs,
            ps: mat.ps,
            two_sided: mat.two_sided,
            is_transparent: mat.is_transparent,
            is_water: mat.is_water,
            is_lightshaft: mat.is_lightshaft,
            sys_tex_slots: mat.sys_tex_slots,
            sys_sampler_slots: mat.sys_sampler_slots,
            ps_rt_count,
            ps_srvs: mat.ps_srvs,
            max_srv_slot: mat.max_srv_slot,
            ps_samplers: mat.ps_samplers,
            max_sampler_slot: mat.max_sampler_slot,
            vs_cbs: mat.vs_cbs,
            ps_cbs: mat.ps_cbs,
            instances,
        });
    }
    Ok((batches, total_triangles))
}

impl Renderer {
    fn resolve_batch_cb(
        &self,
        batch: &PreparedBatch,
        role: CbRole,
    ) -> Option<ID3D11Buffer> {
        match role {
            CbRole::Camera => Some(self.cb_camera.clone()),
            CbRole::Instancing => Some(self.cb_instancing.clone()),
            CbRole::Material => Some(batch.material_cb.clone()),
            CbRole::PbrCommon => Some(self.cb_pbr_common.clone()),
            CbRole::Wetness => Some(self.cb_wetness_zero.clone()),
            CbRole::Common => Some(self.cb_common.clone()),
            CbRole::AmbientParam => Some(self.cb_ambient_array.clone()),
            CbRole::AmbientExtra => Some(self.cb_bg_ambient.clone()),
            CbRole::WaterParam => Some(self.cb_water.clone()),
            CbRole::LightShaftParam => Some(self.cb_lightshaft_param.clone()),
            CbRole::LightShaftInst => Some(self.cb_lightshaft_inst.clone()),
            CbRole::Zero => Some(self.cb_pbr_zero.clone()),
        }
    }

    pub(super) fn bind_batch_cbs(&self, batch: &PreparedBatch) {
        let mut vs_cbs_arr: [Option<ID3D11Buffer>; 8] = Default::default();
        let mut max_vs_cb = 0u32;
        for &(slot, role) in &batch.vs_cbs {
            if (slot as usize) < 8 {
                vs_cbs_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_vs_cb = max_vs_cb.max(slot + 1);
            }
        }
        if max_vs_cb > 0 {
            unsafe {
                self.ctx
                    .VSSetConstantBuffers(0, Some(&vs_cbs_arr[..max_vs_cb as usize]));
            }
        }

        let mut ps_cbs_arr: [Option<ID3D11Buffer>; 8] = Default::default();
        let mut max_ps_cb = 0u32;
        for &(slot, role) in &batch.ps_cbs {
            if (slot as usize) < 8 {
                ps_cbs_arr[slot as usize] = self.resolve_batch_cb(batch, role);
                max_ps_cb = max_ps_cb.max(slot + 1);
            }
        }
        if max_ps_cb > 0 {
            unsafe {
                self.ctx
                    .PSSetConstantBuffers(0, Some(&ps_cbs_arr[..max_ps_cb as usize]));
            }
        }
    }

    fn resolve_sys_srv(&self, role: SysTexRole) -> ID3D11ShaderResourceView {
        match role {
            SysTexRole::VPosition => self.targets.view_pos_srv.clone(),
            SysTexRole::LightDiffuse => self.targets.light_diff_srv.clone(),
            SysTexRole::LightSpecular => self.targets.light_spec_srv.clone(),
            SysTexRole::ReflectionArray => self.reflection_srv.clone(),
            SysTexRole::ReflectionCube => self.reflection_cube_srv.clone(),
            SysTexRole::RefractionMap => self.targets.hdr_copy_srv.clone(),
            SysTexRole::Caustics3D => self.water_caustics_3d_srv.clone(),
            SysTexRole::WaterFresnel => self.water_fresnel_srv.clone(),
            SysTexRole::WaterNoise => self.water_noise_srv.clone(),
        }
    }

    fn resolve_sys_sampler(&self, role: SysTexRole) -> ID3D11SamplerState {
        match role {
            SysTexRole::VPosition | SysTexRole::LightDiffuse | SysTexRole::LightSpecular => {
                self.point_clamp.clone()
            }
            SysTexRole::ReflectionArray
            | SysTexRole::ReflectionCube
            | SysTexRole::RefractionMap
            | SysTexRole::WaterFresnel => self.linear_clamp.clone(),
            SysTexRole::Caustics3D | SysTexRole::WaterNoise => self.linear_wrap.clone(),
        }
    }

    fn prepare_batch_pipeline(&self, batch: &PreparedBatch, options: RenderOptions) {
        let rs = if options.debug_mode == 7 {
            &self.rs_wireframe
        } else if batch.two_sided {
            &self.rs_cull_none
        } else {
            &self.rs_cull_back
        };

        unsafe {
            self.ctx.RSSetState(rs);
            self.ctx.IASetInputLayout(&batch.layout);
            let vbs = [
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
            ];
            self.ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(batch.vb_strides.as_ptr()),
                Some(batch.vb_offsets.as_ptr()),
            );
            self.ctx
                .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            self.ctx.VSSetShader(&batch.vs, None);
            self.ctx.PSSetShader(&batch.ps, None);
        }

        self.bind_batch_cbs(batch);
    }

    fn fill_instance_chunk(
        &mut self,
        chunk: &[usize],
        batch_idx: usize,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
    ) {
        let batch = &self.batches[batch_idx];
        self.instance_scratch.fill(0.0);
        for (ci, &inst_idx) in chunk.iter().enumerate() {
            let inst = &batch.instances[inst_idx];
            let mv_t = (view * inst.world).transpose();
            let off = ci * 24;
            self.instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
            self.instance_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
            self.instance_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
            self.instance_scratch[off + 12] = sky_vis; // m_SkyVisibility
            self.instance_scratch[off + 13] = elapsed_sec; // m_WavingAnimTime (`bguvscroll.shpk`)
            self.instance_scratch[off + 14] = 1.0; // m_WavingAnimNoize
            self.instance_scratch[off + 15] = 1.0; // m_DitherAlpha
            self.instance_scratch[off + 16..off + 19].copy_from_slice(&inst.stain_linear);
            self.instance_scratch[off + 19] = if inst.is_chandelier {
                level_scale
            } else {
                1.0
            }; // m_EmissivePower
        }
    }

    pub(super) fn draw_material_batches(
        &mut self,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        pass_kind: BatchPass,
    ) -> Result<usize> {
        let mut draws = 0usize;
        for batch_idx in 0..self.batches.len() {
            let active_indices: Vec<usize> = {
                let batch = &self.batches[batch_idx];
                if batch.mesh_index_count == 0 {
                    continue;
                }
                let matches_pass = match pass_kind {
                    BatchPass::Opaque => !batch.is_transparent,
                    BatchPass::Transparent => {
                        batch.is_transparent
                            && !batch.is_water
                            && !batch.is_lightshaft
                            && batch.ps_rt_count == 1
                    }
                };
                if !matches_pass {
                    continue;
                }
                batch
                    .instances
                    .iter()
                    .enumerate()
                    .filter(|(_, inst)| options.show_furniture || !inst.is_furniture)
                    .map(|(i, _)| i)
                    .collect()
            };
            if active_indices.is_empty() {
                continue;
            }

            {
                let batch = &self.batches[batch_idx];
                self.prepare_batch_pipeline(batch, options);
                if batch.max_srv_slot > 0 {
                    unsafe {
                        self.ctx.PSSetShaderResources(
                            0,
                            Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                        );
                    }
                }
                if batch.max_sampler_slot > 0 {
                    unsafe {
                        self.ctx.PSSetSamplers(
                            0,
                            Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                        );
                    }
                }
            }

            let mesh_index_count = self.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.batches[batch_idx].mesh_start_index;
            for chunk in active_indices.chunks(33) {
                self.fill_instance_chunk(
                    chunk,
                    batch_idx,
                    view,
                    level_scale,
                    sky_vis,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.ctx,
                    &self.cb_instancing,
                    cast_slice(&self.instance_scratch),
                )?;
                unsafe {
                    self.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        chunk.len() as u32,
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

    pub(super) fn draw_water_batches(
        &mut self,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        for batch_idx in 0..self.batches.len() {
            let active_indices: Vec<usize> = {
                let batch = &self.batches[batch_idx];
                if !batch.is_water || batch.ps_rt_count != 1 || batch.mesh_index_count == 0 {
                    continue;
                }
                batch
                    .instances
                    .iter()
                    .enumerate()
                    .filter(|(_, inst)| options.show_furniture || !inst.is_furniture)
                    .map(|(i, _)| i)
                    .collect()
            };
            if active_indices.is_empty() {
                continue;
            }

            let uses_single_inst = {
                let batch = &self.batches[batch_idx];
                self.prepare_batch_pipeline(batch, options);

                let mut srvs = batch.ps_srvs.clone();
                let mut samps = batch.ps_samplers.clone();
                let mut max_srv = batch.max_srv_slot;
                let mut max_samp = batch.max_sampler_slot;
                for &(slot, role) in &batch.sys_tex_slots {
                    let s = slot as usize;
                    if s < 16 {
                        srvs[s] = Some(self.resolve_sys_srv(role));
                        max_srv = max_srv.max(slot + 1);
                    }
                }
                for &(slot, role) in &batch.sys_sampler_slots {
                    let s = slot as usize;
                    if s < 16 {
                        samps[s] = Some(self.resolve_sys_sampler(role));
                        max_samp = max_samp.max(slot + 1);
                    }
                }
                unsafe {
                    if max_srv > 0 {
                        self.ctx
                            .PSSetShaderResources(0, Some(&srvs[..max_srv as usize]));
                    }
                    if max_samp > 0 {
                        self.ctx
                            .PSSetSamplers(0, Some(&samps[..max_samp as usize]));
                    }
                }
                batch
                    .vs_cbs
                    .iter()
                    .any(|&(_, role)| role == CbRole::LightShaftInst)
            };

            let mesh_index_count = self.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.batches[batch_idx].mesh_start_index;
            if uses_single_inst {
                for inst_idx in active_indices {
                    let inst_world = self.batches[batch_idx].instances[inst_idx].world;
                    let mv_t = (view * inst_world).transpose();
                    let mut rows = [[0.0f32; 4]; 10];
                    rows[0] = mv_t.x_axis.to_array();
                    rows[1] = mv_t.y_axis.to_array();
                    rows[2] = mv_t.z_axis.to_array();
                    rows[3] = [1.0, 1.0, 1.0, 1.0];
                    update_dynamic_buffer(
                        &self.ctx,
                        &self.cb_lightshaft_inst,
                        cast_slice(&rows),
                    )?;
                    unsafe {
                        self.ctx.DrawIndexed(mesh_index_count, mesh_start_index, 0);
                    }
                    draws += 1;
                }
            } else {
                for chunk in active_indices.chunks(33) {
                    self.fill_instance_chunk(
                        chunk,
                        batch_idx,
                        view,
                        level_scale,
                        sky_vis,
                        elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.ctx,
                        &self.cb_instancing,
                        cast_slice(&self.instance_scratch),
                    )?;
                    unsafe {
                        self.ctx.DrawIndexedInstanced(
                            mesh_index_count,
                            chunk.len() as u32,
                            mesh_start_index,
                            0,
                            0,
                        );
                    }
                    draws += 1;
                }
            }
        }
        Ok(draws)
    }

    pub(super) fn draw_lightshaft_batches(
        &self,
        eval_env: &EvaluatedEnv,
        shaft_gain: f32,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let d = eval_env.daylight_factor.clamp(0.0, 1.0);
        let shaft_rgb = [
            0.16 + (1.0 - 0.16) * d,
            0.24 + (0.93 - 0.24) * d,
            0.40 + (0.80 - 0.40) * d,
        ];
        for batch in &self.batches {
            if !batch.is_lightshaft || batch.mesh_index_count == 0 {
                continue;
            }
            let active_indices: Vec<usize> = batch
                .instances
                .iter()
                .enumerate()
                .filter(|(_, inst)| show_furniture || !inst.is_furniture)
                .map(|(i, _)| i)
                .collect();
            if active_indices.is_empty() {
                continue;
            }
            unsafe {
                self.ctx.IASetInputLayout(&batch.layout);
                let vbs = [
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                ];
                self.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                self.ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                self.ctx.VSSetShader(&batch.vs, None);
                self.ctx.PSSetShader(&batch.ps, None);
            }
            self.bind_batch_cbs(batch);
            if batch.max_srv_slot > 0 {
                unsafe {
                    self.ctx.PSSetShaderResources(
                        0,
                        Some(&batch.ps_srvs[..batch.max_srv_slot as usize]),
                    );
                }
            }
            if batch.max_sampler_slot > 0 {
                unsafe {
                    self.ctx.PSSetSamplers(
                        0,
                        Some(&batch.ps_samplers[..batch.max_sampler_slot as usize]),
                    );
                }
            }
            for inst_idx in active_indices {
                let inst = &batch.instances[inst_idx];
                let c0 = inst.world.x_axis.truncate();
                let c1 = inst.world.y_axis.truncate();
                let c2 = inst.world.z_axis.truncate();
                let sx_inst = c0.length().max(0.01);
                let sy_inst = c1.length().max(0.01);
                let sz_inst = c2.length().max(0.01);
                let rx = (c0 / sx_inst).normalize_or(Vec3::X);
                let ry = (c1 / sy_inst).normalize_or(Vec3::Y);
                let rz = (c2 / sz_inst).normalize_or(Vec3::Z);
                let rot =
                    Mat4::from_cols(rx.extend(0.0), ry.extend(0.0), rz.extend(0.0), Vec4::W);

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
                    &self.ctx,
                    &self.cb_lightshaft_param,
                    cast_slice(&ls_param),
                )?;

                let mut rows = [[0.0f32; 4]; 10];
                write_mat4_rows(&mut rows, 0, inst.world, 3);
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
                update_dynamic_buffer(&self.ctx, &self.cb_lightshaft_inst, cast_slice(&rows))?;
                unsafe {
                    self.ctx
                        .DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
