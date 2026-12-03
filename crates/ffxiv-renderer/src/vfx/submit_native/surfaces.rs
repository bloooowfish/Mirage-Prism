use crate::renderer::vfx::VfxRenderer;
use crate::renderer::vfx::native_apricot::{
    ApricotPowderVertex, ApricotShapeVertex, ApricotShpkKind, pack_apricot_mat4,
};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::renderer::vfx::submit_native::bindings::{
    ApricotBindArgs, ApricotInstanceCbArgs, VfxBindCache, bind_apricot_shader_and_resources,
    build_apricot_request, sync_document_spfr, update_apricot_common_instance_cbs,
};
use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use std::mem::size_of;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

impl VfxRenderer {
    pub(super) fn submit_powder(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            device,
            ctx,
            cam_near,
            cam_far,
            width,
            height,
            depth_copy_srv,
            hdr_copy_srv,
            reflection_cube_srv,
            adapted_lum_srv,
            rs_cull_none,
            point_clamp,
            linear_clamp,
            dof_lut_override,
            cam_true_up,
            cam_right,
            ..
        } = *pass;
        let mut draws = 0;
        if !self.scratch.powder_ranges_scratch.is_empty() {
            let cam_fwd = cam_right.cross(cam_true_up).normalize_or(Vec3::Z);
            let billboard_world = Mat4::from_cols(
                cam_right.extend(0.0),
                cam_true_up.extend(0.0),
                cam_fwd.extend(0.0),
                Vec4::W,
            );
            // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
            unsafe {
                let stride = size_of::<ApricotPowderVertex>() as u32;
                let offset = 0u32;
                ctx.IASetInputLayout(&self.native_apricot.powder_layout);
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native_apricot.powder_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.RSSetState(rs_cull_none);
            }
            let mut bind_cache = VfxBindCache::default();
            for i in 0..self.scratch.powder_ranges_scratch.len() {
                let range = self.scratch.powder_ranges_scratch[i];
                let (vs_idx, ps_idx) = {
                    let em = &mut self.quad_emitters[range.em_idx];
                    if let Some(pair) = em.cached_powder_variant {
                        pair
                    } else {
                        let req = build_apricot_request(&em.desc, &em.extra, false, 0, false);
                        let Some(pair) = self.native_apricot.variant_for_draw(
                            device,
                            ApricotShpkKind::Powder,
                            req,
                        ) else {
                            continue;
                        };
                        em.cached_powder_variant = Some(pair);
                        pair
                    }
                };
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.gpu_res.blend_states.get(&em.desc, false);
                bind_cache.set_depth_stencil(ctx, self.geometry_depth_state(pass, &em.desc), 0);
                bind_cache.set_blend(ctx, bs);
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
                        ctx,
                        desc: &em.desc,
                        world: billboard_world,
                        frame: range.frame,
                        color_sqrt: [1.0; 4],
                        dist_power: range.dist_power,
                        width,
                        height,
                        cam_near,
                        cam_far,
                        decal_centered: false,
                    },
                )?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Powder)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    &self.native_apricot,
                    &ApricotBindArgs {
                        ctx,
                        vs,
                        ps,
                        desc: &em.desc,
                        tc1_srv: &em.tc1_srv,
                        extra: &em.extra,
                        white_srv: &self.white_srv,
                        flat_dist_srv: &self.gpu_res.flat_dist_srv,
                        flat_normal_srv: &self.gpu_res.flat_normal_srv,
                        depth_copy_srv,
                        hdr_copy_srv,
                        reflection_cube_srv,
                        adapted_lum_srv,
                        dof_lut_override: dof_lut_override.map(|(srv, _, _)| srv),
                        samplers: &self.gpu_res.samplers,
                        point_clamp,
                        linear_clamp,
                    },
                    &mut bind_cache,
                );
                // SAFETY: The prepared command addresses the live geometry and bindings selected for this draw.
                unsafe {
                    ctx.Draw(range.vert_count, range.start_vert);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
    pub(super) fn submit_shapes(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            device,
            ctx,
            cam_near,
            cam_far,
            width,
            height,
            depth_copy_srv,
            hdr_copy_srv,
            reflection_cube_srv,
            adapted_lum_srv,
            rs_cull_none,
            point_clamp,
            linear_clamp,
            dof_lut_override,
            ..
        } = *pass;
        let mut draws = 0;
        if !self.scratch.shape_ranges_scratch.is_empty() {
            // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
            unsafe {
                let stride = size_of::<ApricotShapeVertex>() as u32;
                let offset = 0u32;
                ctx.IASetInputLayout(&self.native_apricot.shape_layout);
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native_apricot.shape_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.RSSetState(rs_cull_none);
            }
            let mut bind_cache = VfxBindCache::default();
            for i in 0..self.scratch.shape_ranges_scratch.len() {
                let range = self.scratch.shape_ranges_scratch[i];
                let (vs_idx, ps_idx) = {
                    let em = &mut self.quad_emitters[range.em_idx];
                    if let Some(pair) = em.cached_shape_variant {
                        pair
                    } else {
                        let req = build_apricot_request(&em.desc, &em.extra, false, 0, true);
                        let Some(pair) = self.native_apricot.variant_for_draw(
                            device,
                            ApricotShpkKind::Shape,
                            req,
                        ) else {
                            continue;
                        };
                        em.cached_shape_variant = Some(pair);
                        pair
                    }
                };
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.gpu_res.blend_states.get(&em.desc, false);
                bind_cache.set_depth_stencil(ctx, self.geometry_depth_state(pass, &em.desc), 0);
                bind_cache.set_blend(ctx, bs);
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
                        ctx,
                        desc: &em.desc,
                        world: Mat4::IDENTITY,
                        frame: range.frame,
                        color_sqrt: [1.0; 4],
                        dist_power: range.dist_power,
                        width,
                        height,
                        cam_near,
                        cam_far,
                        decal_centered: false,
                    },
                )?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Shape)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    &self.native_apricot,
                    &ApricotBindArgs {
                        ctx,
                        vs,
                        ps,
                        desc: &em.desc,
                        tc1_srv: &em.tc1_srv,
                        extra: &em.extra,
                        white_srv: &self.white_srv,
                        flat_dist_srv: &self.gpu_res.flat_dist_srv,
                        flat_normal_srv: &self.gpu_res.flat_normal_srv,
                        depth_copy_srv,
                        hdr_copy_srv,
                        reflection_cube_srv,
                        adapted_lum_srv,
                        dof_lut_override: dof_lut_override.map(|(srv, _, _)| srv),
                        samplers: &self.gpu_res.samplers,
                        point_clamp,
                        linear_clamp,
                    },
                    &mut bind_cache,
                );
                // SAFETY: The prepared command addresses the live geometry and bindings selected for this draw.
                unsafe {
                    ctx.Draw(range.vert_count, range.start_vert);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
    pub(super) fn submit_decals(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            device,
            ctx,
            vp_mat,
            cam_near,
            cam_far,
            width,
            height,
            depth_copy_srv,
            hdr_copy_srv,
            reflection_cube_srv,
            adapted_lum_srv,
            ds_read_only,
            ds_disabled,
            rs_cull_front,
            rs_cull_none,
            point_clamp,
            linear_clamp,
            dof_lut_override,
            ..
        } = *pass;
        let mut draws = 0;
        if !self.decal_cmd_scratch.is_empty() {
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
                ctx.RSSetState(rs_cull_front);
                ctx.OMSetDepthStencilState(ds_disabled, 0);
            }
            let mut bind_cache = VfxBindCache::default();
            for i in 0..self.decal_cmd_scratch.len() {
                let cmd = self.decal_cmd_scratch[i];
                #[cfg(any(test, feature = "test-hooks"))]
                let _trace = super::super::decal_trace::enter_command(false);
                let Some((decal_mvp, inverse)) =
                    super::decals::decal_projection(vp_mat, cmd.world_mat)
                else {
                    self.decal_frame.stats.hdr.invalid_transform += 1;
                    self.decal_frame.stats.hdr.excluded += 1;
                    continue;
                };
                let (vs_idx, ps_idx) = {
                    let dd = &mut self.decal_draws[cmd.dd_idx];
                    if let Some(pair) = dd.cached_variant {
                        pair
                    } else {
                        let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
                        let Some(pair) = self.native_apricot.variant_for_draw(
                            device,
                            ApricotShpkKind::Decal,
                            req,
                        ) else {
                            self.decal_frame.stats.hdr.excluded += 1;
                            continue;
                        };
                        dd.cached_variant = Some(pair);
                        pair
                    }
                };
                let dd = &self.decal_draws[cmd.dd_idx];
                let bs = self.gpu_res.blend_states.get(&dd.desc, false);
                bind_cache.set_blend(ctx, bs);
                self.decal_frame.stats.hdr.cb_maps += self.scratch.cb_cache.vs_view_proj.update(
                    ctx,
                    &self.native_apricot.cb_vs_view_proj,
                    &pack_apricot_mat4(decal_mvp),
                )?;
                self.decal_frame.stats.hdr.cb_maps +=
                    self.scratch.cb_cache.ps_view_proj_inv.update(
                        ctx,
                        &self.native_apricot.cb_ps_view_proj_inv,
                        &pack_apricot_mat4(inverse),
                    )?;
                self.decal_frame.stats.hdr.cb_maps += update_apricot_common_instance_cbs(
                    &self.native_apricot,
                    &mut self.scratch.cb_cache,
                    &ApricotInstanceCbArgs {
                        ctx,
                        desc: &dd.desc,
                        world: cmd.world_mat,
                        frame: cmd.frame,
                        color_sqrt: cmd.color_sqrt,
                        dist_power: cmd.dist_power,
                        width,
                        height,
                        cam_near,
                        cam_far,
                        decal_centered: true,
                    },
                )?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Decal)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    &self.native_apricot,
                    &ApricotBindArgs {
                        ctx,
                        vs,
                        ps,
                        desc: &dd.desc,
                        tc1_srv: &dd.tc1_srv,
                        extra: &dd.extra,
                        white_srv: &self.white_srv,
                        flat_dist_srv: &self.gpu_res.flat_dist_srv,
                        flat_normal_srv: &self.gpu_res.flat_normal_srv,
                        depth_copy_srv,
                        hdr_copy_srv,
                        reflection_cube_srv,
                        adapted_lum_srv,
                        dof_lut_override: dof_lut_override.map(|(srv, _, _)| srv),
                        samplers: &self.gpu_res.samplers,
                        point_clamp,
                        linear_clamp,
                    },
                    &mut bind_cache,
                );
                // SAFETY: The prepared command addresses the live geometry and bindings selected for this draw.
                unsafe {
                    ctx.DrawIndexed(36, 0, 0);
                }
                #[cfg(any(test, feature = "test-hooks"))]
                super::super::decal_trace::issued(false, dd.render_bucket, cmd.dd_idx);
                self.decal_frame.stats.hdr.submitted += 1;
                draws += 1;
            }
            // SAFETY: All pipeline states are live handles created for this device and are retained during submission.
            unsafe {
                ctx.OMSetDepthStencilState(ds_read_only, 0);
                ctx.RSSetState(rs_cull_none);
            }
        }
        Ok(draws)
    }
}
