use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::eval::{
    compute_tint_rgba, eval_dist_power, eval_emitter_world, eval_life_frame,
};
use crate::renderer::vfx::motion::compute_decal_world;
use crate::renderer::vfx::native_apricot::{
    ApricotShpkKind, pack_apricot_decal_specific, pack_apricot_mat4,
};
use crate::renderer::vfx::submit_native::bindings::{
    bind_apricot_shader_and_resources, build_apricot_request, update_apricot_common_instance_cbs,
    update_cb, upload_apricot_per_frame_cbs,
};
use crate::renderer::vfx::{NativeDecalCmd, VfxRenderer, is_vfx_visible};
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

impl VfxRenderer {
    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: isolate the existing G-buffer decal submission and resource bindings"
    )]
    pub fn render_gbuffer_decals(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        vp_mat: Mat4,
        proj: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_front: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        self.collect_decals(
            DecalView {
                camera_pos,
                frustum,
                hiz,
                level_scale,
                elapsed_sec,
                show_furniture,
            },
            DecalPass::GBuffer,
        );
        if self.decal_cmd_scratch.is_empty() {
            return Ok(0);
        }

        upload_apricot_per_frame_cbs(
            ctx,
            &self.native_apricot,
            vp_mat,
            proj,
            width,
            height,
            1.0,
            0.0,
            cam_near,
            cam_far,
            None,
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

        let mut draws = 0usize;
        for idx in 0..self.decal_cmd_scratch.len() {
            let cmd = self.decal_cmd_scratch[idx];
            let dd = &self.decal_draws[cmd.dd_idx];
            let decal_mvp = vp_mat * cmd.world_mat;
            update_cb(
                ctx,
                &self.native_apricot.cb_vs_view_proj,
                &pack_apricot_mat4(decal_mvp),
            )?;
            update_cb(
                ctx,
                &self.native_apricot.cb_ps_view_proj_inv,
                &pack_apricot_mat4(decal_mvp.inverse()),
            )?;
            update_apricot_common_instance_cbs(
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
            update_cb(
                ctx,
                &self.native_apricot.cb_ps_decal_specific,
                &pack_apricot_decal_specific([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
            )?;
            let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
            let Some((vs_idx, ps_idx)) =
                self.native_apricot
                    .variant_for_draw(device, ApricotShpkKind::GBufferDecal, req)
            else {
                continue;
            };
            let (vs, ps) = self
                .native_apricot
                .package(ApricotShpkKind::GBufferDecal)?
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
                None,
                &self.samplers,
                point_clamp,
                linear_clamp,
            );
            // SAFETY: The prepared command addresses the live geometry and bindings selected for this draw.
            unsafe {
                ctx.OMSetBlendState(
                    self.blend_states.get(&dd.desc, true),
                    Some(&[0.0; 4]),
                    0xFFFF_FFFF,
                );
                ctx.DrawIndexed(36, 0, 0);
            }
            draws += 1;
        }
        // SAFETY: The null view array spans exactly the slots being cleared and lives through the context call.
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }
}

pub(super) enum DecalPass {
    GBuffer,
    Hdr(Option<ApricotRenderBucket>),
}
pub(super) struct DecalView<'a> {
    pub(super) camera_pos: Vec3,
    pub(super) frustum: &'a Frustum,
    pub(super) hiz: Option<&'a HiZOcclusion>,
    pub(super) level_scale: f32,
    pub(super) elapsed_sec: f32,
    pub(super) show_furniture: bool,
}
impl VfxRenderer {
    pub(super) fn collect_decals(&mut self, view: DecalView, target: DecalPass) {
        let DecalView {
            camera_pos,
            frustum,
            hiz,
            level_scale,
            elapsed_sec,
            show_furniture,
        } = view;
        let bucket_filter = match target {
            DecalPass::GBuffer => None,
            DecalPass::Hdr(bucket) => bucket,
        };
        self.decal_cmd_scratch.clear();
        for (dd_idx, dd) in self.decal_draws.iter().enumerate() {
            if dd.gbuffer_decal != matches!(target, DecalPass::GBuffer) || !dd.visible {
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
            let mut tint_rgba = compute_tint_rgba(
                &dd.desc,
                dd.pool.parent_tint(&dd.desc, dd.tint_rgba, None),
                frame,
                life_fade,
                dd.pool.color_sample(None),
            );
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
}
