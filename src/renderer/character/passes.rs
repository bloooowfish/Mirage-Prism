//! Opaque 5-MRT Character G-Buffer submission (`Stencil Ref 0x20`, view-space skinning palette,
//! `g_ShaderTypeParameter` SPM binding, and dynamic `has_chara_stencil` maintenance).

use anyhow::Result;
use bytemuck::{bytes_of, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DepthStencilView, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::materials::{CharaCbRole, CharaPsSysSrvRole, CharaVsSrvRole, PreparedCharaMaterial};
use super::overlay::draw_character_gbuffer_overlays;
use super::resources::CharaSystemResources;
use super::{CharacterGpuRuntime, PreparedCharaMeshDraw};
use crate::renderer::Renderer;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::frame_state::FrameInputs;
use crate::scene::character::material_plan::{
    CharaDrawStage, InstanceParameterBytes, WorldViewMatrixBytes,
};

/// Borrowed non-character renderer resources needed during character G-Buffer & Forward submission.
pub(super) struct CharaPassCtx<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) depth_dsv: &'a ID3D11DepthStencilView,
    pub(super) cb_camera: &'a ID3D11Buffer,
    pub(super) cb_common: &'a ID3D11Buffer,
    pub(super) cb_pbr_common: &'a ID3D11Buffer,
    pub(super) cb_ambient_single: &'a ID3D11Buffer,
    pub(super) spm_srv: &'a ID3D11ShaderResourceView,
    pub(super) dither_srv: &'a ID3D11ShaderResourceView,
    pub(super) reflection_srv: &'a ID3D11ShaderResourceView,
    pub(super) reflection_cube_srv: &'a ID3D11ShaderResourceView,
    pub(super) hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub(super) view_pos_srv: &'a ID3D11ShaderResourceView,
    pub(super) light_diff_srv: &'a ID3D11ShaderResourceView,
    pub(super) light_spec_srv: &'a ID3D11ShaderResourceView,
    pub(super) rs_cull_back: &'a ID3D11RasterizerState,
    pub(super) rs_cull_none: &'a ID3D11RasterizerState,
    pub(super) rs_wireframe: &'a ID3D11RasterizerState,
}

pub(super) fn bind_chara_dummy_vbs(
    ctx: &ID3D11DeviceContext,
    dummy_vb_white: &ID3D11Buffer,
    dummy_vb_zero: &ID3D11Buffer,
) {
    let dummy_zero_strides = [0u32, 0u32];
    let dummy_zero_offsets = [0u32, 0u32];
    let dummy_bufs = [Some(dummy_vb_white.clone()), Some(dummy_vb_zero.clone())];
    // SAFETY: Slots 3 and 4 each hold a retained dummy VB with zero stride and zero offset.
    unsafe {
        ctx.IASetVertexBuffers(
            3,
            2,
            Some(dummy_bufs.as_ptr()),
            Some(dummy_zero_strides.as_ptr()),
            Some(dummy_zero_offsets.as_ptr()),
        );
    }
}

fn resolve_cb<'a>(
    role: CharaCbRole,
    pctx: &'a CharaPassCtx<'a>,
    res: &'a CharaSystemResources,
    mat_cb: &'a ID3D11Buffer,
) -> &'a ID3D11Buffer {
    match role {
        CharaCbRole::Camera => pctx.cb_camera,
        CharaCbRole::Common => pctx.cb_common,
        CharaCbRole::PbrCommon => pctx.cb_pbr_common,
        CharaCbRole::AmbientParam => pctx.cb_ambient_single,
        CharaCbRole::ScreenParam => &res.cb_screen_param,
        CharaCbRole::Material => mat_cb,
        CharaCbRole::MaterialDynamic => &res.cb_mat_dynamic,
        CharaCbRole::Instance => &res.cb_instance,
        CharaCbRole::Customize => &res.cb_customize,
        CharaCbRole::DecalColor => &res.cb_decal_color,
        CharaCbRole::ModelParam => &res.cb_model_param,
        CharaCbRole::ConnectionVertex => &res.cb_conn_vertex,
        CharaCbRole::WorldViewMatrix => &res.cb_world_view,
        CharaCbRole::Zero => &res.cb_zero,
    }
}

fn bind_stage_cbs(
    pctx: &CharaPassCtx<'_>,
    res: &CharaSystemResources,
    mat: &PreparedCharaMaterial,
    is_vs: bool,
) {
    let entries = if is_vs { &mat.vs_cbs } else { &mat.ps_cbs };
    if entries.is_empty() {
        return;
    }
    let mut slots: [Option<ID3D11Buffer>; 14] = Default::default();
    let mut max_slot = 0usize;
    for &(slot, role) in entries {
        let s = slot as usize;
        if s < slots.len() {
            slots[s] = Some(resolve_cb(role, pctx, res, &mat.material_cb).clone());
            max_slot = max_slot.max(s + 1);
        }
    }
    if max_slot == 0 {
        return;
    }
    // SAFETY: All non-None buffers in `slots[..max_slot]` are retained COM constant buffers on this device.
    unsafe {
        if is_vs {
            pctx.ctx.VSSetConstantBuffers(0, Some(&slots[..max_slot]));
        } else {
            pctx.ctx.PSSetConstantBuffers(0, Some(&slots[..max_slot]));
        }
    }
}

fn bind_vs_srvs(
    ctx: &ID3D11DeviceContext,
    res: &CharaSystemResources,
    mat: &PreparedCharaMaterial,
) {
    if mat.vs_srvs.is_empty() {
        return;
    }
    let mut srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
    let mut max_slot = 0usize;
    for &(slot, role) in &mat.vs_srvs {
        let s = slot as usize;
        if s < srvs.len() {
            let srv = match role {
                CharaVsSrvRole::JointMatrixArray => &res.joint_srv_curr,
                CharaVsSrvRole::JointMatrixArrayPrev => &res.joint_srv_prev,
                CharaVsSrvRole::InputConnectionVertex => &res.dummy_conn_vtx_srv,
            };
            srvs[s] = Some(srv.clone());
            max_slot = max_slot.max(s + 1);
        }
    }
    if max_slot > 0 {
        // SAFETY: All SRVs in `srvs[..max_slot]` are owned by `CharaSystemResources` on this device.
        unsafe {
            ctx.VSSetShaderResources(0, Some(&srvs[..max_slot]));
        }
    }
}

fn bind_ps_srvs_and_samplers(pctx: &CharaPassCtx<'_>, mat: &PreparedCharaMaterial) {
    if mat.max_srv_slot > 0 {
        let mut srvs = mat.ps_srvs.clone();
        for &(slot, role) in &mat.ps_sys_srvs {
            let s = slot as usize;
            if s < srvs.len() {
                let srv = match role {
                    CharaPsSysSrvRole::ShaderTypeParameter => pctx.spm_srv,
                    CharaPsSysSrvRole::Dither => pctx.dither_srv,
                    CharaPsSysSrvRole::ReflectionArray => pctx.reflection_srv,
                    CharaPsSysSrvRole::ReflectionCube => pctx.reflection_cube_srv,
                    CharaPsSysSrvRole::FinalColor => pctx.hdr_copy_srv,
                    CharaPsSysSrvRole::ViewPosition => pctx.view_pos_srv,
                    CharaPsSysSrvRole::LightDiffuse => pctx.light_diff_srv,
                    CharaPsSysSrvRole::LightSpecular => pctx.light_spec_srv,
                };
                srvs[s] = Some(srv.clone());
            }
        }
        let n = (mat.max_srv_slot as usize).min(srvs.len());
        // SAFETY: All SRVs in `srvs[..n]` are live COM shader resource views on this device.
        unsafe {
            pctx.ctx.PSSetShaderResources(0, Some(&srvs[..n]));
        }
    }
    if mat.max_sampler_slot > 0 {
        let n = (mat.max_sampler_slot as usize).min(mat.ps_samplers.len());
        // SAFETY: All samplers in `ps_samplers[..n]` are live COM sampler states on this device.
        unsafe {
            pctx.ctx.PSSetSamplers(0, Some(&mat.ps_samplers[..n]));
        }
    }
}

fn bind_mesh_streams(ctx: &ID3D11DeviceContext, draw: &PreparedCharaMeshDraw) {
    let stream_count = usize::from(draw.vertex_stream_count).clamp(1, 3);
    let mut bufs: [Option<ID3D11Buffer>; 3] = Default::default();
    let mut strides = [0u32; 3];
    let mut offsets = [0u32; 3];
    for i in 0..stream_count {
        bufs[i] = Some(draw.vb.clone());
        strides[i] = u32::from(draw.vertex_buffer_strides[i]);
        offsets[i] = draw.vertex_buffer_offsets[i];
    }
    // SAFETY: `bufs`, `strides`, and `offsets` each have `stream_count` initialized entries and
    // reference the immutable vertex/index buffers retained on `draw`.
    unsafe {
        ctx.IASetInputLayout(&draw.mat.input_layout);
        ctx.IASetVertexBuffers(
            0,
            stream_count as u32,
            Some(bufs.as_ptr()),
            Some(strides.as_ptr()),
            Some(offsets.as_ptr()),
        );
        ctx.IASetIndexBuffer(&draw.ib, DXGI_FORMAT_R16_UINT, 0);
    }
}

fn upload_actor_cbs(
    ctx: &ID3D11DeviceContext,
    rt: &CharacterGpuRuntime,
    actor_idx: usize,
    view: Mat4,
) -> Result<()> {
    let actor = &rt.actors[actor_idx];
    let view_up = view.transform_vector3(Vec3::Y);
    let inst = InstanceParameterBytes::default_with_view_up(view_up);
    update_dynamic_buffer(ctx, &rt.res.cb_instance, bytes_of(&inst))?;
    update_dynamic_buffer(
        ctx,
        &rt.res.cb_customize,
        bytes_of(&actor.cb_plan.customize),
    )?;
    update_dynamic_buffer(
        ctx,
        &rt.res.cb_decal_color,
        bytes_of(&actor.cb_plan.decal_color),
    )?;
    update_dynamic_buffer(
        ctx,
        &rt.res.cb_model_param,
        bytes_of(&actor.cb_plan.model_param),
    )?;
    update_dynamic_buffer(
        ctx,
        &rt.res.cb_mat_dynamic,
        bytes_of(&actor.cb_plan.material_dynamic),
    )?;
    update_dynamic_buffer(
        ctx,
        &rt.res.cb_conn_vertex,
        bytes_of(&actor.cb_plan.connection_vertex),
    )?;
    Ok(())
}

/// Uploads per-actor CBs & per-mesh view-space joint palettes, and submits all draws of `stage`.
pub(super) fn draw_actor_stage(
    pctx: &CharaPassCtx<'_>,
    rt: &mut CharacterGpuRuntime,
    actor_idx: usize,
    stage: CharaDrawStage,
    view: Mat4,
    prev_view: Mat4,
    debug_wireframe: bool,
) -> Result<usize> {
    upload_actor_cbs(pctx.ctx, rt, actor_idx, view)?;
    let (actor_world, prev_actor_world, draw_count) = {
        let actor = &rt.actors[actor_idx];
        (
            actor.scaled_world(),
            actor.scaled_prev_world(),
            actor.draws.len(),
        )
    };
    let curr_wv = view * actor_world;
    let prev_wv = prev_view * prev_actor_world;

    let mut submitted = 0usize;
    for draw_idx in 0..draw_count {
        if rt.actors[actor_idx].draws[draw_idx].mat.stage != stage {
            continue;
        }
        let skinned = rt.actors[actor_idx].draws[draw_idx].skinned;
        if skinned {
            rt.pack_draw_joints(actor_idx, draw_idx, curr_wv, prev_wv);
            let curr_bytes: &[u8] = cast_slice(&rt.joint_scratch_curr);
            let prev_bytes: &[u8] = cast_slice(&rt.joint_scratch_prev);
            update_dynamic_buffer(pctx.ctx, &rt.res.joint_buf_curr, curr_bytes)?;
            update_dynamic_buffer(pctx.ctx, &rt.res.joint_buf_prev, prev_bytes)?;
        } else {
            let wv = WorldViewMatrixBytes::from_mats(curr_wv, prev_wv);
            update_dynamic_buffer(pctx.ctx, &rt.res.cb_world_view, bytes_of(&wv))?;
        }

        let draw = &rt.actors[actor_idx].draws[draw_idx];
        let rs = if debug_wireframe {
            pctx.rs_wireframe
        } else if draw.mat.two_sided {
            pctx.rs_cull_none
        } else {
            pctx.rs_cull_back
        };
        bind_mesh_streams(pctx.ctx, draw);
        bind_stage_cbs(pctx, &rt.res, &draw.mat, true);
        bind_stage_cbs(pctx, &rt.res, &draw.mat, false);
        bind_vs_srvs(pctx.ctx, &rt.res, &draw.mat);
        bind_ps_srvs_and_samplers(pctx, &draw.mat);

        // SAFETY: Vertex/index buffers, input layout, shaders, CBs, SRVs, samplers, and render targets
        // are all validly bound above; every index span was validated against the mesh index buffer.
        unsafe {
            pctx.ctx.RSSetState(rs);
            pctx.ctx.VSSetShader(&draw.mat.vs, None);
            pctx.ctx.PSSetShader(&draw.mat.ps, None);
            for &(start_index, index_count) in &draw.index_spans {
                pctx.ctx.DrawIndexed(index_count, start_index, 0);
                submitted += 1;
            }
        }
    }
    Ok(submitted)
}

impl Renderer {
    /// Runs opaque Character G-Buffer (`Stencil Ref 0x20`) + Character G-Buffer Overlays
    /// (`charactertattoo` / `characterocclusion`) directly before `depth_copy_tex` copy.
    /// Zero work and `has_chara_stencil = false` when no visible characters exist.
    pub(in crate::renderer) fn render_character_gbuffer_passes(
        &mut self,
        frame: &FrameInputs<'_>,
        gbuf_rtvs: &[Option<ID3D11RenderTargetView>; 5],
    ) -> Result<usize> {
        let Some(mut rt) = self.scene_gpu.characters.take() else {
            self.scene_gpu.has_chara_stencil = false;
            return Ok(0);
        };
        let res = self.run_character_gbuffer_with_runtime(&mut rt, frame, gbuf_rtvs);
        for actor in &mut rt.actors {
            actor.prev_world = actor.world;
        }
        self.scene_gpu.characters = Some(rt);
        res
    }

    fn run_character_gbuffer_with_runtime(
        &mut self,
        rt: &mut CharacterGpuRuntime,
        frame: &FrameInputs<'_>,
        gbuf_rtvs: &[Option<ID3D11RenderTargetView>; 5],
    ) -> Result<usize> {
        let pctx = CharaPassCtx {
            ctx: &self.gpu.ctx,
            depth_dsv: &self.gpu.targets.depth_dsv,
            cb_camera: &self.scratch.cb_camera,
            cb_common: &self.scratch.cb_common,
            cb_pbr_common: &self.scratch.cb_pbr_common,
            cb_ambient_single: &self.scratch.cb_ambient_single,
            spm_srv: &self.states.spm_srv,
            dither_srv: &self.states.sys_tex.dither,
            reflection_srv: &self.scene_gpu.reflection_srv,
            reflection_cube_srv: &self.scene_gpu.reflection_cube_srv,
            hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
            view_pos_srv: &self.gpu.targets.view_pos_srv,
            light_diff_srv: &self.gpu.targets.light_diff_srv,
            light_spec_srv: &self.gpu.targets.light_spec_srv,
            rs_cull_back: &self.states.raster.cull_back,
            rs_cull_none: &self.states.raster.cull_none,
            rs_wireframe: &self.states.raster.wireframe,
        };
        let debug_wireframe = frame.options.debug_mode == 7;

        // SAFETY: All 5 G-Buffer RTVs and `depth_dsv` are bound with `ds_gbuffer` Ref 0x20 (Chara/Model).
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(gbuf_rtvs), Some(&self.gpu.targets.depth_dsv));
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x20);
        }

        let mut opaque_draws = 0usize;
        for actor_idx in 0..rt.actors.len() {
            if !rt.actors[actor_idx].visible {
                continue;
            }
            opaque_draws += draw_actor_stage(
                &pctx,
                rt,
                actor_idx,
                CharaDrawStage::OpaqueGBuffer,
                frame.view,
                frame.prev_view,
                debug_wireframe,
            )?;
        }
        self.scene_gpu.has_chara_stencil = opaque_draws > 0;

        let overlay_draws = if opaque_draws > 0 {
            draw_character_gbuffer_overlays(
                &pctx,
                rt,
                gbuf_rtvs,
                frame.view,
                frame.prev_view,
                debug_wireframe,
            )?
        } else {
            0
        };

        // Restore clean G-Buffer blend/DS/VS-SRV state for downstream passes.
        let empty_vs_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        // SAFETY: Clearing VS SRVs 0..4 and restoring retained blend/depth-stencil states is always safe.
        unsafe {
            self.gpu.ctx.VSSetShaderResources(0, Some(&empty_vs_srvs));
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_gbuffer, 0x10);
        }
        Ok(opaque_draws + overlay_draws)
    }
}
