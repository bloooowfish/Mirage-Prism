use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::vfx::eval::{compute_tint_rgba, eval_life_frame, eval_model_world};
use crate::renderer::vfx::material::{eval_fresnel_params, eval_fx_params};
use crate::renderer::vfx::shader::{
    MAX_QUAD_VERTS, MAX_VFX_DRAWS, VfxDrawData, VfxFrameCb, VfxVertex, upload_frame_cb,
    upload_slice,
};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::renderer::vfx::{ModelDrawCmd, QuadDrawCmd, VfxQuadEmitter, VfxRenderer};
use anyhow::Result;
use glam::{EulerRot, Mat4, Vec3};
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

impl VfxRenderer {
    pub(super) fn render_legacy_hlsl(&mut self, pass: &VfxFrame) -> Result<usize> {
        if self.scene_state.model_draws.is_empty() && self.quad_emitters.is_empty() {
            return Ok(0);
        }

        self.scratch.draw_data_scratch.clear();
        self.scratch.model_cmd_scratch.clear();
        self.scratch.quad_cmd_scratch.clear();
        self.scratch.scratch_verts.clear();

        self.collect_legacy_models(pass);
        self.collect_legacy_quads(pass);
        if self.scratch.model_cmd_scratch.is_empty() && self.scratch.quad_cmd_scratch.is_empty() {
            return Ok(0);
        }
        self.upload_legacy_frame(pass)?;
        self.submit_legacy_geometry(pass)
    }
    pub(super) fn collect_legacy_models(&mut self, pass: &VfxFrame) {
        let VfxFrame {
            camera_pos,
            frustum,
            hiz,
            level_scale,
            elapsed_sec,
            show_furniture,
            bucket_filter,
            cam_true_up,
            cam_right,
            ..
        } = *pass;
        for (md_idx, md) in self.scene_state.model_draws.iter().enumerate() {
            if self.scratch.draw_data_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if let Some(target_bucket) = bucket_filter
                && md.render_bucket != target_bucket
            {
                continue;
            }
            if !md.visible
                || (md.from_furniture && !show_furniture)
                || (md.is_chandelier && level_scale <= 0.001)
            {
                continue;
            }
            if (md.world_origin - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }
            if !frustum.intersects_sphere(md.world_origin, md.bound_radius) {
                continue;
            }
            if md.parent_anim_idx.is_none()
                && let Some(hz) = hiz
            {
                let r = Vec3::splat(md.bound_radius);
                if hz.is_aabb_occluded(md.world_origin - r, md.world_origin + r, camera_pos) {
                    continue;
                }
            }

            let (frame, life_fade) = eval_life_frame(&md.desc, elapsed_sec, md.phase);
            let mut tint_rgba = compute_tint_rgba(
                &md.desc,
                md.pool.parent_tint(&md.desc, md.tint_rgba, None),
                frame,
                life_fade,
                md.pool.color_sample(None),
            );
            if md.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }

            let world_mat = eval_model_world(
                &md.desc,
                md.inst_world,
                frame,
                camera_pos,
                cam_right,
                cam_true_up,
            );

            let mut world_rows = [[0.0f32; 4]; 3];
            write_mat4_rows(&mut world_rows, 0, world_mat, 3);
            let fx = eval_fx_params(
                &md.desc,
                md.extra.tc2.is_some(),
                md.extra.td.is_some(),
                frame,
                true,
            );
            let (fresnel_edge, fresnel_center, fresnel_ctrl) =
                eval_fresnel_params(&md.desc, frame, true);

            let draw_idx = self.scratch.draw_data_scratch.len() as u32;
            self.scratch.draw_data_scratch.push(VfxDrawData {
                world_rows,
                uv1_st: fx.uv1_st,
                uv2_st: fx.uv2_st,
                uvd_st: fx.uvd_st,
                tint_rgba,
                fx_params: fx.fx_params,
                uv_rot: fx.uv_rot,
                fresnel_edge,
                fresnel_center,
                fresnel_ctrl,
            });
            self.scratch
                .model_cmd_scratch
                .push(ModelDrawCmd { md_idx, draw_idx });
        }
    }
    pub(super) fn collect_legacy_quads(&mut self, pass: &VfxFrame) {
        let VfxFrame {
            camera_pos,
            frustum,
            hiz,
            level_scale,
            elapsed_sec,
            show_furniture,
            bucket_filter,
            ..
        } = *pass;
        let mut id_world_rows = [[0.0f32; 4]; 3];
        write_mat4_rows(&mut id_world_rows, 0, Mat4::IDENTITY, 3);

        for (em_idx, em) in self.quad_emitters.iter().enumerate() {
            if self.scratch.draw_data_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if let Some(target_bucket) = bucket_filter
                && em.render_bucket != target_bucket
            {
                continue;
            }
            if !em.visible
                || (em.from_furniture && !show_furniture)
                || (em.is_chandelier && level_scale <= 0.001)
            {
                continue;
            }
            if (em.world_pos - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }
            if !frustum.intersects_sphere(em.world_pos, em.bound_radius) {
                continue;
            }
            if em.parent_anim_idx.is_none()
                && let Some(hz) = hiz
            {
                let r = Vec3::splat(em.bound_radius);
                if hz.is_aabb_occluded(em.world_pos - r, em.world_pos + r, camera_pos) {
                    continue;
                }
            }

            let (frame, life_fade) = eval_life_frame(&em.desc, elapsed_sec, em.phase);
            let mut tint_rgba = compute_tint_rgba(
                &em.desc,
                em.pool.parent_tint(&em.desc, em.tint_rgba, None),
                frame,
                life_fade,
                em.pool.color_sample(None),
            );
            if em.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let verts_needed = usize::from(em.count) * 6;
            if self.scratch.scratch_verts.len() + verts_needed > MAX_QUAD_VERTS {
                break;
            }

            let fx = eval_fx_params(
                &em.desc,
                em.extra.tc2.is_some(),
                em.extra.td.is_some(),
                frame,
                false,
            );
            let (fresnel_edge, fresnel_center, fresnel_ctrl) =
                eval_fresnel_params(&em.desc, frame, false);

            let start_vert = self.scratch.scratch_verts.len() as u32;
            append_quad_vertices(&mut self.scratch.scratch_verts, em, frame, pass);
            let vert_count = self.scratch.scratch_verts.len() as u32 - start_vert;
            if vert_count == 0 {
                continue;
            }
            let draw_idx = self.scratch.draw_data_scratch.len() as u32;
            self.scratch.draw_data_scratch.push(VfxDrawData {
                world_rows: id_world_rows,
                uv1_st: fx.uv1_st,
                uv2_st: fx.uv2_st,
                uvd_st: fx.uvd_st,
                tint_rgba,
                fx_params: fx.fx_params,
                uv_rot: fx.uv_rot,
                fresnel_edge,
                fresnel_center,
                fresnel_ctrl,
            });
            self.scratch.quad_cmd_scratch.push(QuadDrawCmd {
                em_idx,
                draw_idx,
                start_vert,
                vert_count,
            });
        }
    }
    pub(super) fn upload_legacy_frame(&self, pass: &VfxFrame) -> Result<()> {
        let VfxFrame {
            ctx,
            camera_pos,
            vp_mat,
            cam_near,
            cam_far,
            width,
            height,
            hdr_scale,
            tm_blend,
            ..
        } = *pass;
        // Phase 2: Upload frame CB + all draw structs + all quad vertices ONCE
        let mut vp_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut vp_rows, 0, vp_mat, 4);
        let frame_cb = VfxFrameCb {
            vp_rows,
            proj_params: [
                cam_near,
                cam_far,
                1.0 / width.max(1.0),
                1.0 / height.max(1.0),
            ],
            exposure_params: [hdr_scale, tm_blend, 0.0, 0.0],
            camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
        };
        upload_frame_cb(ctx, &self.gpu_res.cb_frame, &frame_cb)?;
        upload_slice(
            ctx,
            &self.gpu_res.draw_buf,
            &self.scratch.draw_data_scratch,
            MAX_VFX_DRAWS,
        )?;
        upload_slice(
            ctx,
            &self.gpu_res.dynamic_vb,
            &self.scratch.scratch_verts,
            MAX_QUAD_VERTS,
        )?;
        Ok(())
    }
    pub(super) fn submit_legacy_geometry(&self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame { ctx, .. } = *pass;
        self.bind_legacy_pipeline(pass);

        let mut draws = 0usize;
        let mut cur_blend = None;
        let mut cur_vb0_ptr = 0usize;
        let mut cur_t0 = 0usize;
        let mut cur_t1 = 0usize;
        let mut cur_t2 = 0usize;
        let mut cur_samps: Option<[(u8, u8); 3]> = None;

        // 1. Embedded 3D AVFX Modl draws
        for &cmd in &self.scratch.model_cmd_scratch {
            let md = &self.scene_state.model_draws[cmd.md_idx];
            let t2_srv = md.extra.tc2.as_ref().unwrap_or(&self.white_srv);
            let td_srv = md.extra.td.as_ref().unwrap_or(&self.gpu_res.flat_dist_srv);
            // SAFETY: Cached state handles identify resources held by the renderer for the duration of the draw.
            unsafe {
                let bs = self.gpu_res.blend_states.get(&md.desc, false);
                if cur_blend != Some(bs.as_raw()) {
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    cur_blend = Some(bs.as_raw());
                }
                let vb_ptr = md.mesh.vb.as_raw() as usize;
                if cur_vb0_ptr != vb_ptr {
                    let stride = size_of::<VfxVertex>() as u32;
                    let offset = 0u32;
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(md.mesh.vb.clone())),
                        Some(&stride),
                        Some(&offset),
                    );
                    ctx.IASetIndexBuffer(&md.mesh.ib, DXGI_FORMAT_R16_UINT, 0);
                    cur_vb0_ptr = vb_ptr;
                }
                let t0_ptr = md.tc1_srv.as_raw() as usize;
                let t1_ptr = t2_srv.as_raw() as usize;
                let t2_ptr = td_srv.as_raw() as usize;
                if cur_t0 != t0_ptr || cur_t1 != t1_ptr || cur_t2 != t2_ptr {
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(md.tc1_srv.clone()),
                            Some(t2_srv.clone()),
                            Some(td_srv.clone()),
                        ]),
                    );
                    cur_t0 = t0_ptr;
                    cur_t1 = t1_ptr;
                    cur_t2 = t2_ptr;
                }
                bind_vfx_samplers_cached(ctx, &self.gpu_res.samplers, &md.desc, &mut cur_samps);
                ctx.DrawIndexedInstanced(md.mesh.index_count, 1, 0, 0, cmd.draw_idx);
            }
            draws += 1;
        }

        // 2. Animated billboard / windmill / quad emitters (single dynamic VB bound once)
        if !self.scratch.quad_cmd_scratch.is_empty() {
            // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
            unsafe {
                let stride = size_of::<VfxVertex>() as u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.gpu_res.dynamic_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
            }
            for &cmd in &self.scratch.quad_cmd_scratch {
                let em = &self.quad_emitters[cmd.em_idx];
                let t2_srv = em.extra.tc2.as_ref().unwrap_or(&self.white_srv);
                let td_srv = em.extra.td.as_ref().unwrap_or(&self.gpu_res.flat_dist_srv);
                // SAFETY: Cached state handles identify resources held by the renderer for the duration of the draw.
                unsafe {
                    let bs = self.gpu_res.blend_states.get(&em.desc, false);
                    if cur_blend != Some(bs.as_raw()) {
                        ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                        cur_blend = Some(bs.as_raw());
                    }
                    let t0_ptr = em.tc1_srv.as_raw() as usize;
                    let t1_ptr = t2_srv.as_raw() as usize;
                    let t2_ptr = td_srv.as_raw() as usize;
                    if cur_t0 != t0_ptr || cur_t1 != t1_ptr || cur_t2 != t2_ptr {
                        ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(em.tc1_srv.clone()),
                                Some(t2_srv.clone()),
                                Some(td_srv.clone()),
                            ]),
                        );
                        cur_t0 = t0_ptr;
                        cur_t1 = t1_ptr;
                        cur_t2 = t2_ptr;
                    }
                    bind_vfx_samplers_cached(ctx, &self.gpu_res.samplers, &em.desc, &mut cur_samps);
                    ctx.DrawInstanced(cmd.vert_count, 1, cmd.start_vert, cmd.draw_idx);
                }
                draws += 1;
            }
        }

        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 6] = Default::default();
            let empty_vs: [Option<ID3D11ShaderResourceView>; 1] = [None];
            ctx.PSSetShaderResources(0, Some(&empty_ps));
            ctx.VSSetShaderResources(4, Some(&empty_vs));
        }

        Ok(draws)
    }
}
unsafe fn bind_vfx_samplers_cached(
    ctx: &ID3D11DeviceContext,
    samplers: &[[ID3D11SamplerState; 3]; 3],
    desc: &AvfxParticleDesc,
    cache: &mut Option<[(u8, u8); 3]>,
) {
    let tc1 = &desc.textures.tc[0].binding;
    let tc2 = &desc.textures.tc[1].binding;
    let td = &desc.textures.td.binding;
    let key = [
        (tc1.wrap_u.min(2), tc1.wrap_v.min(2)),
        (tc2.wrap_u.min(2), tc2.wrap_v.min(2)),
        (td.wrap_u.min(2), td.wrap_v.min(2)),
    ];
    if *cache == Some(key) {
        return;
    }
    let s0 = &samplers[usize::from(key[0].0)][usize::from(key[0].1)];
    let s1 = &samplers[usize::from(key[1].0)][usize::from(key[1].1)];
    let s2 = &samplers[usize::from(key[2].0)][usize::from(key[2].1)];
    // SAFETY: The sampler objects and their three binding slots live through the context call.
    unsafe {
        ctx.PSSetSamplers(
            0,
            Some(&[Some(s0.clone()), Some(s1.clone()), Some(s2.clone())]),
        );
    }
    *cache = Some(key);
}

fn append_quad_vertices(
    verts: &mut Vec<VfxVertex>,
    em: &VfxQuadEmitter,
    frame: f32,
    pass: &VfxFrame,
) {
    let VfxFrame {
        cam_right,
        cam_up,
        elapsed_sec,
        ..
    } = *pass;
    let base_sx = (em.desc.curves.scl[0]
        .eval(frame, em.desc.render.scale[0])
        .abs()
        * em.inst_scale_x)
        .clamp(0.04, 10.0);
    let base_sy = (em.desc.curves.scl[1]
        .eval(frame, em.desc.render.scale[1])
        .abs()
        * em.inst_scale_y)
        .clamp(0.04, 10.0);

    for sub_i in 0..em.count {
        let p = em.phase + f32::from(sub_i) * 1.91;
        let flicker = if em.count == 1 {
            0.92 + 0.08 * (elapsed_sec * 6.5 + p).sin()
        } else {
            let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
            (cycle * std::f32::consts::PI).sin().max(0.25)
        };
        let drift = if em.count > 1 && em.desc.kind != AvfxParticleKind::Quad {
            let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
            Vec3::new(
                (elapsed_sec * 2.1 + p).sin() * base_sx * 0.28,
                (cycle - 0.25) * base_sy * 0.65,
                (elapsed_sec * 1.7 + p).cos() * base_sx * 0.28,
            )
        } else if em.count > 1 {
            let spread = (f32::from(sub_i) / f32::from(em.count.max(2)) - 0.5) * 0.16;
            em.inst_world.x_axis.truncate().normalize_or(Vec3::X) * spread
        } else {
            Vec3::new(0.0, (elapsed_sec * 4.2 + p).sin() * base_sy * 0.03, 0.0)
        };
        let center = em.world_pos + drift;
        let (right, up) = match em.desc.kind {
            AvfxParticleKind::Quad => {
                let rx_e = em.desc.curves.rot[0].eval(frame, 0.0);
                let ry_e = em.desc.curves.rot[1].eval(frame, 0.0);
                let rz_e = em.desc.curves.rot[2].eval(frame, 0.0);
                let q_mat = em.inst_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
                let rx = q_mat.x_axis.truncate().normalize_or(Vec3::X);
                let ry = q_mat.y_axis.truncate().normalize_or(Vec3::Y);
                (rx, ry)
            }
            AvfxParticleKind::Windmill => {
                let spin = em.desc.curves.rot[2].eval(frame, 0.0)
                    + em.desc
                        .textures
                        .uv_sets
                        .first()
                        .map(|u| u.rot.eval(frame, 0.0))
                        .unwrap_or(0.0);
                let (s, c) = spin.sin_cos();
                (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
            }
            _ => (cam_right, cam_up),
        };

        let hx = right * (base_sx * 0.5 * (0.95 + 0.05 * flicker));
        let hy = up * (base_sy * 0.5 * flicker);

        let p0 = (center - hx - hy).to_array();
        let p1 = (center + hx - hy).to_array();
        let p2 = (center + hx + hy).to_array();
        let p3 = (center - hx + hy).to_array();
        let vcol = [flicker, flicker, flicker, flicker];

        let quad_n = [0.0, 0.0, 1.0];
        verts.extend_from_slice(&[
            VfxVertex {
                pos: p0,
                normal: quad_n,
                uv1: [-0.5, 0.5],
                uv2: [-0.5, 0.5],
                color: vcol,
            },
            VfxVertex {
                pos: p1,
                normal: quad_n,
                uv1: [0.5, 0.5],
                uv2: [0.5, 0.5],
                color: vcol,
            },
            VfxVertex {
                pos: p2,
                normal: quad_n,
                uv1: [0.5, -0.5],
                uv2: [0.5, -0.5],
                color: vcol,
            },
            VfxVertex {
                pos: p0,
                normal: quad_n,
                uv1: [-0.5, 0.5],
                uv2: [-0.5, 0.5],
                color: vcol,
            },
            VfxVertex {
                pos: p2,
                normal: quad_n,
                uv1: [0.5, -0.5],
                uv2: [0.5, -0.5],
                color: vcol,
            },
            VfxVertex {
                pos: p3,
                normal: quad_n,
                uv1: [-0.5, -0.5],
                uv2: [-0.5, -0.5],
                color: vcol,
            },
        ]);
    }
}

impl VfxRenderer {
    fn bind_legacy_pipeline(&self, pass: &VfxFrame) {
        let VfxFrame {
            ctx,
            depth_copy_srv,
            adapted_lum_srv,
            ds_read_only,
            rs_cull_none,
            ..
        } = *pass;
        // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
        unsafe {
            ctx.IASetInputLayout(&self.gpu_res.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.RSSetState(rs_cull_none);
            ctx.OMSetDepthStencilState(ds_read_only, 0);
            ctx.VSSetShader(&self.gpu_res.vs, None);
            ctx.PSSetShader(&self.gpu_res.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.gpu_res.cb_frame.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.gpu_res.cb_frame.clone())]));
            ctx.VSSetShaderResources(4, Some(&[Some(self.gpu_res.draw_srv.clone())]));
            ctx.PSSetShaderResources(
                3,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(self.gpu_res.draw_srv.clone()),
                    Some(adapted_lum_srv.clone()),
                ]),
            );
            let id_stride = 4u32;
            let id_offset = 0u32;
            ctx.IASetVertexBuffers(
                1,
                1,
                Some(&Some(self.gpu_res.draw_id_vb.clone())),
                Some(&id_stride),
                Some(&id_offset),
            );
        }
    }
}
