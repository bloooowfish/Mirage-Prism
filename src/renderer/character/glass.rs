//! Post-composite forward character glass & transparency pass (`PASS_BG_GLASS = 0xC885BBD3`
//! for `characterglass.shpk` spectacles/crystals and `charactertransparency.shpk` translucent cloth).

use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::passes::{CharaPassCtx, bind_chara_dummy_vbs, draw_actor_stage};
use crate::renderer::Renderer;
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::pack_ambient_param_single;
use crate::scene::character::material_plan::CharaDrawStage;

fn pack_chara_screen_param(w: f32, h: f32) -> [u8; 48] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let rows: [[f32; 4]; 3] = [
        [w, h, inv_w, inv_h],
        [w, h, inv_w, inv_h],
        [1.0, 1.0, 1.0, 1.0],
    ];
    let mut out = [0u8; 48];
    out.copy_from_slice(cast_slice(&rows));
    out
}

impl Renderer {
    /// Renders `characterglass.shpk` and `charactertransparency.shpk` into `hdr_rtv` + read-only
    /// `depth_dsv` after `bg_composite` and forward BG transparency. Zero-overhead when no visible
    /// characters carry `ForwardGlass` draws.
    pub(in crate::renderer) fn render_character_glass_pass(
        &mut self,
        frame: &FrameInputs<'_>,
    ) -> Result<usize> {
        let has_glass = self.scene_gpu.characters.as_ref().is_some_and(|rt| {
            rt.actors.iter().any(|a| {
                a.visible
                    && a.draws
                        .iter()
                        .any(|d| d.mat.stage == CharaDrawStage::ForwardGlass)
            })
        });
        if !has_glass {
            return Ok(0);
        }

        // Snapshot HDR output into `hdr_copy_tex` so `characterglass.shpk` can refract
        // `g_SamplerFinalColor` even when SSR/Fog are disabled.
        unbind_ps_srvs(&self.gpu.ctx);
        // SAFETY: PS SRVs and OM targets are unbound before copying identical-format HDR textures.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu
                .ctx
                .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
        }

        let env_loc_idx = self
            .scene_gpu
            .env
            .select_env_location_slice(frame.camera.pos) as u32;
        let single_amb = pack_ambient_param_single(
            &self.scene_gpu.env,
            frame.eval_env,
            frame.view,
            frame.level_scale,
            self.scene_gpu.has_cubemap,
            self.scene_gpu.reflection_mapping.physical(env_loc_idx),
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_ambient_single, &single_amb)?;

        let screen_bytes = pack_chara_screen_param(frame.w, frame.h);
        let Some(mut rt) = self.scene_gpu.characters.take() else {
            return Ok(0);
        };

        let result = (|| -> Result<usize> {
            update_dynamic_buffer(&self.gpu.ctx, &rt.res.cb_screen_param, &screen_bytes)?;

            // SAFETY: HDR color RTV + matching read-only depth DSV, alpha blend, viewport, and
            // dummy VBs on slots 3..4 are retained on `Renderer`.
            unsafe {
                self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
                self.gpu.ctx.OMSetRenderTargets(
                    Some(&[Some(self.gpu.targets.hdr_rtv.clone())]),
                    Some(&self.gpu.targets.depth_dsv),
                );
                self.gpu.ctx.OMSetBlendState(
                    &self.states.bs_alpha_hdr,
                    Some(&[0.0; 4]),
                    0xFFFF_FFFF,
                );
                self.gpu
                    .ctx
                    .OMSetDepthStencilState(&self.states.ds_depth_read_only, 0);
                self.gpu
                    .ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            bind_chara_dummy_vbs(
                &self.gpu.ctx,
                &self.states.dummy_vb_white,
                &self.states.dummy_vb_zero,
            );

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

            let mut draws = 0usize;
            for actor_idx in 0..rt.actors.len() {
                if !rt.actors[actor_idx].visible
                    || !rt.actors[actor_idx]
                        .draws
                        .iter()
                        .any(|d| d.mat.stage == CharaDrawStage::ForwardGlass)
                {
                    continue;
                }
                draws += draw_actor_stage(
                    &pctx,
                    &mut rt,
                    actor_idx,
                    CharaDrawStage::ForwardGlass,
                    frame.view,
                    frame.prev_view,
                    debug_wireframe,
                )?;
            }

            let empty_vs_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
            // SAFETY: Clearing VS SRVs 0..4 and PS SRVs avoids resource hazards in later passes.
            unsafe {
                self.gpu.ctx.VSSetShaderResources(0, Some(&empty_vs_srvs));
            }
            unbind_ps_srvs(&self.gpu.ctx);
            Ok(draws)
        })();

        self.scene_gpu.characters = Some(rt);
        result
    }
}
