use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::native_apricot::{ApricotCbSlot, ApricotShpkKind, pack_apricot_mat4};
use crate::renderer::vfx::submit_native::PlannedDraw;
use crate::renderer::vfx::submit_native::bindings::{
    ApricotBindArgs, ApricotFrameCbArgs, ApricotInstanceCbArgs, VfxBindCache,
    bind_apricot_shader_and_resources, update_apricot_common_instance_cbs,
    upload_apricot_per_frame_cbs,
};
use crate::renderer::vfx::{VfxDecalFrame, VfxRenderer};
mod evaluate;
use anyhow::Result;
use evaluate::visit_decal_candidates;
use glam::{Mat4, Vec3};
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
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
    pub fn render_gbuffer_decals(&mut self, frame: &VfxDecalFrame<'_>) -> Result<usize> {
        let VfxDecalFrame {
            device,
            ctx,
            ds_disabled,
            rs_cull_front,
            ..
        } = *frame;
        if self.decal_frame.gbuffer.is_empty() {
            return Ok(0);
        }

        upload_apricot_per_frame_cbs(
            &self.native_apricot,
            &mut self.scratch.cb_cache,
            &ApricotFrameCbArgs::from_decal_frame(frame),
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

        let mut bind_cache = VfxBindCache::default();
        let count = self.decal_frame.gbuffer.len();
        let draws = self.submit_chunked(
            (device, ctx),
            count,
            |vfx, i| vfx.plan_gbuffer_decal(frame, i),
            |vfx, draw| vfx.issue_gbuffer_decal(frame, draw, &mut bind_cache),
        )?;
        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }

    fn plan_gbuffer_decal(
        &mut self,
        frame: &VfxDecalFrame<'_>,
        i: usize,
    ) -> Result<Option<PlannedDraw>> {
        let cmd = self.decal_frame.gbuffer[i];
        #[cfg(any(test, feature = "test-hooks"))]
        let _trace = super::super::decal_trace::enter_command(true);
        let Some((decal_mvp, inverse)) = decal_projection(frame.vp_mat, cmd.world_mat) else {
            self.decal_frame.stats.gbuffer.invalid_transform += 1;
            self.decal_frame.stats.gbuffer.excluded += 1;
            return Ok(None);
        };
        let Some(variant) =
            self.decal_variant(frame.device, cmd.dd_idx, ApricotShpkKind::GBufferDecal)
        else {
            self.decal_frame.stats.gbuffer.excluded += 1;
            return Ok(None);
        };
        let dd = &self.decal_draws[cmd.dd_idx];
        let cache = &mut self.scratch.cb_cache;
        let native = &self.native_apricot;
        let maps = cache.write(
            frame.ctx,
            native,
            ApricotCbSlot::VsViewProj,
            &pack_apricot_mat4(decal_mvp),
        )? + cache.write(
            frame.ctx,
            native,
            ApricotCbSlot::PsViewProjInv,
            &pack_apricot_mat4(inverse),
        )? + update_apricot_common_instance_cbs(
            native,
            cache,
            &ApricotInstanceCbArgs {
                ctx: frame.ctx,
                desc: &dd.desc,
                world: cmd.world_mat,
                frame: cmd.frame,
                color_sqrt: cmd.color_sqrt,
                dist_power: cmd.dist_power,
                width: frame.width,
                height: frame.height,
                cam_near: frame.cam_near,
                cam_far: frame.cam_far,
                decal_centered: true,
            },
        )?;
        self.decal_frame.stats.gbuffer.cb_maps += maps;
        Ok(Some(PlannedDraw {
            item: i,
            variant,
            cbs: self.scratch.cb_cache.bindings(),
        }))
    }

    fn issue_gbuffer_decal(
        &mut self,
        frame: &VfxDecalFrame<'_>,
        draw: &PlannedDraw,
        bind_cache: &mut VfxBindCache,
    ) -> Result<()> {
        let cmd = self.decal_frame.gbuffer[draw.item];
        let dd = &self.decal_draws[cmd.dd_idx];
        let (vs, ps) = self
            .native_apricot
            .package(ApricotShpkKind::GBufferDecal)?
            .compiled(draw.variant.0, draw.variant.1)?;
        bind_apricot_shader_and_resources(
            &self.native_apricot,
            &ApricotBindArgs {
                ctx: frame.ctx,
                vs,
                ps,
                desc: &dd.desc,
                tc1_srv: &dd.tc1_srv,
                extra: &dd.extra,
                white_srv: &self.white_srv,
                flat_dist_srv: &self.gpu_res.flat_dist_srv,
                flat_normal_srv: &self.gpu_res.flat_normal_srv,
                depth_copy_srv: frame.depth_copy_srv,
                hdr_copy_srv: frame.hdr_copy_srv,
                reflection_cube_srv: frame.reflection_cube_srv,
                adapted_lum_srv: frame.adapted_lum_srv,
                dof_lut_override: None,
                samplers: &self.gpu_res.samplers,
                point_clamp: frame.point_clamp,
                linear_clamp: frame.linear_clamp,
                cbs: (&self.scratch.cb_cache, &draw.cbs),
            },
            bind_cache,
        );
        bind_cache.set_blend(frame.ctx, self.gpu_res.blend_states.get(&dd.desc, true));
        // SAFETY: The bound decal geometry, shaders and resources were selected for this draw.
        unsafe {
            frame.ctx.DrawIndexed(36, 0, 0);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        super::super::decal_trace::issued(true, dd.render_bucket, cmd.dd_idx);
        self.decal_frame.stats.gbuffer.submitted += 1;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DecalPass {
    GBuffer,
    Hdr(Option<ApricotRenderBucket>),
}
#[derive(Clone, Copy)]
pub(crate) struct DecalView<'a> {
    pub(crate) camera_pos: Vec3,
    pub(crate) frustum: &'a Frustum,
    pub(crate) hiz: Option<&'a HiZOcclusion>,
    pub(crate) level_scale: f32,
    pub(crate) elapsed_sec: f32,
    pub(crate) show_furniture: bool,
}
impl VfxRenderer {
    /// Per-frame VFX preparation: selects this frame's decals and drops last frame's prepared
    /// model lights (the first model bucket of the frame rebuilds them once).
    pub(crate) fn prepare_decal_frame(&mut self, view: DecalView, enabled: bool) {
        use crate::renderer::vfx::decal_budget::{
            DecalPassStats, GBUFFER_DECAL_BUDGET, HDR_DECAL_BUDGET,
        };
        self.scratch.lights_prepared = false;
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
            #[cfg(any(test, feature = "test-hooks"))]
            let budget = super::super::decal_trace::override_budget().unwrap_or(budget);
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
    pub(crate) fn collect_decals(&mut self, view: DecalView, target: DecalPass) {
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
