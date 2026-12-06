use crate::assets::avfx::AvfxParticleDesc;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::vfx::eval::{NativeModelDraw, blend_vdrw_vertices, eval_morph_segment};
use crate::renderer::vfx::motion::to_sqrt_rgb3;
use crate::renderer::vfx::native_apricot::{
    ApricotCbSlot, ApricotShpkKind, pack_apricot_model_light_params, pack_apricot_model_specific,
    pack_apricot_shading_params,
};
use crate::renderer::vfx::submit_native::bindings::{
    ApricotBindArgs, ApricotInstanceCbArgs, VfxBindCache, bind_apricot_shader_and_resources,
    build_apricot_request, pick_nearest_vfx_lights_prepared, prepare_vfx_lights,
    sync_document_spfr, update_apricot_common_instance_cbs,
};
use crate::renderer::vfx::submit_native::{PlannedDraw, VfxFrame};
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

fn model_kind(md: &VfxModelDraw) -> ApricotShpkKind {
    if md.is_light_model {
        ApricotShpkKind::LightModel
    } else {
        ApricotShpkKind::Model
    }
}

impl VfxRenderer {
    pub(super) fn submit_models(&mut self, pass: &VfxFrame) -> Result<usize> {
        if self.scratch.model_evals_scratch.is_empty() {
            return Ok(0);
        }
        if !self.scratch.lights_prepared {
            prepare_vfx_lights(pass.scene_lights, &mut self.scratch.prepared_lights);
            self.scratch.lights_prepared = true;
        }
        let light_base = (
            to_sqrt_rgb3(pass.ambient_lin),
            to_sqrt_rgb3(pass.dir_col_lin),
        );
        // SAFETY: The input layout belongs to this device and outlives the call.
        unsafe {
            pass.ctx.IASetInputLayout(&self.native_apricot.model_layout);
        }
        let mut bind_cache = VfxBindCache::default();
        let count = self.scratch.model_evals_scratch.len();
        self.submit_chunked(
            (pass.device, pass.ctx),
            count,
            |vfx, i| vfx.plan_model_draw(pass, i, light_base),
            |vfx, draw| vfx.issue_model_draw(pass, draw, &mut bind_cache),
        )
    }

    /// Writes one model draw's constant blocks and resolves its shader variant.
    fn plan_model_draw(
        &mut self,
        pass: &VfxFrame,
        i: usize,
        (ambient_sqrt, dir_col_sqrt_base): ([f32; 3], [f32; 3]),
    ) -> Result<Option<PlannedDraw>> {
        let NativeModelDraw {
            md_idx,
            frame,
            world_mat,
            color_sqrt,
            dist_power,
        } = self.scratch.model_evals_scratch[i];
        {
            let md = &self.scene_state.model_draws[md_idx];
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
                    ctx: pass.ctx,
                    desc: &md.desc,
                    world: world_mat,
                    frame,
                    color_sqrt,
                    dist_power,
                    width: pass.width,
                    height: pass.height,
                    cam_near: pass.cam_near,
                    cam_far: pass.cam_far,
                    decal_centered: false,
                },
            )?;
        }
        let world_origin = (world_mat * Vec4::W).truncate();
        self.upload_model_specific(pass, md_idx, frame, world_origin)?;
        let pt_cnt = self.upload_model_lighting(
            pass,
            md_idx,
            world_origin,
            ambient_sqrt,
            dir_col_sqrt_base,
        )?;
        let Some(variant) = self.model_variant(pass.device, md_idx, pt_cnt) else {
            return Ok(None);
        };
        Ok(Some(PlannedDraw {
            item: i,
            variant,
            cbs: self.scratch.cb_cache.bindings(),
        }))
    }

    fn model_variant(
        &mut self,
        device: &ID3D11Device,
        md_idx: usize,
        pt_cnt: u8,
    ) -> Option<(u32, u32)> {
        let slot = usize::from(pt_cnt.min(2));
        let md = &mut self.scene_state.model_draws[md_idx];
        if let Some(pair) = md.cached_variants[slot] {
            return Some(pair);
        }
        let req = build_apricot_request(
            &md.desc,
            &md.extra,
            md.desc.render.dir_light_enabled,
            pt_cnt,
            false,
        );
        let pair = self
            .native_apricot
            .variant_for_draw(device, model_kind(md), req)?;
        md.cached_variants[slot] = Some(pair);
        Some(pair)
    }

    fn issue_model_draw(
        &mut self,
        pass: &VfxFrame,
        draw: &PlannedDraw,
        bind_cache: &mut VfxBindCache,
    ) -> Result<()> {
        let NativeModelDraw { md_idx, frame, .. } = self.scratch.model_evals_scratch[draw.item];
        let vb = self.resolve_model_vb(pass.device, pass.ctx, md_idx, frame)?;
        let md = &self.scene_state.model_draws[md_idx];
        self.bind_model_geometry(pass, md, &vb, bind_cache);
        let (vs, ps) = self
            .native_apricot
            .package(model_kind(md))?
            .compiled(draw.variant.0, draw.variant.1)?;
        bind_apricot_shader_and_resources(
            &self.native_apricot,
            &ApricotBindArgs {
                ctx: pass.ctx,
                vs,
                ps,
                desc: &md.desc,
                tc1_srv: &md.tc1_srv,
                extra: &md.extra,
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
        // SAFETY: The bound geometry, shaders and resources were selected for this draw above.
        unsafe {
            pass.ctx.DrawIndexed(md.mesh.index_count, 0, 0);
        }
        Ok(())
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
            self.scratch.cb_cache.write(
                pass.ctx,
                &self.native_apricot,
                ApricotCbSlot::PsShading,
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
            self.scratch.cb_cache.write(
                pass.ctx,
                &self.native_apricot,
                ApricotCbSlot::PsModelLight,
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
        self.scratch.cb_cache.write(
            ctx,
            &self.native_apricot,
            ApricotCbSlot::PsModelSpecific,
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
