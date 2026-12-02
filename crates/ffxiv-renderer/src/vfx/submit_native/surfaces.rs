use crate::renderer::vfx::VfxRenderer;
use crate::renderer::vfx::native_apricot::{
    ApricotPowderVertex, ApricotShapeVertex, ApricotShpkKind, pack_apricot_mat4,
};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::renderer::vfx::submit_native::bindings::{
    bind_apricot_shader_and_resources, build_apricot_request, sync_document_spfr,
    update_apricot_common_instance_cbs, update_cb,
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
        if !self.powder_ranges_scratch.is_empty() {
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
            let mut last_spfr: Option<f32> = None;
            for i in 0..self.powder_ranges_scratch.len() {
                let range = self.powder_ranges_scratch[i];
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.blend_states.get(&em.desc, false);
                // SAFETY: All pipeline states are live handles created for this device and are retained during submission.
                unsafe {
                    ctx.OMSetDepthStencilState(self.geometry_depth_state(pass, &em.desc), 0);
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                sync_document_spfr(
                    pass,
                    &self.native_apricot,
                    em.desc.soft_particle_fade_range,
                    &mut last_spfr,
                )?;
                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &em.desc,
                    billboard_world,
                    range.frame,
                    [1.0; 4],
                    range.dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    false,
                )?;
                let req = build_apricot_request(&em.desc, &em.extra, false, 0, false);
                let Some((vs_idx, ps_idx)) =
                    self.native_apricot
                        .variant_for_draw(device, ApricotShpkKind::Powder, req)
                else {
                    continue;
                };
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Powder)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &em.desc,
                    &em.tc1_srv,
                    &em.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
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
        if !self.shape_ranges_scratch.is_empty() {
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
            let mut last_spfr: Option<f32> = None;
            for i in 0..self.shape_ranges_scratch.len() {
                let range = self.shape_ranges_scratch[i];
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.blend_states.get(&em.desc, false);
                // SAFETY: All pipeline states are live handles created for this device and are retained during submission.
                unsafe {
                    ctx.OMSetDepthStencilState(self.geometry_depth_state(pass, &em.desc), 0);
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                sync_document_spfr(
                    pass,
                    &self.native_apricot,
                    em.desc.soft_particle_fade_range,
                    &mut last_spfr,
                )?;
                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &em.desc,
                    Mat4::IDENTITY,
                    range.frame,
                    [1.0; 4],
                    range.dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    false,
                )?;
                let req = build_apricot_request(&em.desc, &em.extra, false, 0, true);
                let Some((vs_idx, ps_idx)) =
                    self.native_apricot
                        .variant_for_draw(device, ApricotShpkKind::Shape, req)
                else {
                    continue;
                };
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Shape)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &em.desc,
                    &em.tc1_srv,
                    &em.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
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
            for i in 0..self.decal_cmd_scratch.len() {
                let cmd = self.decal_cmd_scratch[i];
                #[cfg(any(test, feature = "test-hooks"))]
                let _trace = super::super::decal_trace::enter_command(false);
                let dd = &self.decal_draws[cmd.dd_idx];
                let bs = self.blend_states.get(&dd.desc, false);
                // SAFETY: All pipeline states are live handles created for this device and are retained during submission.
                unsafe {
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                let Some((decal_mvp, inverse)) =
                    super::decals::decal_projection(vp_mat, cmd.world_mat)
                else {
                    self.decal_frame.stats.hdr.invalid_transform += 1;
                    self.decal_frame.stats.hdr.excluded += 1;
                    continue;
                };
                let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
                let Some((vs_idx, ps_idx)) =
                    self.native_apricot
                        .variant_for_draw(device, ApricotShpkKind::Decal, req)
                else {
                    self.decal_frame.stats.hdr.excluded += 1;
                    continue;
                };
                self.decal_frame.stats.hdr.cb_maps += update_cb(
                    ctx,
                    &self.native_apricot.cb_vs_view_proj,
                    &pack_apricot_mat4(decal_mvp),
                )?;
                self.decal_frame.stats.hdr.cb_maps += update_cb(
                    ctx,
                    &self.native_apricot.cb_ps_view_proj_inv,
                    &pack_apricot_mat4(inverse),
                )?;
                self.decal_frame.stats.hdr.cb_maps += update_apricot_common_instance_cbs(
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
                    .package(ApricotShpkKind::Decal)?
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
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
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
