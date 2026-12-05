use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::profiler::{VfxCpuStage, note_vfx_cpu_stage};
use crate::renderer::vfx::eval::{ModelEmitter, ModelFrame, append_model_draws};
use crate::renderer::vfx::shader::{MAX_QUAD_VERTS, MAX_VFX_DRAWS, upload_slice};
use crate::renderer::vfx::submit_native::bindings::{
    ApricotFrameCbArgs, upload_apricot_per_frame_cbs,
};
use crate::renderer::vfx::{VfxCullCtx, VfxCullItem, VfxRenderer, is_vfx_visible};
use crate::scene::SceneLight;
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::time::Instant;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};

mod bindings;
pub(super) use bindings::build_apricot_request;
pub(super) use bindings::{PreparedVfxLight, VfxCbCache};
mod decals;
#[cfg(test)]
pub(crate) use decals::DecalPass;
pub(crate) use decals::DecalView;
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
        if !desc.render.depth_test {
            pass.ds_disabled
        } else if desc.render.depth_write {
            &self.gpu_res.depth_write_state
        } else {
            pass.ds_read_only
        }
    }

    pub(super) fn render_native_apricot(&mut self, pass: &VfxFrame) -> Result<usize> {
        let VfxFrame {
            ctx, ds_read_only, ..
        } = *pass;
        self.scratch.model_cmd_scratch.clear();
        self.scratch.model_evals_scratch.clear();
        self.scratch.powder_verts_scratch.clear();
        self.scratch.shape_verts_scratch.clear();
        self.scratch.powder_ranges_scratch.clear();
        self.scratch.shape_ranges_scratch.clear();
        let plan_started = Instant::now();
        self.plan_models(pass);
        self.plan_quads(pass);
        self.decal_cmd_scratch.clear();
        self.decal_cmd_scratch
            .extend(self.decal_frame.hdr.iter().copied().filter(|cmd| {
                pass.bucket_filter
                    .is_none_or(|bucket| self.decal_draws[cmd.dd_idx].render_bucket == bucket)
            }));
        note_vfx_cpu_stage(VfxCpuStage::Plan, plan_started);
        if self.scratch.model_evals_scratch.is_empty()
            && self.scratch.powder_ranges_scratch.is_empty()
            && self.scratch.shape_ranges_scratch.is_empty()
            && self.decal_cmd_scratch.is_empty()
        {
            return Ok(0);
        }

        let upload_started = Instant::now();
        self.upload_native_frame(pass)?;
        note_vfx_cpu_stage(VfxCpuStage::Upload, upload_started);
        let submit_started = Instant::now();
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
        note_vfx_cpu_stage(VfxCpuStage::Submit, submit_started);
        Ok(draws)
    }
    pub(super) fn plan_models(&mut self, pass: &VfxFrame) {
        let VfxFrame {
            camera_pos,
            level_scale,
            elapsed_sec,
            cam_true_up,
            cam_right,
            ..
        } = *pass;
        let cull_ctx = VfxCullCtx::from_frame(pass);
        let model_frame = ModelFrame {
            elapsed_sec,
            camera_pos,
            cam_right,
            cam_up: cam_true_up,
        };
        for (md_idx, md) in self.scene_state.model_draws.iter().enumerate() {
            if self.scratch.model_evals_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if !md.visible {
                continue;
            }
            if !is_vfx_visible(
                VfxCullItem {
                    origin: md.world_origin,
                    bound_radius: md.bound_radius,
                    from_furniture: md.from_furniture,
                    is_chandelier: md.is_chandelier,
                    render_bucket: md.render_bucket,
                    has_parent_anim: md.parent_anim_idx.is_some(),
                },
                &cull_ctx,
            ) {
                continue;
            }
            append_model_draws(
                &mut self.scratch.model_evals_scratch,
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
    pub(super) fn upload_native_frame(&mut self, pass: &VfxFrame) -> Result<()> {
        upload_apricot_per_frame_cbs(
            &self.native_apricot,
            &mut self.scratch.cb_cache,
            &ApricotFrameCbArgs::from_vfx_frame(pass),
        )?;
        if !self.scratch.powder_verts_scratch.is_empty() {
            upload_slice(
                pass.ctx,
                &self.native_apricot.powder_vb,
                &self.scratch.powder_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }
        if !self.scratch.shape_verts_scratch.is_empty() {
            upload_slice(
                pass.ctx,
                &self.native_apricot.shape_vb,
                &self.scratch.shape_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }

        Ok(())
    }
}
