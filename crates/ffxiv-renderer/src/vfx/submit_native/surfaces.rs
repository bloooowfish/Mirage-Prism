use crate::assets::avfx::AvfxParticleDesc;
use crate::renderer::vfx::native_apricot::{
    ApricotCbSlot, ApricotPowderVertex, ApricotShapeVertex, ApricotShpkKind, pack_apricot_mat4,
};
use crate::renderer::vfx::submit_native::bindings::{
    ApricotBindArgs, ApricotInstanceCbArgs, VfxBindCache, bind_apricot_shader_and_resources,
    build_apricot_request, sync_document_spfr, update_apricot_common_instance_cbs,
};
use crate::renderer::vfx::submit_native::{PlannedDraw, VfxFrame};
use crate::renderer::vfx::{VfxExtraTexSrvs, VfxRenderer};
use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11ShaderResourceView};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

/// The two camera-facing particle kinds sharing one submission path.
#[derive(Clone, Copy)]
enum QuadKind {
    Powder,
    Shape,
}

impl QuadKind {
    fn shpk(self) -> ApricotShpkKind {
        match self {
            Self::Powder => ApricotShpkKind::Powder,
            Self::Shape => ApricotShpkKind::Shape,
        }
    }
}

/// Per-draw texture sources shared by every Apricot draw kind.
pub(super) struct DrawSource<'a> {
    pub(super) desc: &'a AvfxParticleDesc,
    pub(super) tc1_srv: &'a ID3D11ShaderResourceView,
    pub(super) extra: &'a VfxExtraTexSrvs,
}

impl VfxRenderer {
    /// Binds the resolved shaders and every resource of a planned draw in `pass`.
    pub(super) fn bind_planned_draw(
        &self,
        pass: &VfxFrame,
        (kind, draw): (ApricotShpkKind, &PlannedDraw),
        src: &DrawSource<'_>,
        bind_cache: &mut VfxBindCache,
    ) -> Result<()> {
        let (vs, ps) = self
            .native_apricot
            .package(kind)?
            .compiled(draw.variant.0, draw.variant.1)?;
        bind_apricot_shader_and_resources(
            &self.native_apricot,
            &ApricotBindArgs {
                ctx: pass.ctx,
                vs,
                ps,
                desc: src.desc,
                tc1_srv: src.tc1_srv,
                extra: src.extra,
                white_srv: &self.white_srv,
                flat_dist_srv: &self.gpu_res.flat_dist_srv,
                flat_normal_srv: &self.gpu_res.flat_normal_srv,
                depth_copy_srv: pass.depth_copy_srv,
                hdr_copy_srv: pass.hdr_copy_srv,
                reflection_cube_srv: pass.reflection_cube_srv,
                adapted_lum_srv: pass.adapted_lum_srv,
                dof_lut_override: pass.dof_lut_override.map(|(srv, _, _)| srv),
                samplers: &self.gpu_res.samplers,
                point_clamp: pass.point_clamp,
                linear_clamp: pass.linear_clamp,
                cbs: (&self.scratch.cb_cache, &draw.cbs),
            },
            bind_cache,
        );
        Ok(())
    }

    pub(super) fn submit_powder(&mut self, pass: &VfxFrame) -> Result<usize> {
        if self.scratch.powder_ranges_scratch.is_empty() {
            return Ok(0);
        }
        let VfxFrame {
            cam_true_up,
            cam_right,
            ..
        } = *pass;
        let cam_fwd = cam_right.cross(cam_true_up).normalize_or(Vec3::Z);
        let billboard_world = Mat4::from_cols(
            cam_right.extend(0.0),
            cam_true_up.extend(0.0),
            cam_fwd.extend(0.0),
            Vec4::W,
        );
        let vb = self.native_apricot.powder_vb.clone();
        self.submit_quads(pass, QuadKind::Powder, billboard_world, &vb)
    }

    pub(super) fn submit_shapes(&mut self, pass: &VfxFrame) -> Result<usize> {
        if self.scratch.shape_ranges_scratch.is_empty() {
            return Ok(0);
        }
        let vb = self.native_apricot.shape_vb.clone();
        self.submit_quads(pass, QuadKind::Shape, Mat4::IDENTITY, &vb)
    }

    fn submit_quads(
        &mut self,
        pass: &VfxFrame,
        kind: QuadKind,
        world: Mat4,
        vb: &ID3D11Buffer,
    ) -> Result<usize> {
        let (layout, stride, count) = match kind {
            QuadKind::Powder => (
                &self.native_apricot.powder_layout,
                size_of::<ApricotPowderVertex>(),
                self.scratch.powder_ranges_scratch.len(),
            ),
            QuadKind::Shape => (
                &self.native_apricot.shape_layout,
                size_of::<ApricotShapeVertex>(),
                self.scratch.shape_ranges_scratch.len(),
            ),
        };
        // SAFETY: The layout, vertex buffer and rasterizer state belong to this device and the
        // stride/offset locals outlive the calls.
        unsafe {
            let stride = stride as u32;
            let offset = 0u32;
            pass.ctx.IASetInputLayout(layout);
            pass.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            pass.ctx.RSSetState(pass.rs_cull_none);
        }
        let mut bind_cache = VfxBindCache::default();
        self.submit_chunked(
            (pass.device, pass.ctx),
            count,
            |vfx, i| vfx.plan_quad_draw(pass, kind, world, i),
            |vfx, draw| vfx.issue_quad_draw(pass, kind, draw, &mut bind_cache),
        )
    }

    fn quad_variant(
        &mut self,
        pass: &VfxFrame,
        kind: QuadKind,
        em_idx: usize,
    ) -> Option<(u32, u32)> {
        let em = &mut self.quad_emitters[em_idx];
        let cached = match kind {
            QuadKind::Powder => &mut em.cached_powder_variant,
            QuadKind::Shape => &mut em.cached_shape_variant,
        };
        if let Some(pair) = *cached {
            return Some(pair);
        }
        let uv_scale_1000 = matches!(kind, QuadKind::Shape);
        let req = build_apricot_request(&em.desc, &em.extra, false, 0, uv_scale_1000);
        let pair = self
            .native_apricot
            .variant_for_draw(pass.device, kind.shpk(), req)?;
        *cached = Some(pair);
        Some(pair)
    }

    fn plan_quad_draw(
        &mut self,
        pass: &VfxFrame,
        kind: QuadKind,
        world: Mat4,
        i: usize,
    ) -> Result<Option<PlannedDraw>> {
        let range = match kind {
            QuadKind::Powder => self.scratch.powder_ranges_scratch[i],
            QuadKind::Shape => self.scratch.shape_ranges_scratch[i],
        };
        let Some(variant) = self.quad_variant(pass, kind, range.em_idx) else {
            return Ok(None);
        };
        let em = &self.quad_emitters[range.em_idx];
        sync_document_spfr(
            pass,
            &self.native_apricot,
            &mut self.scratch.cb_cache,
            em.desc.render.soft_particle_fade_range,
        )?;
        update_apricot_common_instance_cbs(
            &self.native_apricot,
            &mut self.scratch.cb_cache,
            &ApricotInstanceCbArgs {
                ctx: pass.ctx,
                desc: &em.desc,
                world,
                frame: range.frame,
                color_sqrt: [1.0; 4],
                dist_power: range.dist_power,
                width: pass.width,
                height: pass.height,
                cam_near: pass.cam_near,
                cam_far: pass.cam_far,
                decal_centered: false,
            },
        )?;
        Ok(Some(PlannedDraw {
            item: i,
            variant,
            cbs: self.scratch.cb_cache.bindings(),
        }))
    }

    fn issue_quad_draw(
        &self,
        pass: &VfxFrame,
        kind: QuadKind,
        draw: &PlannedDraw,
        bind_cache: &mut VfxBindCache,
    ) -> Result<()> {
        let range = match kind {
            QuadKind::Powder => self.scratch.powder_ranges_scratch[draw.item],
            QuadKind::Shape => self.scratch.shape_ranges_scratch[draw.item],
        };
        let em = &self.quad_emitters[range.em_idx];
        bind_cache.set_depth_stencil(pass.ctx, self.geometry_depth_state(pass, &em.desc), 0);
        bind_cache.set_blend(pass.ctx, self.gpu_res.blend_states.get(&em.desc, false));
        let src = DrawSource {
            desc: &em.desc,
            tc1_srv: &em.tc1_srv,
            extra: &em.extra,
        };
        self.bind_planned_draw(pass, (kind.shpk(), draw), &src, bind_cache)?;
        // SAFETY: The bound vertex range, shaders and resources were selected for this draw.
        unsafe {
            pass.ctx.Draw(range.vert_count, range.start_vert);
        }
        Ok(())
    }

    pub(super) fn submit_decals(&mut self, pass: &VfxFrame) -> Result<usize> {
        if self.decal_cmd_scratch.is_empty() {
            return Ok(0);
        }
        let ctx = pass.ctx;
        // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
        unsafe {
            let stride = size_of::<[f32; 4]>() as u32;
            let offset = 0u32;
            ctx.IASetInputLayout(&self.native_apricot.decal_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native_apricot.decal_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetIndexBuffer(&self.native_apricot.decal_ib, DXGI_FORMAT_R16_UINT, 0);
            ctx.RSSetState(pass.rs_cull_front);
            ctx.OMSetDepthStencilState(pass.ds_disabled, 0);
        }
        let mut bind_cache = VfxBindCache::default();
        let count = self.decal_cmd_scratch.len();
        let draws = self.submit_chunked(
            (pass.device, ctx),
            count,
            |vfx, i| vfx.plan_hdr_decal(pass, i),
            |vfx, draw| vfx.issue_hdr_decal(pass, draw, &mut bind_cache),
        )?;
        // SAFETY: All pipeline states are live handles created for this device and are retained during submission.
        unsafe {
            ctx.OMSetDepthStencilState(pass.ds_read_only, 0);
            ctx.RSSetState(pass.rs_cull_none);
        }
        Ok(draws)
    }

    fn plan_hdr_decal(&mut self, pass: &VfxFrame, i: usize) -> Result<Option<PlannedDraw>> {
        let cmd = self.decal_cmd_scratch[i];
        #[cfg(any(test, feature = "test-hooks"))]
        let _trace = super::super::decal_trace::enter_command(false);
        let Some((decal_mvp, inverse)) =
            super::decals::decal_projection(pass.vp_mat, cmd.world_mat)
        else {
            self.decal_frame.stats.hdr.invalid_transform += 1;
            self.decal_frame.stats.hdr.excluded += 1;
            return Ok(None);
        };
        let Some(variant) = self.decal_variant(pass.device, cmd.dd_idx, ApricotShpkKind::Decal)
        else {
            self.decal_frame.stats.hdr.excluded += 1;
            return Ok(None);
        };
        let dd = &self.decal_draws[cmd.dd_idx];
        let cache = &mut self.scratch.cb_cache;
        let native = &self.native_apricot;
        let maps = cache.write(
            pass.ctx,
            native,
            ApricotCbSlot::VsViewProj,
            &pack_apricot_mat4(decal_mvp),
        )? + cache.write(
            pass.ctx,
            native,
            ApricotCbSlot::PsViewProjInv,
            &pack_apricot_mat4(inverse),
        )? + update_apricot_common_instance_cbs(
            native,
            cache,
            &ApricotInstanceCbArgs {
                ctx: pass.ctx,
                desc: &dd.desc,
                world: cmd.world_mat,
                frame: cmd.frame,
                color_sqrt: cmd.color_sqrt,
                dist_power: cmd.dist_power,
                width: pass.width,
                height: pass.height,
                cam_near: pass.cam_near,
                cam_far: pass.cam_far,
                decal_centered: true,
            },
        )?;
        self.decal_frame.stats.hdr.cb_maps += maps;
        Ok(Some(PlannedDraw {
            item: i,
            variant,
            cbs: self.scratch.cb_cache.bindings(),
        }))
    }

    fn issue_hdr_decal(
        &mut self,
        pass: &VfxFrame,
        draw: &PlannedDraw,
        bind_cache: &mut VfxBindCache,
    ) -> Result<()> {
        let cmd = self.decal_cmd_scratch[draw.item];
        let dd = &self.decal_draws[cmd.dd_idx];
        bind_cache.set_blend(pass.ctx, self.gpu_res.blend_states.get(&dd.desc, false));
        let src = DrawSource {
            desc: &dd.desc,
            tc1_srv: &dd.tc1_srv,
            extra: &dd.extra,
        };
        self.bind_planned_draw(pass, (ApricotShpkKind::Decal, draw), &src, bind_cache)?;
        // SAFETY: The bound decal geometry, shaders and resources were selected for this draw.
        unsafe {
            pass.ctx.DrawIndexed(36, 0, 0);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        super::super::decal_trace::issued(false, dd.render_bucket, cmd.dd_idx);
        self.decal_frame.stats.hdr.submitted += 1;
        Ok(())
    }

    /// Cached decal shader variant (shared by the HDR and G-buffer kinds of one draw).
    pub(super) fn decal_variant(
        &mut self,
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        dd_idx: usize,
        kind: ApricotShpkKind,
    ) -> Option<(u32, u32)> {
        let dd = &mut self.decal_draws[dd_idx];
        if let Some(pair) = dd.cached_variant {
            return Some(pair);
        }
        let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
        let pair = self.native_apricot.variant_for_draw(device, kind, req)?;
        dd.cached_variant = Some(pair);
        Some(pair)
    }
}
