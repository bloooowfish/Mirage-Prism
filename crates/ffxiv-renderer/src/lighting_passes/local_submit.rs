use anyhow::Result;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11InputLayout, ID3D11PixelShader, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::{
    BakedLocalShadow, BakedShadowKind, DepthSideMode, LightBankTargets, PreparedLocalLight,
    VolMeshKind,
};
use crate::renderer::Renderer;
use crate::renderer::batches::with_raw_com_slice;
use crate::renderer::camera::pack_common_parameter_scaled;
use crate::renderer::cb_ring::CbWindow;
use crate::renderer::d3d_helpers::{scissor_to_rect, unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::omni_shadow::pack_omni_shadow_param;
use crate::renderer::params::{
    LocalLightPackCamera, ScissorRect, pack_local_light_param_with_slot,
};
use crate::renderer::types::ShadowSoftness;
use crate::scene::{SceneLight, SceneLightShape};

/// Ring size for per-light parameter blocks (128 KiB).
const LOCAL_LIGHT_RING_WINDOWS: usize = 512;
/// Windows one light takes at most: 400-byte light block + 672-byte omni-shadow block.
const LOCAL_LIGHT_MAX_WINDOWS: usize = 5;

struct LocalLightPipeline<'a> {
    vs: &'a ID3D11VertexShader,
    ps: &'a ID3D11PixelShader,
    layout: &'a ID3D11InputLayout,
    use_shadow_cbs: bool,
    use_noao: bool,
    t9: Option<ID3D11ShaderResourceView>,
    t10: Option<ID3D11ShaderResourceView>,
    s8: &'a ID3D11SamplerState,
    s9: &'a ID3D11SamplerState,
}

#[derive(Default)]
struct LocalLightBindCache {
    cur_mesh: Option<VolMeshKind>,
    cur_depth_mode: Option<DepthSideMode>,
    cur_vs_ptr: usize,
    cur_ps_ptr: usize,
    cur_layout_ptr: usize,
    cur_vs_cb_vol: Option<bool>,
    cur_use_shadow_cbs: Option<bool>,
    cur_srv_layout_noao: Option<bool>,
    cur_s8_ptr: usize,
    cur_s9_ptr: usize,
    cur_t9_ptr: usize,
    cur_t10_ptr: usize,
    cur_scissor: Option<ScissorRect>,
}

impl Renderer {
    pub(crate) fn render_local_lights(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let bank = LightBankTargets {
            light_diff_rtv: self.gpu.targets.light_diff_rtv.clone(),
            light_spec_rtv: self.gpu.targets.light_spec_rtv.clone(),
            depth_dsv: self.gpu.targets.depth_dsv.clone(),
            depth_copy_srv: self.gpu.targets.depth_copy_srv.clone(),
            occlusion_srv: active_occlusion_srv.clone(),
            gbuf_0: self.gpu.targets.gbuf_srv[0].clone(),
            gbuf_1: self.gpu.targets.gbuf_srv[1].clone(),
            gbuf_2: self.gpu.targets.gbuf_srv[2].clone(),
            gbuf_3: self.gpu.targets.gbuf_srv[3].clone(),
            gbuf_4: self.gpu.targets.gbuf_srv[4].clone(),
            light_draw_cb: self.states.cb_dir_draw_zero.clone(),
        };
        self.render_local_lights_for_bank(frame, &bank, false)
    }

    fn resolve_shadowed_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        softness: ShadowSoftness,
        entry: &BakedLocalShadow,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        let falloff = l.falloff_type as usize;
        let noao = !l.ssao_omnishadows;
        let p = &self.native;
        let (vs, ps, layout, t10, s9) = match entry.kind {
            BakedShadowKind::Omni => {
                let is_line = l.shape == SceneLightShape::Line;
                let vs = match (is_volume, is_line) {
                    (false, _) => &p.point.vs,
                    (true, true) => &p.line.vol_vs,
                    (true, false) => &p.point.vol_vs,
                };
                let ps = match (is_line, noao) {
                    (true, true) => p.line.shadow_noao_ps.get(softness, falloff),
                    (true, false) => p.line.shadow_ps.get(softness, falloff),
                    (false, true) => p.point.shadow_noao_ps.get(softness, falloff),
                    (false, false) => p.point.shadow_ps.get(softness, falloff),
                };
                let layout = match (is_volume, is_line) {
                    (false, _) => &p.point.layout,
                    (true, true) => &p.line.vol_layout,
                    (true, false) => &p.point.vol_layout,
                };
                let t10 = Some(self.omni_shadows.index_cube_srv.clone());
                (vs, ps, layout, t10, &self.states.point_clamp)
            }
            BakedShadowKind::Spot => {
                let (vs, layout) = if is_volume {
                    (&p.spot.vol_vs, &p.spot.vol_layout)
                } else {
                    (&p.spot.vs, &p.spot.layout)
                };
                let ps = match (noao, l.spot_cone_falloff_deg > 1.0) {
                    (true, true) => p.spot.shadow_noao_ps.get(softness, falloff),
                    (true, false) => p.spot.hard_shadow_noao_ps.get(softness, falloff),
                    (false, true) => p.spot.shadow_ps.get(softness, falloff),
                    (false, false) => p.spot.hard_shadow_ps.get(softness, falloff),
                };
                (vs, ps, layout, None, &self.states.point_clamp)
            }
            BakedShadowKind::Plane => {
                let (vs, layout) = if is_volume {
                    (&p.point.vol_vs, &p.point.vol_layout)
                } else {
                    (&p.plane.vs, &p.plane.layout)
                };
                match gobo_srv {
                    Some(gobo) => {
                        let ps = if noao {
                            p.plane.shadow_gobo_noao_ps.get(softness, falloff)
                        } else {
                            p.plane.shadow_gobo_ps.get(softness, falloff)
                        };
                        (
                            vs,
                            ps,
                            layout,
                            Some(gobo),
                            &self.states.projected_light_sampler,
                        )
                    }
                    None => {
                        let ps = if noao {
                            p.plane.shadow_noao_ps.get(softness, falloff)
                        } else {
                            p.plane.shadow_ps.get(softness, falloff)
                        };
                        (vs, ps, layout, None, &self.states.point_clamp)
                    }
                }
            }
        };
        LocalLightPipeline {
            vs,
            ps,
            layout,
            use_shadow_cbs: true,
            use_noao: noao,
            t9: Some(entry.srv.clone()),
            t10,
            s8: &self.states.shadow_cmp_sampler,
            s9,
        }
    }

    fn resolve_unshadowed_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        let falloff = l.falloff_type as usize;
        let p = &self.native;
        let (vs, ps, layout, t9, s8) = match l.shape {
            SceneLightShape::Spot => {
                let (vs, layout) = if is_volume {
                    (&p.spot.vol_vs, &p.spot.vol_layout)
                } else {
                    (&p.spot.vs, &p.spot.layout)
                };
                let ps = if l.spot_cone_falloff_deg > 1.0 {
                    &p.spot.ps[falloff]
                } else {
                    &p.spot.hard_ps[falloff]
                };
                (vs, ps, layout, None, &self.states.shadow_cmp_sampler)
            }
            SceneLightShape::Flat => {
                let (vs, layout) = if is_volume {
                    (&p.point.vol_vs, &p.point.vol_layout)
                } else {
                    (&p.plane.vs, &p.plane.layout)
                };
                if let Some(gobo) = gobo_srv {
                    (
                        vs,
                        &p.plane.gobo_ps[falloff],
                        layout,
                        Some(gobo),
                        &self.states.projected_light_sampler,
                    )
                } else {
                    (
                        vs,
                        &p.plane.ps[falloff],
                        layout,
                        None,
                        &self.states.shadow_cmp_sampler,
                    )
                }
            }
            SceneLightShape::Point => {
                let (vs, layout) = if is_volume {
                    (&p.point.vol_vs, &p.point.vol_layout)
                } else {
                    (&p.point.vs, &p.point.layout)
                };
                (
                    vs,
                    &p.point.ps[falloff],
                    layout,
                    None,
                    &self.states.shadow_cmp_sampler,
                )
            }
            SceneLightShape::Line => {
                let (vs, layout) = if is_volume {
                    (&p.line.vol_vs, &p.line.vol_layout)
                } else {
                    (&p.point.vs, &p.point.layout)
                };
                (
                    vs,
                    &p.line.ps[falloff],
                    layout,
                    None,
                    &self.states.shadow_cmp_sampler,
                )
            }
        };
        LocalLightPipeline {
            vs,
            ps,
            layout,
            use_shadow_cbs: false,
            use_noao: false,
            t9,
            t10: None,
            s8,
            s9: &self.states.point_clamp,
        }
    }

    fn resolve_local_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        softness: ShadowSoftness,
        shadow_entry: Option<&BakedLocalShadow>,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        if let Some(entry) = shadow_entry {
            self.resolve_shadowed_light_pipeline(l, is_volume, softness, entry, gobo_srv)
        } else {
            self.resolve_unshadowed_light_pipeline(l, is_volume, gobo_srv)
        }
    }

    fn bind_local_light_srv_layout(
        &self,
        bank: &LightBankTargets,
        use_noao: bool,
        cache: &mut LocalLightBindCache,
    ) {
        if cache.cur_srv_layout_noao == Some(use_noao) {
            return;
        }
        // SAFETY: All bound SRVs and samplers belong to this context's device and match the
        // selected no-AO vs AO-enabled retail local-light shader signature.
        unsafe {
            if use_noao {
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(bank.depth_copy_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(bank.gbuf_0.clone()),
                        Some(bank.gbuf_1.clone()),
                        Some(bank.gbuf_2.clone()),
                        Some(bank.gbuf_4.clone()),
                        Some(self.states.attenuation_lut_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            } else {
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(bank.depth_copy_srv.clone()),
                        Some(bank.occlusion_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(bank.gbuf_0.clone()),
                        Some(bank.gbuf_1.clone()),
                        Some(bank.gbuf_2.clone()),
                        Some(bank.gbuf_3.clone()),
                        Some(bank.gbuf_4.clone()),
                        Some(self.states.attenuation_lut_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            }
        }
        cache.cur_srv_layout_noao = Some(use_noao);
        cache.cur_s8_ptr = usize::MAX;
        cache.cur_s9_ptr = usize::MAX;
        cache.cur_t9_ptr = usize::MAX;
        cache.cur_t10_ptr = usize::MAX;
    }

    fn bind_local_light_state(
        &self,
        bank: &LightBankTargets,
        item: &PreparedLocalLight,
        pipe: LocalLightPipeline<'_>,
        cache: &mut LocalLightBindCache,
    ) {
        let is_volume = item.vol_mesh != VolMeshKind::Quad;
        self.bind_local_light_srv_layout(bank, pipe.use_noao, cache);
        // SAFETY: The scissor rectangle lives through the call. Each volume selects a matching VB,
        // u16 IB, index count and input layout; its shader tables retain the optional shadow and
        // gobo views.
        unsafe {
            if cache.cur_scissor != Some(item.scissor) {
                self.gpu
                    .ctx
                    .RSSetScissorRects(Some(&[scissor_to_rect(item.scissor)]));
                cache.cur_scissor = Some(item.scissor);
            }
            if cache.cur_depth_mode != Some(item.depth_mode) {
                let (rs, ds) = match item.depth_mode {
                    DepthSideMode::Front => (
                        &self.states.raster.cull_back_scissor,
                        &self.states.ds_local_light_front,
                    ),
                    DepthSideMode::Back => (
                        &self.states.raster.cull_front_scissor,
                        &self.states.ds_local_light_back,
                    ),
                    DepthSideMode::Quad => (
                        &self.states.raster.cull_back_scissor,
                        &self.states.ds_local_light,
                    ),
                };
                self.gpu.ctx.RSSetState(rs);
                self.gpu.ctx.OMSetDepthStencilState(ds, 0);
                cache.cur_depth_mode = Some(item.depth_mode);
            }
            if cache.cur_mesh != Some(item.vol_mesh) {
                let (vb, ib) = match item.vol_mesh {
                    VolMeshKind::Quad => (&self.native.meshes.quad_vb, &self.native.meshes.quad_ib),
                    VolMeshKind::Sphere => {
                        (&self.native.meshes.sphere_vb, &self.native.meshes.sphere_ib)
                    }
                    VolMeshKind::Cone => (&self.native.meshes.cone_vb, &self.native.meshes.cone_ib),
                    VolMeshKind::Box => (&self.native.meshes.box_vb, &self.native.meshes.box_ib),
                };
                let (vb_stride, vb_off) = (12u32, 0u32);
                self.gpu.ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(vb.clone())),
                    Some(&vb_stride),
                    Some(&vb_off),
                );
                self.gpu.ctx.IASetIndexBuffer(ib, DXGI_FORMAT_R16_UINT, 0);
                cache.cur_mesh = Some(item.vol_mesh);
            }
            let layout_ptr = pipe.layout.as_raw() as usize;
            if cache.cur_layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(pipe.layout);
                cache.cur_layout_ptr = layout_ptr;
            }
            let vs_ptr = pipe.vs.as_raw() as usize;
            if cache.cur_vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(pipe.vs, None);
                cache.cur_vs_ptr = vs_ptr;
            }
            let ps_ptr = pipe.ps.as_raw() as usize;
            if cache.cur_ps_ptr != ps_ptr {
                self.gpu.ctx.PSSetShader(pipe.ps, None);
                cache.cur_ps_ptr = ps_ptr;
            }
            if cache.cur_vs_cb_vol != Some(is_volume) {
                let vs_cb = if is_volume {
                    self.scratch.cb_dir_light.clone()
                } else {
                    self.scratch.cb_common.clone()
                };
                self.gpu.ctx.VSSetConstantBuffers(0, Some(&[Some(vs_cb)]));
                cache.cur_vs_cb_vol = Some(is_volume);
            }
            if cache.cur_use_shadow_cbs != Some(pipe.use_shadow_cbs) {
                if pipe.use_shadow_cbs {
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(bank.light_draw_cb.clone()),
                            Some(self.states.cb_shadow_bias.clone()),
                            Some(self.scratch.cb_omni_shadow.clone()),
                        ]),
                    );
                } else {
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(bank.light_draw_cb.clone()),
                        ]),
                    );
                }
                cache.cur_use_shadow_cbs = Some(pipe.use_shadow_cbs);
            }
            let s8_ptr = pipe.s8.as_raw() as usize;
            let s9_ptr = pipe.s9.as_raw() as usize;
            if cache.cur_s8_ptr != s8_ptr || cache.cur_s9_ptr != s9_ptr {
                let slot = if pipe.use_noao { 6 } else { 8 };
                self.gpu
                    .ctx
                    .PSSetSamplers(slot, Some(&[Some(pipe.s8.clone()), Some(pipe.s9.clone())]));
                cache.cur_s8_ptr = s8_ptr;
                cache.cur_s9_ptr = s9_ptr;
            }
            let t9_ptr = pipe.t9.as_ref().map_or(0, |s| s.as_raw() as usize);
            let t10_ptr = pipe.t10.as_ref().map_or(0, |s| s.as_raw() as usize);
            if cache.cur_t9_ptr != t9_ptr || cache.cur_t10_ptr != t10_ptr {
                if pipe.use_noao {
                    self.gpu
                        .ctx
                        .PSSetShaderResources(7, Some(&[pipe.t9, pipe.t10, None, None]));
                } else {
                    self.gpu
                        .ctx
                        .PSSetShaderResources(9, Some(&[pipe.t9, pipe.t10]));
                }
                cache.cur_t9_ptr = t9_ptr;
                cache.cur_t10_ptr = t10_ptr;
            }
        }
    }

    pub(super) fn render_local_lights_for_bank(
        &mut self,
        frame: &FrameInputs<'_>,
        bank: &LightBankTargets,
        use_bank1_filter: bool,
    ) -> Result<()> {
        let FrameInputs {
            view,
            proj,
            eval_env,
            w,
            h,
            options,
            ..
        } = *frame;

        if !options.scene.enable_point_lights || self.scene_gpu.scene_lights.is_empty() {
            return Ok(());
        }
        self.collect_visible_local_lights(frame, use_bank1_filter);
        if !use_bank1_filter
            && let Some(profiler) = self.profiler.as_mut().filter(|p| p.is_recording())
        {
            profiler.note_local_lights(super::local_cull::local_light_path_stats(
                &self.scratch.local_lights_scratch,
            ));
        }
        if self.scratch.local_lights_scratch.is_empty() {
            return Ok(());
        }
        let lights = &self.scene_gpu.scene_lights;
        let gobos = &self.scene_gpu.light_gobo_srvs;
        let omni = &self.omni_shadows;
        let omni_en = options.shadow.omni_enabled;
        self.scratch.local_lights_scratch.sort_unstable_by(|a, b| {
            local_light_entry_sort_key(a, lights, gobos, omni, omni_en)
                .cmp(&local_light_entry_sort_key(b, lights, gobos, omni, omni_en))
        });

        unbind_ps_srvs(&self.gpu.ctx);
        let light_rtvs = [
            Some(bank.light_diff_rtv.clone()),
            Some(bank.light_spec_rtv.clone()),
        ];
        // SAFETY: Both selected light-bank RTVs match its DSV.
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&bank.depth_dsv));
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        let common_light = pack_common_parameter_scaled(
            w,
            h,
            0.9999,
            1.0,
            crate::assets::env::normalized_glare(eval_env.glare_inputs),
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_common, &common_light)?;
        let cam = (view, view.inverse(), proj * view);
        let mut cache = LocalLightBindCache::default();
        let count = self.scratch.local_lights_scratch.len();
        let mut next = 0;
        while next < count {
            let end = self.stage_local_light_chunk(frame, next, cam)?;
            if end > next {
                for idx in next..end {
                    let windows = self.scratch.local_light_windows[idx - next];
                    self.draw_local_light(frame, bank, idx, Some(windows), &mut cache);
                }
                next = end;
            } else {
                let (lp_bytes, omni_bytes) = self.pack_local_light_blocks(frame, next, cam);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_bytes)?;
                if let Some(omni_bytes) = omni_bytes {
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_omni_shadow,
                        &omni_bytes,
                    )?;
                }
                self.draw_local_light(frame, bank, next, None, &mut cache);
                next += 1;
            }
        }
        // SAFETY: The renderer retains the back-face rasterizer state used to restore rasterization
        // after the local-light scissor pass.
        unsafe {
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
        }
        Ok(())
    }
    fn local_light_shadow(
        &self,
        frame: &FrameInputs<'_>,
        light_idx: usize,
    ) -> Option<&BakedLocalShadow> {
        if frame.options.shadow.omni_enabled {
            self.omni_shadows.get_for_light(light_idx)
        } else {
            None
        }
    }

    /// Light parameter block (and omni-shadow block for shadowed lights) of one visible light.
    fn pack_local_light_blocks(
        &self,
        frame: &FrameInputs<'_>,
        idx: usize,
        (view, inv_view, vp_mat): (Mat4, Mat4, Mat4),
    ) -> ([u8; 400], Option<[u8; 672]>) {
        let item = self.scratch.local_lights_scratch[idx];
        let l = &self.scene_gpu.scene_lights[item.light_idx];
        let shadow_entry = self.local_light_shadow(frame, item.light_idx);
        let vol_wvp = if item.vol_mesh == VolMeshKind::Quad {
            Mat4::IDENTITY
        } else {
            vp_mat * item.vol_world
        };
        let lp_bytes = pack_local_light_param_with_slot(
            l,
            frame.eval_env,
            &LocalLightPackCamera {
                view,
                inv_cam_view: inv_view,
                vol_wvp,
            },
            item.l_scale,
            shadow_entry.map_or(0.0, |e| e.fade),
            shadow_entry.and_then(|e| e.tier0_slot),
        );
        let omni_bytes = shadow_entry.map(|entry| pack_omni_shadow_param(entry, inv_view));
        (lp_bytes, omni_bytes)
    }

    /// Packs the blocks of lights `start..` into the ring until it is full and uploads them
    /// with one map. Returns the end of the chunk, or `start` when no ring is available.
    fn stage_local_light_chunk(
        &mut self,
        frame: &FrameInputs<'_>,
        start: usize,
        cam: (Mat4, Mat4, Mat4),
    ) -> Result<usize> {
        if !self.scratch.local_light_ring.probe(
            &self.gpu.device,
            &self.gpu.ctx,
            LOCAL_LIGHT_RING_WINDOWS,
        ) {
            return Ok(start);
        }
        let mut windows = std::mem::take(&mut self.scratch.local_light_windows);
        windows.clear();
        self.scratch.local_light_ring.staging_mut().clear();
        let mut end = start;
        while end < self.scratch.local_lights_scratch.len()
            && self.scratch.local_light_ring.remaining_windows() >= LOCAL_LIGHT_MAX_WINDOWS
        {
            let (lp_bytes, omni_bytes) = self.pack_local_light_blocks(frame, end, cam);
            let staging = self.scratch.local_light_ring.staging_mut();
            let Some(dir) = staging.push(&lp_bytes) else {
                break;
            };
            let omni = match omni_bytes {
                Some(bytes) => match staging.push(&bytes) {
                    Some(window) => Some(window),
                    None => break,
                },
                None => None,
            };
            windows.push((dir, omni));
            end += 1;
        }
        self.scratch.local_light_windows = windows;
        self.scratch.local_light_ring.upload(&self.gpu.ctx)?;
        Ok(end)
    }

    /// Binds and draws one visible light. `windows` locate its blocks in the uploaded ring;
    /// `None` means they were just mapped into `cb_dir_light` / `cb_omni_shadow`.
    fn draw_local_light(
        &self,
        frame: &FrameInputs<'_>,
        bank: &LightBankTargets,
        idx: usize,
        windows: Option<(CbWindow, Option<CbWindow>)>,
        cache: &mut LocalLightBindCache,
    ) {
        let item = self.scratch.local_lights_scratch[idx];
        let l = &self.scene_gpu.scene_lights[item.light_idx];
        let shadow_entry = self.local_light_shadow(frame, item.light_idx);
        let is_volume = item.vol_mesh != VolMeshKind::Quad;
        let gobo_srv = self
            .scene_gpu
            .light_gobo_srvs
            .get(item.light_idx)
            .and_then(|g| g.clone());
        let pipe = self.resolve_local_light_pipeline(
            l,
            is_volume,
            frame.options.shadow.softness,
            shadow_entry,
            gobo_srv,
        );
        let use_shadow_cbs = pipe.use_shadow_cbs;
        self.bind_local_light_state(bank, &item, pipe, cache);
        if let Some((dir, omni)) = windows {
            self.bind_local_light_windows(is_volume, dir, omni.filter(|_| use_shadow_cbs));
        }
        let idx_count = match item.vol_mesh {
            VolMeshKind::Quad => 6,
            VolMeshKind::Sphere => self.native.meshes.sphere_index_count,
            VolMeshKind::Cone => self.native.meshes.cone_index_count,
            VolMeshKind::Box => self.native.meshes.box_index_count,
        };
        // SAFETY: The matching volume VB, u16 IB, input layout, shaders, and CBs are bound.
        unsafe {
            self.gpu.ctx.DrawIndexed(idx_count, 0, 0);
        }
    }

    /// Points the light-parameter slots (PS b2, VS b0 for volumes) and the omni-shadow slot
    /// (PS b5) at this light's ring windows, over the whole-buffer bindings of
    /// `bind_local_light_state`.
    fn bind_local_light_windows(&self, is_volume: bool, dir: CbWindow, omni: Option<CbWindow>) {
        let Some(ring) = self.scratch.local_light_ring.ring() else {
            return;
        };
        let raws = [ring.buffer().as_raw()];
        let ctx1 = ring.ctx1();
        // SAFETY: The ring buffer is owned by `self.scratch` and outlives these calls; every
        // window is 16-constant aligned and lies inside the uploaded ring allocation.
        unsafe {
            with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
                ctx1.PSSetConstantBuffers1(
                    2,
                    1,
                    Some(bufs.as_ptr()),
                    Some(&dir.first),
                    Some(&dir.count),
                );
                if is_volume {
                    ctx1.VSSetConstantBuffers1(
                        0,
                        1,
                        Some(bufs.as_ptr()),
                        Some(&dir.first),
                        Some(&dir.count),
                    );
                }
                if let Some(omni) = omni {
                    ctx1.PSSetConstantBuffers1(
                        5,
                        1,
                        Some(bufs.as_ptr()),
                        Some(&omni.first),
                        Some(&omni.count),
                    );
                }
            });
        }
    }
}

pub(crate) fn local_light_sort_key<'a>(
    item: &PreparedLocalLight,
    light: &'a SceneLight,
    has_shadow: bool,
    has_gobo: bool,
) -> (
    bool,
    bool,
    u8,
    u8,
    bool,
    u8,
    VolMeshKind,
    Option<&'a str>,
    usize,
) {
    // Same rule as `resolve_shadowed_light_pipeline`, so lights sharing an SRV layout sort together.
    let noao = has_shadow && !light.ssao_omnishadows;
    let hard_spot = light.shape == SceneLightShape::Spot && light.spot_cone_falloff_deg <= 1.0;
    let depth_key = match item.depth_mode {
        DepthSideMode::Front => 0u8,
        DepthSideMode::Back => 1,
        DepthSideMode::Quad => 2,
    };
    let gobo_key = has_gobo.then(|| light.texture_path.as_deref().unwrap_or(""));
    (
        noao,
        has_shadow,
        light.shape as u8,
        light.falloff_type as u8,
        hard_spot,
        depth_key,
        item.vol_mesh,
        gobo_key,
        item.light_idx,
    )
}

fn local_light_entry_sort_key<'a>(
    item: &PreparedLocalLight,
    lights: &'a [SceneLight],
    gobos: &[Option<ID3D11ShaderResourceView>],
    omni: &crate::omni_shadow::OmniShadowBank,
    omni_en: bool,
) -> (
    bool,
    bool,
    u8,
    u8,
    bool,
    u8,
    VolMeshKind,
    Option<&'a str>,
    usize,
) {
    let light = &lights[item.light_idx];
    let has_shadow = omni_en && omni.get_for_light(item.light_idx).is_some();
    let has_gobo = gobos.get(item.light_idx).is_some_and(Option::is_some);
    local_light_sort_key(item, light, has_shadow, has_gobo)
}
