use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::VfxRenderer;
use crate::renderer::vfx::native_apricot::{ApricotShpkKind, pack_apricot_mat4};
use crate::renderer::vfx::submit_native::bindings::{
    bind_apricot_shader_and_resources, build_apricot_request, update_apricot_common_instance_cbs,
    update_cb, upload_apricot_per_frame_cbs,
};
mod evaluate;
use anyhow::Result;
use evaluate::visit_decal_candidates;
use glam::{Mat4, Vec3};
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

pub(super) fn decal_projection(vp: Mat4, world: Mat4) -> Option<(Mat4, Mat4)> {
    let m = vp * world;
    let det = m.determinant();
    if !m.is_finite() || !det.is_finite() || det == 0.0 {
        return None;
    }
    let inv = m.inverse();
    inv.is_finite().then_some((m, inv))
}
impl VfxRenderer {
    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: isolate the existing G-buffer decal submission and resource bindings"
    )]
    pub fn render_gbuffer_decals(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        vp_mat: Mat4,
        proj: Mat4,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_front: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<usize> {
        if self.decal_frame.gbuffer.is_empty() {
            return Ok(0);
        }

        upload_apricot_per_frame_cbs(
            ctx,
            &self.native_apricot,
            vp_mat,
            proj,
            width,
            height,
            1.0,
            0.0,
            cam_near,
            cam_far,
            None,
        )?;
        // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
        unsafe {
            let stride = size_of::<[f32; 4]>() as u32;
            let offset = 0u32;
            ctx.IASetInputLayout(&self.native_apricot.decal_layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native_apricot.decal_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetIndexBuffer(&self.native_apricot.decal_ib, DXGI_FORMAT_R16_UINT, 0);
            ctx.RSSetState(rs_cull_front);
            ctx.OMSetDepthStencilState(ds_disabled, 0);
        }

        let mut draws = 0usize;
        for idx in 0..self.decal_frame.gbuffer.len() {
            let cmd = self.decal_frame.gbuffer[idx];
            #[cfg(test)]
            let _trace = super::super::budget_gpu_tests::enter_command(true);
            let dd = &self.decal_draws[cmd.dd_idx];
            let Some((decal_mvp, inverse)) = decal_projection(vp_mat, cmd.world_mat) else {
                self.decal_frame.stats.gbuffer.invalid_transform += 1;
                self.decal_frame.stats.gbuffer.excluded += 1;
                continue;
            };
            let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
            let Some((vs_idx, ps_idx)) =
                self.native_apricot
                    .variant_for_draw(device, ApricotShpkKind::GBufferDecal, req)
            else {
                self.decal_frame.stats.gbuffer.excluded += 1;
                continue;
            };
            self.decal_frame.stats.gbuffer.cb_maps += update_cb(
                ctx,
                &self.native_apricot.cb_vs_view_proj,
                &pack_apricot_mat4(decal_mvp),
            )?;
            self.decal_frame.stats.gbuffer.cb_maps += update_cb(
                ctx,
                &self.native_apricot.cb_ps_view_proj_inv,
                &pack_apricot_mat4(inverse),
            )?;
            self.decal_frame.stats.gbuffer.cb_maps += update_apricot_common_instance_cbs(
                ctx,
                &self.native_apricot,
                &dd.desc,
                cmd.world_mat,
                cmd.frame,
                cmd.color_sqrt,
                cmd.dist_power,
                width,
                height,
                cam_near,
                cam_far,
                true,
            )?;
            let (vs, ps) = self
                .native_apricot
                .package(ApricotShpkKind::GBufferDecal)?
                .compiled(vs_idx, ps_idx)?;
            bind_apricot_shader_and_resources(
                ctx,
                &self.native_apricot,
                vs,
                ps,
                &dd.desc,
                &dd.tc1_srv,
                &dd.extra,
                &self.white_srv,
                &self.flat_dist_srv,
                &self.flat_normal_srv,
                depth_copy_srv,
                hdr_copy_srv,
                reflection_cube_srv,
                adapted_lum_srv,
                None,
                &self.samplers,
                point_clamp,
                linear_clamp,
            );
            // SAFETY: The prepared command addresses the live geometry and bindings selected for this draw.
            unsafe {
                ctx.OMSetBlendState(
                    self.blend_states.get(&dd.desc, true),
                    Some(&[0.0; 4]),
                    0xFFFF_FFFF,
                );
                ctx.DrawIndexed(36, 0, 0);
            }
            #[cfg(test)]
            super::super::budget_gpu_tests::issued(true, dd.render_bucket, cmd.dd_idx);
            self.decal_frame.stats.gbuffer.submitted += 1;
            draws += 1;
        }
        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }
}

#[derive(Clone, Copy)]
pub(super) enum DecalPass {
    GBuffer,
    Hdr(Option<ApricotRenderBucket>),
}
#[derive(Clone, Copy)]
pub(in crate::renderer) struct DecalView<'a> {
    pub(in crate::renderer) camera_pos: Vec3,
    pub(in crate::renderer) frustum: &'a Frustum,
    pub(in crate::renderer) hiz: Option<&'a HiZOcclusion>,
    pub(in crate::renderer) level_scale: f32,
    pub(in crate::renderer) elapsed_sec: f32,
    pub(in crate::renderer) show_furniture: bool,
}
impl VfxRenderer {
    pub(in crate::renderer) fn prepare_decal_frame(&mut self, view: DecalView, enabled: bool) {
        use crate::renderer::vfx::decal_budget::{
            DecalPassStats, GBUFFER_DECAL_BUDGET, HDR_DECAL_BUDGET,
        };
        self.decal_frame.stats = Default::default();
        self.decal_frame.hdr.clear();
        self.decal_frame.gbuffer.clear();
        if !enabled || self.decal_draws.is_empty() {
            return;
        }
        for (target, budget) in [
            (DecalPass::Hdr(None), HDR_DECAL_BUDGET),
            (DecalPass::GBuffer, GBUFFER_DECAL_BUDGET),
        ] {
            #[cfg(test)]
            let budget = super::super::budget_gpu_tests::override_budget().unwrap_or(budget);
            let (out, stats) = match target {
                DecalPass::GBuffer => (
                    &mut self.decal_frame.gbuffer,
                    &mut self.decal_frame.stats.gbuffer,
                ),
                DecalPass::Hdr(_) => (&mut self.decal_frame.hdr, &mut self.decal_frame.stats.hdr),
            };
            let selector = &mut self.decal_frame.selector;
            let evaluated = visit_decal_candidates(&self.decal_draws, view, target, |candidate| {
                selector.consider(budget, candidate)
            });
            let dropped = selector.finish(out);
            *stats = DecalPassStats {
                eligible: dropped + out.len(),
                excluded: evaluated.excluded,
                invalid_transform: evaluated.invalid_transform,
                budget_dropped: dropped,
                ..Default::default()
            };
        }
    }

    #[cfg(test)]
    fn collect_decals(&mut self, view: DecalView, target: DecalPass) {
        self.prepare_decal_frame(view, true);
        self.decal_cmd_scratch.clear();
        match target {
            DecalPass::GBuffer => self
                .decal_cmd_scratch
                .extend_from_slice(&self.decal_frame.gbuffer),
            DecalPass::Hdr(filter) => {
                self.decal_cmd_scratch
                    .extend(self.decal_frame.hdr.iter().copied().filter(|cmd| {
                        filter.is_none_or(|bucket| {
                            self.decal_draws[cmd.dd_idx].render_bucket == bucket
                        })
                    }))
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/sqpack/decal_particles.rs"]
mod particle_tests;
