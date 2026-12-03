use crate::assets::avfx::AvfxParticleDesc;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::vfx::eval::{NativeModelDraw, blend_vdrw_vertices, eval_morph_segment};
use crate::renderer::vfx::motion::to_sqrt_rgb3;
use crate::renderer::vfx::native_apricot::{
    ApricotShpkKind, pack_apricot_model_light_params, pack_apricot_model_specific,
    pack_apricot_shading_params,
};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::renderer::vfx::submit_native::bindings::{
    ApricotBindArgs, ApricotInstanceCbArgs, VfxBindCache, bind_apricot_shader_and_resources,
    build_apricot_request, pick_nearest_vfx_lights_prepared, prepare_vfx_lights,
    sync_document_spfr, update_apricot_common_instance_cbs,
};
use crate::renderer::vfx::{VfxModelDraw, VfxRenderer};
use anyhow::{Result, anyhow};
use glam::{Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VERTEX_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_USAGE_DYNAMIC,
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

/// Resolves `g_PS_ModelLightParameters[0]` ambient (sqrt space) from retail root `DLST`.
/// Retail `sub_1403EEA30`: `DLST == 0` uses flat `(1, 1, 1)` ambient; `1 | 2` use scene ambient.
pub(super) fn resolve_model_light_ambient(
    dir_light_source_type: u8,
    ambient_sqrt: [f32; 3],
) -> [f32; 3] {
    if dir_light_source_type == 0 {
        [1.0, 1.0, 1.0]
    } else {
        ambient_sqrt
    }
}

/// Computes active point-light slot count (`0..=2`) from `point_light_enabled` and root `PL1S`/`PL2S`.
pub(super) fn max_model_point_lights(desc: &AvfxParticleDesc) -> u8 {
    if !desc.render.point_light_enabled {
        return 0;
    }
    u8::from(desc.render.point_light1_source != 0) + u8::from(desc.render.point_light2_source != 0)
}

impl VfxRenderer {
    pub(super) fn submit_models(&mut self, pass: &VfxFrame) -> Result<usize> {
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
            ambient_lin,
            dir_col_lin,
            point_clamp,
            linear_clamp,
            dof_lut_override,
            ..
        } = *pass;
        let mut draws = 0;
        if !self.scratch.model_evals_scratch.is_empty() {
            prepare_vfx_lights(pass.scene_lights, &mut self.scratch.prepared_lights);
            let ambient_sqrt = to_sqrt_rgb3(ambient_lin);
            let dir_col_sqrt_base = to_sqrt_rgb3(dir_col_lin);
            let mut bind_cache = VfxBindCache::default();
            // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
            unsafe {
                ctx.IASetInputLayout(&self.native_apricot.model_layout);
            }
            for i in 0..self.scratch.model_evals_scratch.len() {
                let NativeModelDraw {
                    md_idx,
                    frame,
                    world_mat,
                    color_sqrt,
                    dist_power,
                } = self.scratch.model_evals_scratch[i];
                let vb = self.resolve_model_vb(device, ctx, md_idx, frame)?;
                {
                    let md = &self.scene_state.model_draws[md_idx];
                    self.bind_model_geometry(pass, md, &vb, &mut bind_cache);
                    sync_document_spfr(
                        pass,
                        &self.native_apricot,
                        &mut self.scratch.cb_cache,
                        md.desc.render.soft_particle_fade_range,
                    )?;
                    update_apricot_common_instance_cbs(
                        &self.native_apricot,
                        &mut self.scratch.cb_cache,
                        &ApricotInstanceCbArgs {
                            ctx,
                            desc: &md.desc,
                            world: world_mat,
                            frame,
                            color_sqrt,
                            dist_power,
                            width,
                            height,
                            cam_near,
                            cam_far,
                            decal_centered: false,
                        },
                    )?;
                }
                let world_origin = (world_mat * Vec4::W).truncate();
                self.upload_model_specific(pass, md_idx, frame, world_origin)?;
                let kind = if self.scene_state.model_draws[md_idx].is_light_model {
                    ApricotShpkKind::LightModel
                } else {
                    ApricotShpkKind::Model
                };
                let pt_cnt = self.upload_model_lighting(
                    pass,
                    md_idx,
                    world_origin,
                    ambient_sqrt,
                    dir_col_sqrt_base,
                )?;

                let slot = usize::from(pt_cnt.min(2));
                let (vs_idx, ps_idx) = {
                    let md = &mut self.scene_state.model_draws[md_idx];
                    if let Some(pair) = md.cached_variants[slot] {
                        pair
                    } else {
                        let req = build_apricot_request(
                            &md.desc,
                            &md.extra,
                            md.desc.render.dir_light_enabled,
                            pt_cnt,
                            false,
                        );
                        let Some(pair) = self.native_apricot.variant_for_draw(device, kind, req)
                        else {
                            continue;
                        };
                        md.cached_variants[slot] = Some(pair);
                        pair
                    }
                };
                let md = &self.scene_state.model_draws[md_idx];
                let (vs, ps) = self
                    .native_apricot
                    .package(kind)?
                    .compiled(vs_idx, ps_idx)?;
                bind_apricot_shader_and_resources(
                    &self.native_apricot,
                    &ApricotBindArgs {
                        ctx,
                        vs,
                        ps,
                        desc: &md.desc,
                        tc1_srv: &md.tc1_srv,
                        extra: &md.extra,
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
                    ctx.DrawIndexed(md.mesh.index_count, 0, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }

    fn upload_model_lighting(
        &mut self,
        pass: &VfxFrame,
        md_idx: usize,
        world_origin: Vec3,
        ambient_sqrt: [f32; 3],
        dir_col_sqrt_base: [f32; 3],
    ) -> Result<u8> {
        let md = &self.scene_state.model_draws[md_idx];
        let max_pts = max_model_point_lights(&md.desc);
        let (pt0, pt1, pt_cnt) = if !md.is_light_model && max_pts > 0 {
            pick_nearest_vfx_lights_prepared(&self.scratch.prepared_lights, world_origin, max_pts)
        } else {
            (None, None, 0)
        };
        if md.is_light_model {
            let amb = if md.desc.render.dir_light_source_type == 0 {
                [1.0, 1.0, 1.0]
            } else {
                pass.ambient_lin
            };
            let dcol = if md.desc.render.dir_light_enabled {
                pass.dir_col_lin
            } else {
                [0.0; 3]
            };
            self.scratch.cb_cache.ps_shading.update(
                pass.ctx,
                &self.native_apricot.cb_ps_shading,
                &pack_apricot_shading_params(amb, dcol, pass.dir_toward_surface),
            )?;
        } else {
            let model_amb_sqrt =
                resolve_model_light_ambient(md.desc.render.dir_light_source_type, ambient_sqrt);
            let dcol_sq = if md.desc.render.dir_light_enabled {
                dir_col_sqrt_base
            } else {
                [0.0; 3]
            };
            self.scratch.cb_cache.ps_model_light.update(
                pass.ctx,
                &self.native_apricot.cb_ps_model_light,
                &pack_apricot_model_light_params(
                    model_amb_sqrt,
                    pass.dir_toward_surface,
                    dcol_sq,
                    pt0,
                    pt1,
                ),
            )?;
        }
        Ok(pt_cnt)
    }
    fn upload_model_specific(
        &mut self,
        pass: &VfxFrame,
        md_idx: usize,
        frame: f32,
        world_origin: Vec3,
    ) -> Result<()> {
        let md = &self.scene_state.model_draws[md_idx];
        let VfxFrame {
            ctx,
            camera_pos,
            vp_mat,
            ..
        } = *pass;
        let clip = vp_mat * Vec4::new(world_origin.x, world_origin.y, world_origin.z, 1.0);
        let viewport_uv = if clip.w > 1e-4 {
            [
                (0.5 + 0.5 * (clip.x / clip.w)).clamp(0.0, 1.0),
                (0.5 - 0.5 * (clip.y / clip.w)).clamp(0.0, 1.0),
            ]
        } else {
            [0.5, 0.5]
        };
        // Retail `apricot_model.shpk PS[2924]`: `lerp(cb4[2], cb4[3], pow(|N.V|, exp))`
        // => `cb4[2]` (`edge_rgba`, |N.V|=0) = ColB (begin), `cb4[3]` (`center_rgba`, |N.V|=1) = ColE (end).
        let fresnel = &md.desc.render.fresnel;
        let fresnel_on = fresnel.fresnel_type != 0;
        let fresnel_exp = if fresnel_on {
            fresnel.exp_curve.eval(frame, 1.0).clamp(0.05, 16.0)
        } else {
            1.0
        };
        let edge_rgba = if fresnel_on {
            let rgb = fresnel.col_begin_rgb.eval(frame, [1.0; 3]);
            let a = fresnel.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
            [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0), a]
        } else {
            [1.0; 4]
        };
        let center_rgba = if fresnel_on {
            let rgb = fresnel.col_end_rgb.eval(frame, [1.0; 3]);
            let a = fresnel.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
            [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0), a]
        } else {
            [1.0; 4]
        };
        self.scratch.cb_cache.ps_model_specific.update(
            ctx,
            &self.native_apricot.cb_ps_model_specific,
            &pack_apricot_model_specific(
                camera_pos,
                fresnel_on,
                fresnel_exp,
                edge_rgba,
                center_rgba,
                world_origin,
                viewport_uv,
            ),
        )?;

        Ok(())
    }
}

impl VfxRenderer {
    fn resolve_model_vb(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        md_idx: usize,
        frame: f32,
    ) -> Result<ID3D11Buffer> {
        let md = &self.scene_state.model_draws[md_idx];
        if md.morph_targets.len() < 2 {
            return Ok(md.mesh.native_vb.clone());
        }
        let (ia, ib, weight) =
            eval_morph_segment(&md.desc.curves.morph_curve, md.morph_targets.len(), frame);
        blend_vdrw_vertices(
            &md.morph_targets[ia],
            &md.morph_targets[ib],
            weight,
            &mut self.scratch.morph_scratch,
        );
        let needed = self.scratch.morph_scratch.len();
        if self
            .scratch
            .morph_vb
            .as_ref()
            .is_none_or(|(_, cap)| *cap < needed)
        {
            let cap = needed.next_power_of_two().max(4096);
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: cap as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut buf = None;
            // SAFETY: The dynamic vertex buffer descriptor requires no initial data and the COM output slot is live.
            unsafe {
                device.CreateBuffer(&desc, None, Some(&mut buf))?;
            }
            let buf = buf.ok_or_else(|| anyhow!("CreateBuffer (AVFX morph VB) returned null"))?;
            self.scratch.morph_vb = Some((buf, cap));
        }
        let vb = self
            .scratch
            .morph_vb
            .as_ref()
            .ok_or_else(|| anyhow!("AVFX morph VB missing"))?
            .0
            .clone();
        update_dynamic_buffer(ctx, &vb, &self.scratch.morph_scratch)?;
        Ok(vb)
    }

    fn bind_model_geometry(
        &self,
        pass: &VfxFrame,
        md: &VfxModelDraw,
        vb: &ID3D11Buffer,
        bind_cache: &mut VfxBindCache,
    ) {
        let VfxFrame {
            ctx,
            rs_cull_front,
            rs_cull_back,
            rs_cull_none,
            ..
        } = *pass;
        let rs = match md.desc.render.cull_mode {
            1 => rs_cull_back,
            2 => rs_cull_front,
            _ => rs_cull_none,
        };
        let bs = self.gpu_res.blend_states.get(&md.desc, false);
        bind_cache.set_depth_stencil(ctx, self.geometry_depth_state(pass, &md.desc), 0);
        bind_cache.set_rasterizer(ctx, rs);
        bind_cache.set_blend(ctx, bs);
        bind_cache.set_vertex_buffer(ctx, vb, 36, 0);
        bind_cache.set_index_buffer(ctx, &md.mesh.ib, DXGI_FORMAT_R16_UINT);
    }
}

#[cfg(test)]
mod tests {
    use super::{max_model_point_lights, resolve_model_light_ambient};
    use crate::assets::avfx::AvfxParticleDesc;

    #[test]
    fn resolve_model_light_ambient_switches_on_dlst() {
        let env_amb = [0.22, 0.25, 0.30];
        assert_eq!(resolve_model_light_ambient(0, env_amb), [1.0, 1.0, 1.0]);
        assert_eq!(resolve_model_light_ambient(1, env_amb), env_amb);
        assert_eq!(resolve_model_light_ambient(2, env_amb), env_amb);
    }

    #[test]
    fn max_model_point_lights_gates_on_enable_and_root_sources() {
        let mut desc = AvfxParticleDesc::default();
        assert_eq!(max_model_point_lights(&desc), 0);

        desc.render.point_light_enabled = true;
        assert_eq!(max_model_point_lights(&desc), 0);

        desc.render.point_light1_source = 1;
        assert_eq!(max_model_point_lights(&desc), 1);

        desc.render.point_light2_source = 2;
        assert_eq!(max_model_point_lights(&desc), 2);

        desc.render.point_light_enabled = false;
        assert_eq!(max_model_point_lights(&desc), 0);
    }
}
