use crate::assets::avfx::{ApricotRenderBucket, AvfxBlendMode};
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::eval::{
    ModelEmitter, ModelFrame, NativeModelDraw, append_model_draws, compute_tint_rgba,
    eval_dist_power, eval_emitter_world, eval_life_frame,
};
use crate::renderer::vfx::motion::compute_decal_world;
use crate::renderer::vfx::shader::{MAX_QUAD_VERTS, MAX_VFX_DRAWS, upload_slice};
use crate::renderer::vfx::submit_native::bindings::upload_apricot_per_frame_cbs;
use crate::renderer::vfx::{NativeDecalCmd, VfxRenderer, is_vfx_visible};
use crate::scene::SceneLight;
use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
    ID3D11RasterizerState, ID3D11SamplerState, ID3D11ShaderResourceView,
};

mod bindings;
mod decals;
mod geometry;
mod model;
mod surfaces;

#[derive(Clone, Copy)]
pub(super) struct VfxFrame<'a> {
    pub(super) device: &'a ID3D11Device,
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) camera_pos: Vec3,
    pub(super) vp_mat: Mat4,
    pub(super) proj: Mat4,
    pub(super) frustum: &'a Frustum,
    pub(super) hiz: Option<&'a HiZOcclusion>,
    pub(super) cam_near: f32,
    pub(super) cam_far: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub(super) hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub(super) reflection_cube_srv: &'a ID3D11ShaderResourceView,
    pub(super) adapted_lum_srv: &'a ID3D11ShaderResourceView,
    pub(super) scene_lights: &'a [SceneLight],
    pub(super) ambient_lin: [f32; 3],
    pub(super) dir_toward_surface: Vec3,
    pub(super) dir_col_lin: [f32; 3],
    pub(super) hdr_scale: f32,
    pub(super) tm_blend: f32,
    pub(super) level_scale: f32,
    pub(super) ds_read_only: &'a ID3D11DepthStencilState,
    pub(super) ds_disabled: &'a ID3D11DepthStencilState,
    pub(super) rs_cull_back: &'a ID3D11RasterizerState,
    pub(super) rs_cull_front: &'a ID3D11RasterizerState,
    pub(super) rs_cull_none: &'a ID3D11RasterizerState,
    pub(super) point_clamp: &'a ID3D11SamplerState,
    pub(super) linear_clamp: &'a ID3D11SamplerState,
    pub(super) elapsed_sec: f32,
    pub(super) show_furniture: bool,
    pub(super) bucket_filter: Option<ApricotRenderBucket>,
    pub(super) dof_lut_override: Option<(&'a ID3D11ShaderResourceView, f32, f32)>,
    pub(super) cam_up: Vec3,
    pub(super) cam_true_up: Vec3,
    pub(super) cam_right: Vec3,
}
impl VfxRenderer {
    pub(super) fn render_native_apricot(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            ctx, ds_read_only, ..
        } = *pass;
        self.model_cmd_scratch.clear();
        self.powder_verts_scratch.clear();
        self.shape_verts_scratch.clear();
        self.powder_ranges_scratch.clear();
        self.shape_ranges_scratch.clear();
        self.decal_cmd_scratch.clear();
        let model_evals = self.plan_models(pass);
        self.plan_quads(pass);
        self.plan_decals(pass);
        if model_evals.is_empty()
            && self.powder_ranges_scratch.is_empty()
            && self.shape_ranges_scratch.is_empty()
            && self.decal_cmd_scratch.is_empty()
        {
            return Ok(0);
        }

        self.upload_native_frame(pass)?;
        // SAFETY: The bound layout and buffers belong to this device; the slices remain valid during the calls.
        unsafe {
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetDepthStencilState(ds_read_only, 0);
        }
        let mut draws = self.submit_models(pass, model_evals)?;
        draws += self.submit_powder(pass)?;
        draws += self.submit_shapes(pass)?;
        draws += self.submit_decals(pass)?;
        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }
    pub(super) fn plan_models(&self, pass: &VfxFrame) -> Vec<NativeModelDraw> {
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
        let model_frame = ModelFrame {
            elapsed_sec,
            camera_pos,
            cam_right,
            cam_up: cam_true_up,
        };
        let mut model_evals = Vec::with_capacity(self.model_draws.len().min(64));
        for (md_idx, md) in self.model_draws.iter().enumerate() {
            if model_evals.len() >= MAX_VFX_DRAWS {
                break;
            }
            if !md.visible {
                continue;
            }
            let eff_hiz = if md.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                md.world_origin,
                md.bound_radius,
                md.from_furniture,
                md.is_chandelier,
                md.render_bucket,
                bucket_filter,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            append_model_draws(
                &mut model_evals,
                MAX_VFX_DRAWS,
                &model_frame,
                &ModelEmitter {
                    index: md_idx,
                    desc: &md.desc,
                    pool: &md.pool,
                    base_world: md.base_world,
                    tint: md.tint_rgba,
                    alpha_scale: if md.is_chandelier { level_scale } else { 1.0 },
                    phase: md.phase,
                    has_dist_texture: md.extra.td.is_some(),
                },
            );
        }
        model_evals
    }
    pub(super) fn plan_decals(&mut self, pass: &VfxFrame) {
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
        for (dd_idx, dd) in self.decal_draws.iter().enumerate() {
            if dd.gbuffer_decal || !dd.visible {
                continue;
            }
            let eff_hiz = if dd.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                dd.world_origin,
                dd.bound_radius,
                dd.from_furniture,
                dd.is_chandelier,
                dd.render_bucket,
                bucket_filter,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&dd.desc, elapsed_sec, dd.phase);
            let mut tint_rgba = compute_tint_rgba(&dd.desc, dd.tint_rgba, frame, life_fade, true);
            if dd.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let emit_world = eval_emitter_world(dd.base_world, &dd.desc, &dd.pool);
            let world_mat = compute_decal_world(&dd.desc, emit_world, dd.scaling_scale, frame);
            let dist_power = eval_dist_power(&dd.desc, dd.extra.td.is_some(), frame);
            self.decal_cmd_scratch.push(NativeDecalCmd {
                dd_idx,
                frame,
                world_mat,
                color_sqrt: tint_rgba,
                dist_power,
            });
        }
    }
    pub(super) fn upload_native_frame(&self, pass: &VfxFrame) -> Result<()> {
        let VfxFrame {
            ctx,
            vp_mat,
            proj,
            cam_near,
            cam_far,
            hdr_scale,
            tm_blend,
            dof_lut_override,
            ..
        } = *pass;
        upload_apricot_per_frame_cbs(
            ctx,
            &self.native_apricot,
            vp_mat,
            proj,
            hdr_scale,
            tm_blend,
            cam_near,
            cam_far,
            dof_lut_override.map(|(_, s, r)| (s, r)),
        )?;
        if !self.powder_verts_scratch.is_empty() {
            upload_slice(
                ctx,
                &self.native_apricot.powder_vb,
                &self.powder_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }
        if !self.shape_verts_scratch.is_empty() {
            upload_slice(
                ctx,
                &self.native_apricot.shape_vb,
                &self.shape_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }

        Ok(())
    }
    fn select_native_blend_state<'a>(
        &'a self,
        kind: AvfxBlendMode,
        alpha_bs: &'a ID3D11BlendState,
    ) -> &'a ID3D11BlendState {
        match kind {
            AvfxBlendMode::Alpha => alpha_bs,
            AvfxBlendMode::Additive => &self.bs_native_additive,
            AvfxBlendMode::Subtract => &self.bs_native_subtract,
            AvfxBlendMode::Screen => &self.bs_vfx_screen,
            AvfxBlendMode::Multiply => &self.bs_vfx_multiply,
        }
    }
}
