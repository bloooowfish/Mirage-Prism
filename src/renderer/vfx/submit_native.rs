use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::eval::{ModelEmitter, ModelFrame, append_model_draws};
use crate::renderer::vfx::shader::{MAX_QUAD_VERTS, MAX_VFX_DRAWS, upload_slice};
use crate::renderer::vfx::submit_native::bindings::upload_apricot_per_frame_cbs;
use crate::renderer::vfx::{VfxRenderer, is_vfx_visible};
use crate::scene::SceneLight;
use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};

mod bindings;
pub(super) use bindings::build_apricot_request;
mod decals;
use decals::{DecalPass, DecalView};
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
    pub(super) fn geometry_depth_state<'a>(
        &'a self,
        pass: &VfxFrame<'a>,
        desc: &crate::assets::avfx::AvfxParticleDesc,
    ) -> &'a ID3D11DepthStencilState {
        // 0x1403E119A..11B8: DsDt and DsDw become bits 8 and 9. 0x140386FD0 packs test/write independently.
        if !desc.depth_test {
            pass.ds_disabled
        } else if desc.depth_write {
            &self.depth_write_state
        } else {
            pass.ds_read_only
        }
    }

    pub(super) fn render_native_apricot(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            ctx, ds_read_only, ..
        } = *pass;
        self.model_cmd_scratch.clear();
        self.model_evals_scratch.clear();
        self.powder_verts_scratch.clear();
        self.shape_verts_scratch.clear();
        self.powder_ranges_scratch.clear();
        self.shape_ranges_scratch.clear();
        self.plan_models(pass);
        self.plan_quads(pass);
        self.collect_decals(
            DecalView {
                camera_pos: pass.camera_pos,
                frustum: pass.frustum,
                hiz: pass.hiz,
                level_scale: pass.level_scale,
                elapsed_sec: pass.elapsed_sec,
                show_furniture: pass.show_furniture,
            },
            DecalPass::Hdr(pass.bucket_filter),
        );
        if self.model_evals_scratch.is_empty()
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
        let mut draws = self.submit_models(pass)?;
        draws += self.submit_powder(pass)?;
        draws += self.submit_shapes(pass)?;
        draws += self.submit_decals(pass)?;
        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
            ctx.OMSetDepthStencilState(ds_read_only, 0);
        }
        Ok(draws)
    }
    pub(super) fn plan_models(&mut self, pass: &VfxFrame) {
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
        for (md_idx, md) in self.model_draws.iter().enumerate() {
            if self.model_evals_scratch.len() >= MAX_VFX_DRAWS {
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
                &mut self.model_evals_scratch,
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
    }
    pub(super) fn upload_native_frame(&self, pass: &VfxFrame) -> Result<()> {
        let VfxFrame {
            ctx,
            vp_mat,
            proj,
            cam_near,
            cam_far,
            width,
            height,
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
            width,
            height,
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
}
