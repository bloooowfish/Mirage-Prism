use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_VIEWPORT, ID3D11DepthStencilView, ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::culling::{Frustum, transform_aabb};
use super::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use super::params::{
    compute_light_scissor, compute_shadow_focus_and_band, compute_shadow_matrices_from_focus,
    pack_directional_light_param, pack_directional_shadow_param, pack_fake_specular_param,
    pack_local_light_param_with_slot,
};
use super::types::{RenderOptions, SHADOW_MAP_SIZE};
use super::{CachedDirShadow, Renderer};
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::{Camera, pack_common_parameter};
use crate::renderer::omni_shadow::{BakedShadowKind, compute_plane_skew, pack_omni_shadow_param};
use crate::scene::SceneLightShape;

struct LightBankTargets {
    light_diff_rtv: ID3D11RenderTargetView,
    light_spec_rtv: ID3D11RenderTargetView,
    depth_dsv: ID3D11DepthStencilView,
    depth_copy_srv: ID3D11ShaderResourceView,
    occlusion_srv: ID3D11ShaderResourceView,
    gbuf_0: ID3D11ShaderResourceView,
    gbuf_1: ID3D11ShaderResourceView,
    gbuf_2: ID3D11ShaderResourceView,
    gbuf_3: ID3D11ShaderResourceView,
    gbuf_4: ID3D11ShaderResourceView,
    light_draw_cb: windows::Win32::Graphics::Direct3D11::ID3D11Buffer,
}

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::too_many_lines,
        clippy::undocumented_unsafe_blocks,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn render_directional_shadow_and_lighting(
        &mut self,
        camera: &Camera,
        view: Mat4,
        eval_env: &EvaluatedEnv,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        vp: &D3D11_VIEWPORT,
        options: RenderOptions,
    ) -> Result<()> {
        unbind_ps_srvs(&self.ctx);
        let key_dir = eval_env.sun_dir;
        if options.is_indoor {
            unsafe {
                self.ctx
                    .ClearRenderTargetView(&self.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
                self.ctx
                    .ClearRenderTargetView(&self.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
                self.ctx
                    .ClearRenderTargetView(&self.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            }
            if eval_env.fake_specular_count > 0 {
                let lp_dummy = pack_directional_light_param(Vec3::Y, [0.0; 3], [0.0; 3]);
                update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_dummy)?;
                let fs_bytes = pack_fake_specular_param(
                    &eval_env.fake_specular_dirs_world,
                    &eval_env.fake_specular_colors,
                    view,
                );
                update_dynamic_buffer(&self.ctx, &self.cb_fake_specular, &fs_bytes)?;
                let ps = &self.native.dir_fake_spec_ps[(eval_env.fake_specular_count - 1).min(2)];
                let light_rtvs = [
                    Some(self.targets.light_diff_rtv.clone()),
                    Some(self.targets.light_spec_rtv.clone()),
                ];
                unsafe {
                    self.ctx
                        .OMSetRenderTargets(Some(&light_rtvs), Some(&self.targets.depth_dsv));
                    self.ctx.OMSetDepthStencilState(&self.ds_dir_light, 1);
                    self.ctx
                        .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    self.ctx.RSSetState(&self.rs_cull_back);
                    self.ctx.RSSetViewports(Some(&[*vp]));
                    self.ctx.IASetInputLayout(&self.native.dir_layout);
                    let vb_stride = 12u32;
                    let vb_off = 0u32;
                    self.ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(self.native.quad_vb.clone())),
                        Some(&vb_stride),
                        Some(&vb_off),
                    );
                    self.ctx
                        .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
                    self.ctx
                        .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.ctx.VSSetShader(&self.native.dir_vs, None);
                    self.ctx
                        .VSSetConstantBuffers(0, Some(&[Some(self.cb_common.clone())]));
                    self.ctx.PSSetShader(ps, None);
                    self.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.cb_common.clone()),
                            Some(self.cb_camera.clone()),
                            Some(self.cb_dir_light.clone()),
                            Some(self.cb_dir_draw_zero.clone()),
                            Some(self.cb_fake_specular.clone()),
                        ]),
                    );
                    self.ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(self.targets.depth_copy_srv.clone()),
                            Some(self.spm_srv.clone()),
                            Some(self.targets.gbuf_srv[0].clone()),
                            Some(self.targets.gbuf_srv[1].clone()),
                            Some(self.targets.gbuf_srv[2].clone()),
                        ]),
                    );
                    self.ctx.PSSetSamplers(
                        0,
                        Some(&[
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                        ]),
                    );
                    self.ctx.DrawIndexed(6, 0, 0);
                    self.ctx.OMSetRenderTargets(None, None);
                }
                unbind_ps_srvs(&self.ctx);
            }
            let _ = active_occlusion_srv;
            return Ok(());
        }
        if options.enable_shadows {
            let (focus, ext, eye_dist, far_z, band) = compute_shadow_focus_and_band(
                camera,
                key_dir,
                self.bounds_min,
                self.bounds_max,
                self.territory_id,
            );
            let cache_hit = self.cached_dir_shadow.as_ref().is_some_and(|c| {
                c.show_furniture == options.show_furniture
                    && c.floor_band == band
                    && c.anim_epoch == self.anim_motion_epoch
                    && c.key_dir.dot(key_dir) >= 0.99999
                    && c.focus.distance(focus) <= 1.25
            });

            let (shadow_view, shadow_proj) = if let Some(cached) =
                self.cached_dir_shadow.as_ref().filter(|_| cache_hit)
            {
                (cached.shadow_view, cached.shadow_proj)
            } else {
                let (sv, sp) =
                    compute_shadow_matrices_from_focus(focus, ext, eye_dist, far_z, key_dir);
                let sp_t = sp.transpose();
                update_dynamic_buffer(
                    &self.ctx,
                    &self.cb_shadow_proj,
                    cast_slice(&sp_t.to_cols_array()),
                )?;

                let shadow_frustum = Frustum::from_view_proj(sp * sv);
                let shadow_vp = D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: SHADOW_MAP_SIZE as f32,
                    Height: SHADOW_MAP_SIZE as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                unsafe {
                    self.ctx
                        .ClearDepthStencilView(&self.shadow_dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
                    self.ctx.RSSetViewports(Some(&[shadow_vp]));
                    self.ctx.OMSetRenderTargets(None, Some(&self.shadow_dsv));
                    self.ctx.OMSetDepthStencilState(&self.ds_shadow_depth, 0);
                    self.ctx.VSSetShader(&self.shaders.shadow_depth_vs, None);
                    self.ctx.PSSetShader(None, None);
                    self.ctx.VSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.cb_shadow_proj.clone()),
                            Some(self.cb_instancing.clone()),
                        ]),
                    );
                    self.ctx
                        .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                }

                let mut cur_cutout = false;
                for batch_idx in 0..self.batches.len() {
                    self.active_indices_scratch.clear();
                    {
                        let batch = &self.batches[batch_idx];
                        if batch.mesh_index_count == 0 || batch.is_transparent {
                            continue;
                        }
                        if !batch.any_always_visible
                            && !shadow_frustum
                                .intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
                        {
                            continue;
                        }
                        for (i, inst) in batch.instances.iter().enumerate() {
                            if inst.visible
                                && inst.cast_dir_shadow
                                && (options.show_furniture || !inst.is_furniture)
                                && (inst.always_visible
                                    || shadow_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
                            {
                                self.active_indices_scratch.push(i);
                            }
                        }
                    }
                    let active_len = self.active_indices_scratch.len();
                    if active_len == 0 {
                        continue;
                    }
                    let (mesh_index_count, mesh_start_index) = {
                        let batch = &self.batches[batch_idx];
                        let rs = if batch.two_sided {
                            &self.rs_shadow_none
                        } else {
                            &self.rs_shadow_back
                        };
                        let cutout_setup = if batch.uses_discard {
                            batch
                                .shadow_cutout_layout
                                .as_ref()
                                .zip(batch.cutout_srv.as_ref())
                                .zip(batch.cutout_sampler.as_ref())
                        } else {
                            None
                        };
                        unsafe {
                            self.ctx.RSSetState(rs);
                            if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                                if !cur_cutout {
                                    self.ctx.VSSetShader(&self.shaders.shadow_cutout_vs, None);
                                    self.ctx.PSSetShader(&self.shaders.shadow_cutout_ps, None);
                                    cur_cutout = true;
                                }
                                self.ctx.IASetInputLayout(cutout_layout);
                                self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                                self.ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
                            } else {
                                if cur_cutout {
                                    self.ctx.VSSetShader(&self.shaders.shadow_depth_vs, None);
                                    self.ctx.PSSetShader(None, None);
                                    self.ctx.PSSetShaderResources(0, Some(&[None]));
                                    cur_cutout = false;
                                }
                                self.ctx.IASetInputLayout(&batch.shadow_layout);
                            }
                            let vbs = [
                                Some(batch.vb.clone()),
                                Some(batch.vb.clone()),
                                Some(batch.vb.clone()),
                            ];
                            self.ctx.IASetVertexBuffers(
                                0,
                                3,
                                Some(vbs.as_ptr()),
                                Some(batch.vb_strides.as_ptr()),
                                Some(batch.vb_offsets.as_ptr()),
                            );
                            self.ctx
                                .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                        }
                        (batch.mesh_index_count, batch.mesh_start_index)
                    };

                    let mut off = 0usize;
                    while off < active_len {
                        let count = (active_len - off).min(33);
                        self.instance_scratch.fill(0.0);
                        {
                            let batch = &self.batches[batch_idx];
                            for (ci, &inst_idx) in self.active_indices_scratch[off..off + count]
                                .iter()
                                .enumerate()
                            {
                                let inst = &batch.instances[inst_idx];
                                let mv_t = (sv * inst.world).transpose();
                                let s_off = ci * 24;
                                self.instance_scratch[s_off..s_off + 4]
                                    .copy_from_slice(&mv_t.x_axis.to_array());
                                self.instance_scratch[s_off + 4..s_off + 8]
                                    .copy_from_slice(&mv_t.y_axis.to_array());
                                self.instance_scratch[s_off + 8..s_off + 12]
                                    .copy_from_slice(&mv_t.z_axis.to_array());
                            }
                        }
                        update_dynamic_buffer(
                            &self.ctx,
                            &self.cb_instancing,
                            cast_slice(&self.instance_scratch),
                        )?;
                        unsafe {
                            self.ctx.DrawIndexedInstanced(
                                mesh_index_count,
                                count as u32,
                                mesh_start_index,
                                0,
                                0,
                            );
                        }
                        off += count;
                    }
                }
                if cur_cutout {
                    unsafe {
                        self.ctx.PSSetShader(None, None);
                        self.ctx.PSSetShaderResources(0, Some(&[None]));
                    }
                }
                self.cached_dir_shadow = Some(CachedDirShadow {
                    shadow_view: sv,
                    shadow_proj: sp,
                    focus,
                    floor_band: band,
                    key_dir,
                    show_furniture: options.show_furniture,
                    anim_epoch: self.anim_motion_epoch,
                });
                (sv, sp)
            };

            let tex_bias = Mat4::from_cols(
                Vec4::new(0.5, 0.0, 0.0, 0.0),
                Vec4::new(0.0, -0.5, 0.0, 0.0),
                Vec4::new(0.0, 0.0, 1.0, 0.0),
                Vec4::new(0.5, 0.5, 0.0, 1.0),
            );
            let shadow_from_view = tex_bias * shadow_proj * shadow_view * view.inverse();
            let dir_shadow_bytes = pack_directional_shadow_param(shadow_from_view);
            update_dynamic_buffer(&self.ctx, &self.cb_dir_shadow, &dir_shadow_bytes)?;

            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx.RSSetViewports(Some(&[*vp]));
                self.ctx
                    .ClearRenderTargetView(&self.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
                self.ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.shadow_mask_rtv.clone())]),
                    Some(&self.targets.depth_dsv),
                );
                self.ctx
                    .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                self.ctx.OMSetDepthStencilState(&self.ds_local_light, 0);
                self.ctx.RSSetState(&self.rs_cull_back);
                self.ctx.IASetInputLayout(&self.native.dirshadow_layout);
                let vb_stride = 12u32;
                let vb_off = 0u32;
                self.ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native.quad_vb.clone())),
                    Some(&vb_stride),
                    Some(&vb_off),
                );
                self.ctx
                    .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
                self.ctx
                    .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                self.ctx.VSSetShader(&self.native.dirshadow_vs, None);
                self.ctx.PSSetShader(&self.native.dirshadow_ps, None);
                self.ctx
                    .VSSetConstantBuffers(0, Some(&[Some(self.cb_dir_shadow.clone())]));
                self.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_common.clone()),
                        Some(self.cb_camera.clone()),
                        Some(self.cb_dir_shadow.clone()),
                    ]),
                );
                self.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.targets.depth_copy_srv.clone()),
                        Some(self.shadow_srv.clone()),
                    ]),
                );
                self.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.point_clamp.clone()),
                        Some(self.shadow_cmp_sampler.clone()),
                    ]),
                );
                self.ctx.DrawIndexed(6, 0, 0);
            }
            unbind_ps_srvs(&self.ctx);
        } else {
            unsafe {
                self.ctx
                    .ClearRenderTargetView(&self.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
            }
        }

        // 5. DIRECTIONAL LIGHTING PASSES (directionallighting.shpk)
        let light_rtvs = [
            Some(self.targets.light_diff_rtv.clone()),
            Some(self.targets.light_spec_rtv.clone()),
        ];
        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.ctx
                .ClearRenderTargetView(&self.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.targets.depth_dsv));
            self.ctx.OMSetDepthStencilState(&self.ds_dir_light, 1);
            self.ctx.RSSetState(&self.rs_cull_back);
            self.ctx.IASetInputLayout(&self.native.dir_layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.ctx
                .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.ctx.VSSetShader(&self.native.dir_vs, None);
            self.ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.cb_common.clone())]));
        }

        let key_diff = if self.territory_id == 0 {
            [0.95 * level_scale, 0.90 * level_scale, 0.82 * level_scale]
        } else {
            [
                eval_env.dir_light_color_sq[0] * level_scale,
                eval_env.dir_light_color_sq[1] * level_scale,
                eval_env.dir_light_color_sq[2] * level_scale,
            ]
        };
        let dir_spec_gain = if self.territory_id == 0 {
            0.70
        } else {
            eval_env.local_specular_gain_sq.sqrt()
        };
        let key_spec = [
            key_diff[0] * dir_spec_gain,
            key_diff[1] * dir_spec_gain,
            key_diff[2] * dir_spec_gain,
        ];

        // 5a. Key overhead directional light
        let key_dir_view = (view * Vec4::from((key_dir, 0.0)))
            .truncate()
            .normalize_or_zero();
        let lp_key = pack_directional_light_param(key_dir_view, key_diff, key_spec);
        update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_key)?;
        unsafe {
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            if options.enable_shadows {
                self.ctx
                    .PSSetShader(&self.native.dir_shadow_masked_ps, None);
                self.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_common.clone()),
                        Some(self.cb_camera.clone()),
                        Some(self.cb_dir_light.clone()),
                        Some(self.cb_dir_draw_zero.clone()),
                        Some(self.cb_cloud_zero.clone()),
                        Some(self.cb_dir_shadow.clone()),
                    ]),
                );
                self.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.targets.depth_copy_srv.clone()),
                        Some(self.sss_zero_srv.clone()),
                        Some(self.spm_srv.clone()),
                        Some(self.targets.gbuf_srv[0].clone()),
                        Some(self.targets.gbuf_srv[1].clone()),
                        Some(self.targets.gbuf_srv[2].clone()),
                        Some(self.targets.gbuf_srv[4].clone()),
                        Some(self.white_1x1_srv.clone()),
                        Some(self.targets.shadow_mask_srv.clone()),
                    ]),
                );
                self.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.linear_clamp.clone()),
                    ]),
                );
            } else {
                self.ctx.PSSetShader(&self.native.dir_ps, None);
                self.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_common.clone()),
                        Some(self.cb_camera.clone()),
                        Some(self.cb_dir_light.clone()),
                        Some(self.cb_dir_draw_zero.clone()),
                    ]),
                );
                self.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.targets.depth_copy_srv.clone()),
                        Some(active_occlusion_srv.clone()),
                        Some(self.sss_zero_srv.clone()),
                        Some(self.spm_srv.clone()),
                        Some(self.targets.gbuf_srv[0].clone()),
                        Some(self.targets.gbuf_srv[1].clone()),
                        Some(self.targets.gbuf_srv[2].clone()),
                        Some(self.targets.gbuf_srv[4].clone()),
                    ]),
                );
                self.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                    ]),
                );
            }
            self.ctx.DrawIndexed(6, 0, 0);
            self.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.ctx);
        Ok(())
    }

    #[expect(
        clippy::undocumented_unsafe_blocks,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn render_bank1_dir_lighting(
        &mut self,
        view: Mat4,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        vp: &D3D11_VIEWPORT,
        options: RenderOptions,
    ) -> Result<()> {
        unbind_ps_srvs(&self.ctx);
        let light_rtvs = [
            Some(self.bank1.light_diff_rtv.clone()),
            Some(self.bank1.light_spec_rtv.clone()),
        ];
        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.bank1.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.ctx
                .ClearRenderTargetView(&self.bank1.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.bank1.depth_dsv));
            self.ctx.OMSetDepthStencilState(&self.ds_dir_light, 1);
            self.ctx
                .OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.RSSetState(&self.rs_cull_back);
            self.ctx.RSSetViewports(Some(&[*vp]));
            self.ctx.IASetInputLayout(&self.native.dir_layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.ctx
                .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.native.dir_vs, None);
            self.ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.cb_common.clone())]));
        }

        if options.is_indoor {
            if eval_env.fake_specular_count > 0 {
                let lp_dummy = pack_directional_light_param(Vec3::Y, [0.0; 3], [0.0; 3]);
                update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_dummy)?;
                let fs_bytes = pack_fake_specular_param(
                    &eval_env.fake_specular_dirs_world,
                    &eval_env.fake_specular_colors,
                    view,
                );
                update_dynamic_buffer(&self.ctx, &self.cb_fake_specular, &fs_bytes)?;
                let ps = &self.native.dir_fake_spec_ps[(eval_env.fake_specular_count - 1).min(2)];
                unsafe {
                    self.ctx.PSSetShader(ps, None);
                    self.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.cb_common.clone()),
                            Some(self.cb_camera.clone()),
                            Some(self.cb_dir_light.clone()),
                            Some(self.cb_light_draw_semi.clone()),
                            Some(self.cb_fake_specular.clone()),
                        ]),
                    );
                    self.ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(self.bank1.depth_copy_srv.clone()),
                            Some(self.spm_srv.clone()),
                            Some(self.bank1.gbuf_srv[0].clone()),
                            Some(self.bank1.gbuf_srv[1].clone()),
                            Some(self.bank1.gbuf_srv[2].clone()),
                        ]),
                    );
                    self.ctx.PSSetSamplers(
                        0,
                        Some(&[
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                            Some(self.point_clamp.clone()),
                        ]),
                    );
                    self.ctx.DrawIndexed(6, 0, 0);
                }
            }
        } else {
            let key_diff = if self.territory_id == 0 {
                [0.95 * level_scale, 0.90 * level_scale, 0.82 * level_scale]
            } else {
                [
                    eval_env.dir_light_color_sq[0] * level_scale,
                    eval_env.dir_light_color_sq[1] * level_scale,
                    eval_env.dir_light_color_sq[2] * level_scale,
                ]
            };
            let dir_spec_gain = if self.territory_id == 0 {
                0.70
            } else {
                eval_env.local_specular_gain_sq.sqrt()
            };
            let key_spec = [
                key_diff[0] * dir_spec_gain,
                key_diff[1] * dir_spec_gain,
                key_diff[2] * dir_spec_gain,
            ];
            let key_dir_view = (view * Vec4::from((eval_env.sun_dir, 0.0)))
                .truncate()
                .normalize_or_zero();
            let lp_key = pack_directional_light_param(key_dir_view, key_diff, key_spec);
            update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_key)?;
            unsafe {
                self.ctx.PSSetShader(&self.native.dir_ps, None);
                self.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_common.clone()),
                        Some(self.cb_camera.clone()),
                        Some(self.cb_dir_light.clone()),
                        Some(self.cb_light_draw_semi.clone()),
                    ]),
                );
                self.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.bank1.depth_copy_srv.clone()),
                        Some(self.dummy_occlusion_srv.clone()),
                        Some(self.sss_zero_srv.clone()),
                        Some(self.spm_srv.clone()),
                        Some(self.bank1.gbuf_srv[0].clone()),
                        Some(self.bank1.gbuf_srv[1].clone()),
                        Some(self.bank1.gbuf_srv[2].clone()),
                        Some(self.bank1.gbuf_srv[3].clone()),
                    ]),
                );
                self.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                        Some(self.point_clamp.clone()),
                    ]),
                );
                self.ctx.DrawIndexed(6, 0, 0);
            }
        }
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.ctx);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_local_lights(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        eval_env: &EvaluatedEnv,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        elapsed_sec: f32,
        w: f32,
        h: f32,
        options: RenderOptions,
    ) -> Result<()> {
        let bank = LightBankTargets {
            light_diff_rtv: self.targets.light_diff_rtv.clone(),
            light_spec_rtv: self.targets.light_spec_rtv.clone(),
            depth_dsv: self.targets.depth_dsv.clone(),
            depth_copy_srv: self.targets.depth_copy_srv.clone(),
            occlusion_srv: active_occlusion_srv.clone(),
            gbuf_0: self.targets.gbuf_srv[0].clone(),
            gbuf_1: self.targets.gbuf_srv[1].clone(),
            gbuf_2: self.targets.gbuf_srv[2].clone(),
            gbuf_3: self.targets.gbuf_srv[3].clone(),
            gbuf_4: self.targets.gbuf_srv[4].clone(),
            light_draw_cb: self.cb_dir_draw_zero.clone(),
        };
        self.render_local_lights_for_bank(
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            eval_env,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
            &bank,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_bank1_local_lights(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        elapsed_sec: f32,
        w: f32,
        h: f32,
        options: RenderOptions,
    ) -> Result<()> {
        let bank = LightBankTargets {
            light_diff_rtv: self.bank1.light_diff_rtv.clone(),
            light_spec_rtv: self.bank1.light_spec_rtv.clone(),
            depth_dsv: self.bank1.depth_dsv.clone(),
            depth_copy_srv: self.bank1.depth_copy_srv.clone(),
            occlusion_srv: self.dummy_occlusion_srv.clone(),
            gbuf_0: self.bank1.gbuf_srv[0].clone(),
            gbuf_1: self.bank1.gbuf_srv[1].clone(),
            gbuf_2: self.bank1.gbuf_srv[2].clone(),
            gbuf_3: self.dummy_occlusion_srv.clone(),
            gbuf_4: self.bank1.gbuf_srv[3].clone(),
            light_draw_cb: self.cb_light_draw_semi.clone(),
        };
        self.render_local_lights_for_bank(
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            eval_env,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
            &bank,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::cognitive_complexity,
        clippy::too_many_lines,
        clippy::undocumented_unsafe_blocks,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    fn render_local_lights_for_bank(
        &mut self,
        camera: &Camera,
        frustum: &Frustum,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        eval_env: &EvaluatedEnv,
        level_scale: f32,
        elapsed_sec: f32,
        w: f32,
        h: f32,
        options: RenderOptions,
        bank: &LightBankTargets,
    ) -> Result<()> {
        if !options.enable_point_lights || self.scene_lights.is_empty() {
            return Ok(());
        }
        unbind_ps_srvs(&self.ctx);
        let light_rtvs = [
            Some(bank.light_diff_rtv.clone()),
            Some(bank.light_spec_rtv.clone()),
        ];
        unsafe {
            self.ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&bank.depth_dsv));
            self.ctx
                .OMSetBlendState(&self.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(bank.depth_copy_srv.clone()),
                    Some(bank.occlusion_srv.clone()),
                    Some(self.spm_srv.clone()),
                    Some(bank.gbuf_0.clone()),
                    Some(bank.gbuf_1.clone()),
                    Some(bank.gbuf_2.clone()),
                    Some(bank.gbuf_3.clone()),
                    Some(bank.gbuf_4.clone()),
                    Some(self.attenuation_lut_srv.clone()),
                ]),
            );
            self.ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.point_clamp.clone()),
                    Some(self.linear_clamp.clone()),
                    Some(self.shadow_cmp_sampler.clone()),
                    Some(self.point_clamp.clone()),
                ]),
            );
        }

        let common_light = pack_common_parameter(w, h, 0.9999);
        update_dynamic_buffer(&self.ctx, &self.cb_common, &common_light)?;
        let inv_view = view.inverse();
        let vp_mat = proj * view;
        let cam_margin = camera.near * 3.0 + 0.15;

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum VolMeshKind {
            Quad,
            Sphere,
            Cone,
            Box,
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum DepthSideMode {
            Quad,
            Front,
            Back,
        }

        let mut cur_mesh: Option<VolMeshKind> = None;
        let mut cur_depth_mode: Option<DepthSideMode> = None;
        let mut cur_vs_ptr = 0usize;
        let mut cur_ps_ptr = 0usize;
        let mut cur_layout_ptr = 0usize;
        let mut cur_vs_cb_vol: Option<bool> = None;
        let mut cur_use_shadow_cbs: Option<bool> = None;
        let mut cur_srv_layout_noao: Option<bool> = Some(false);

        for (light_idx, l) in self.scene_lights.iter().enumerate() {
            if !l.visible || (l.from_furniture && !options.show_furniture) {
                continue;
            }
            let is_window_flat = l.shape == SceneLightShape::Flat && l.follows_directional_light;
            if is_window_flat && (!eval_env.is_day || compute_plane_skew(l, eval_env).2 <= 0.001) {
                continue;
            }
            let base_scale = if is_window_flat || l.from_furniture {
                1.0
            } else if l.is_chandelier {
                level_scale
            } else {
                level_scale.clamp(0.01, 1.0)
            };
            let amp = self
                .light_flicker_amp
                .get(light_idx)
                .copied()
                .unwrap_or(0.0);
            let flicker = if options.enable_vfx
                && options.enable_light_flicker
                && amp > 0.0
                && elapsed_sec > 0.0
            {
                let phase = light_idx as f32 * 2.17;
                let wave = (elapsed_sec * 5.3 + phase).sin() * 0.55
                    + (elapsed_sec * 11.7 + phase * 1.9).sin() * 0.30
                    + (elapsed_sec * 19.1 + phase * 0.7).sin() * 0.15;
                (1.0 + amp * wave).clamp(0.75, 1.25)
            } else {
                1.0
            };
            let l_scale = base_scale * flicker;
            if l_scale <= 0.01 {
                continue;
            }

            // Frustum + conservative Hi-Z culling
            let (bound_min, bound_max, bs_center, bs_radius) = if l.shape == SceneLightShape::Spot {
                let outer_deg = (l.spot_angle_deg.clamp(1.0, 170.0)
                    + l.spot_cone_falloff_deg.max(0.5))
                .clamp(1.5, 175.0);
                let half_outer = (outer_deg * 0.5).to_radians();
                if half_outer < 72.0f32.to_radians() {
                    let fwd = l.direction.normalize_or(Vec3::NEG_Y);
                    let ref_up =
                        if fwd.abs_diff_eq(Vec3::Y, 1e-3) || fwd.abs_diff_eq(Vec3::NEG_Y, 1e-3) {
                            Vec3::Z
                        } else {
                            Vec3::Y
                        };
                    let right = fwd.cross(ref_up).normalize();
                    let up = right.cross(fwd);
                    let cone_len = l.effective_range * 1.04;
                    let cone_rad = cone_len * half_outer.tan() * 1.06;
                    let cone_mat = Mat4::from_cols(
                        (right * cone_rad).extend(0.0),
                        (up * cone_rad).extend(0.0),
                        (fwd * cone_len).extend(0.0),
                        l.position.extend(1.0),
                    );
                    let (bmin, bmax) = transform_aabb(
                        Vec3::new(-1.0, -1.0, 0.0),
                        Vec3::new(1.0, 1.0, 1.0),
                        cone_mat,
                        0.15,
                    );
                    let c = l.position + fwd * (cone_len * 0.5);
                    let r = (cone_len * 0.5).hypot(cone_rad);
                    (bmin, bmax, c, r)
                } else {
                    let r = l.effective_range * 1.07;
                    (
                        l.position - Vec3::splat(r),
                        l.position + Vec3::splat(r),
                        l.position,
                        r,
                    )
                }
            } else if l.shape == SceneLightShape::Line {
                let sx = l.plane_extents[0].max(0.01);
                let r = l.effective_range * 1.07;
                let hx = 0.5 * sx + r;
                let ax = l.world.x_axis.truncate().normalize_or(Vec3::X);
                let ay_hint = l.world.y_axis.truncate().normalize_or(Vec3::Y);
                let az = ax
                    .cross(ay_hint)
                    .normalize_or(l.world.z_axis.truncate().normalize_or(Vec3::Z));
                let ay = az.cross(ax).normalize_or(ay_hint);
                let rot_t = Mat4::from_cols(
                    ax.extend(0.0),
                    ay.extend(0.0),
                    az.extend(0.0),
                    l.position.extend(1.0),
                );
                let (bmin, bmax) =
                    transform_aabb(Vec3::new(-hx, -r, -r), Vec3::new(hx, r, r), rot_t, 0.05);
                (bmin, bmax, l.position, 0.5 * sx + r)
            } else {
                let r = l.effective_range * 1.07;
                (
                    l.position - Vec3::splat(r),
                    l.position + Vec3::splat(r),
                    l.position,
                    r,
                )
            };

            if !frustum.intersects_sphere(bs_center, bs_radius)
                || !frustum.intersects_aabb(bound_min, bound_max)
            {
                continue;
            }
            if use_hiz
                && camera.pos.distance(bs_center) > bs_radius + 0.5
                && self.hiz.is_aabb_occluded(bound_min, bound_max, camera.pos)
            {
                continue;
            }

            let scissor_radius = if l.shape == SceneLightShape::Line {
                0.5 * l.plane_extents[0].max(0.01) + l.effective_range
            } else {
                l.effective_range
            };
            let pos_v = (view * Vec4::from((l.position, 1.0))).truncate();
            let Some(scissor) = compute_light_scissor(
                pos_v,
                scissor_radius,
                proj,
                camera.near,
                w.max(1.0) as u32,
                h.max(1.0) as u32,
            ) else {
                continue;
            };

            // Determine native 3D light volume vs boundary quad fallback
            let (vol_mesh, depth_mode, vol_world) = match l.shape {
                SceneLightShape::Point => {
                    let r = l.effective_range * 1.07;
                    let cam_dist = camera.pos.distance(l.position);
                    let vw = Mat4::from_translation(l.position) * Mat4::from_scale(Vec3::splat(r));
                    if cam_dist > r + cam_margin {
                        (VolMeshKind::Sphere, DepthSideMode::Front, vw)
                    } else if cam_dist + r < camera.far * 0.92 && cam_dist < r - cam_margin {
                        (VolMeshKind::Sphere, DepthSideMode::Back, vw)
                    } else {
                        (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                    }
                }
                SceneLightShape::Line => {
                    let sx = l.plane_extents[0].max(0.01);
                    let r = l.effective_range * 1.07;
                    let hx = 0.5 * sx + r;
                    let ax = l.world.x_axis.truncate().normalize_or(Vec3::X);
                    let ay_hint = l.world.y_axis.truncate().normalize_or(Vec3::Y);
                    let az = ax
                        .cross(ay_hint)
                        .normalize_or(l.world.z_axis.truncate().normalize_or(Vec3::Z));
                    let ay = az.cross(ax).normalize_or(ay_hint);
                    let cam_rel = camera.pos - l.position;
                    let lx = cam_rel.dot(ax).abs();
                    let ly = cam_rel.dot(ay).abs();
                    let lz = cam_rel.dot(az).abs();
                    let box_vw = Mat4::from_cols(
                        (ax * (2.0 * hx)).extend(0.0),
                        (ay * (2.0 * r)).extend(0.0),
                        (az * (2.0 * r)).extend(0.0),
                        l.position.extend(1.0),
                    );
                    if lx > hx + cam_margin || ly > r + cam_margin || lz > r + cam_margin {
                        (VolMeshKind::Box, DepthSideMode::Front, box_vw)
                    } else if lx < hx - cam_margin
                        && ly < r - cam_margin
                        && lz < r - cam_margin
                        && cam_rel.length() + (0.5 * sx + r) < camera.far * 0.92
                    {
                        (VolMeshKind::Box, DepthSideMode::Back, box_vw)
                    } else {
                        (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                    }
                }
                SceneLightShape::Spot => {
                    let outer_deg = (l.spot_angle_deg.clamp(1.0, 178.0)
                        + l.spot_cone_falloff_deg.max(0.5))
                    .clamp(1.5, 179.0);
                    let half_outer = (outer_deg * 0.5).to_radians();
                    if half_outer < 72.0f32.to_radians() {
                        let fwd = l.direction.normalize_or(Vec3::NEG_Y);
                        let ref_up = if fwd.abs_diff_eq(Vec3::Y, 1e-3)
                            || fwd.abs_diff_eq(Vec3::NEG_Y, 1e-3)
                        {
                            Vec3::Z
                        } else {
                            Vec3::Y
                        };
                        let right = fwd.cross(ref_up).normalize();
                        let up = right.cross(fwd);
                        let cone_len = l.effective_range * 1.04;
                        let cone_rad = cone_len * half_outer.tan() * 1.06;
                        let vw = Mat4::from_cols(
                            (right * cone_rad).extend(0.0),
                            (up * cone_rad).extend(0.0),
                            (fwd * cone_len).extend(0.0),
                            l.position.extend(1.0),
                        );

                        let cam_rel = camera.pos - l.position;
                        let z = cam_rel.dot(fwd);
                        let perp = (cam_rel - fwd * z).length();
                        let (sin_o, cos_o) = half_outer.sin_cos();
                        let signed_side_out = perp * cos_o - z * sin_o;
                        let strictly_outside = z < -cam_margin
                            || z > cone_len + cam_margin
                            || (signed_side_out > cam_margin && cam_rel.length() > cam_margin);
                        let strictly_inside = z > cam_margin
                            && z < cone_len - cam_margin
                            && (-signed_side_out > cam_margin)
                            && (cam_rel.length() + cone_len < camera.far * 0.92);

                        if strictly_outside {
                            (VolMeshKind::Cone, DepthSideMode::Front, vw)
                        } else if strictly_inside {
                            (VolMeshKind::Cone, DepthSideMode::Back, vw)
                        } else {
                            (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                        }
                    } else {
                        let r = l.effective_range * 1.07;
                        let cam_dist = camera.pos.distance(l.position);
                        let vw =
                            Mat4::from_translation(l.position) * Mat4::from_scale(Vec3::splat(r));
                        if cam_dist > r + cam_margin {
                            (VolMeshKind::Sphere, DepthSideMode::Front, vw)
                        } else if cam_dist + r < camera.far * 0.92 && cam_dist < r - cam_margin {
                            (VolMeshKind::Sphere, DepthSideMode::Back, vw)
                        } else {
                            (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                        }
                    }
                }
                // Keep window Flat lights on full-screen quad + scissor so skewed window sunbeams never clip.
                SceneLightShape::Flat => (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY),
            };

            let falloff_idx = l.falloff_type as usize;
            let shadow_entry = if options.enable_omni_shadows {
                self.omni_shadows.get_for_light(light_idx)
            } else {
                None
            };
            let is_volume = vol_mesh != VolMeshKind::Quad;
            let vol_wvp = if is_volume {
                vp_mat * vol_world
            } else {
                Mat4::IDENTITY
            };
            let lp_bytes = pack_local_light_param_with_slot(
                l,
                eval_env,
                view,
                inv_view,
                vol_wvp,
                l_scale,
                shadow_entry.map_or(0.0, |e| e.fade),
                shadow_entry.and_then(|e| e.tier0_slot),
            );
            update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_bytes)?;

            let gobo_srv = self.light_gobo_srvs.get(light_idx).and_then(|g| g.clone());

            let (vs, ps, layout, use_shadow_cbs, use_noao, t9, t10, s8, s9) =
                if let Some(entry) = shadow_entry {
                    let omni_bytes = pack_omni_shadow_param(entry, inv_view);
                    update_dynamic_buffer(&self.ctx, &self.cb_omni_shadow, &omni_bytes)?;
                    let noao = !l.ssao_omnishadows;
                    match entry.kind {
                        BakedShadowKind::Omni => {
                            if l.shape == SceneLightShape::Line {
                                (
                                    if is_volume {
                                        &self.native.line_vol_vs
                                    } else {
                                        &self.native.point_vs
                                    },
                                    if noao {
                                        &self.native.line_shadow_noao_ps[falloff_idx]
                                    } else {
                                        &self.native.line_shadow_ps[falloff_idx]
                                    },
                                    if is_volume {
                                        &self.native.line_vol_layout
                                    } else {
                                        &self.native.point_layout
                                    },
                                    true,
                                    noao,
                                    Some(entry.srv.clone()),
                                    Some(self.omni_shadows.index_cube_srv.clone()),
                                    &self.shadow_cmp_sampler,
                                    &self.point_clamp,
                                )
                            } else {
                                (
                                    if is_volume {
                                        &self.native.point_vol_vs
                                    } else {
                                        &self.native.point_vs
                                    },
                                    if noao {
                                        &self.native.point_shadow_noao_ps[falloff_idx]
                                    } else {
                                        &self.native.point_shadow_ps[falloff_idx]
                                    },
                                    if is_volume {
                                        &self.native.point_vol_layout
                                    } else {
                                        &self.native.point_layout
                                    },
                                    true,
                                    noao,
                                    Some(entry.srv.clone()),
                                    Some(self.omni_shadows.index_cube_srv.clone()),
                                    &self.shadow_cmp_sampler,
                                    &self.point_clamp,
                                )
                            }
                        }
                        BakedShadowKind::Spot => (
                            if is_volume {
                                &self.native.spot_vol_vs
                            } else {
                                &self.native.spot_vs
                            },
                            if noao {
                                if l.spot_cone_falloff_deg > 1.0 {
                                    &self.native.spot_shadow_noao_ps[falloff_idx]
                                } else {
                                    &self.native.spot_hard_shadow_noao_ps[falloff_idx]
                                }
                            } else if l.spot_cone_falloff_deg > 1.0 {
                                &self.native.spot_shadow_ps[falloff_idx]
                            } else {
                                &self.native.spot_hard_shadow_ps[falloff_idx]
                            },
                            if is_volume {
                                &self.native.spot_vol_layout
                            } else {
                                &self.native.spot_layout
                            },
                            true,
                            noao,
                            Some(entry.srv.clone()),
                            None,
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                        BakedShadowKind::Plane => {
                            if let Some(gobo) = gobo_srv {
                                (
                                    &self.native.plane_vs,
                                    if noao {
                                        &self.native.plane_shadow_gobo_noao_ps[falloff_idx]
                                    } else {
                                        &self.native.plane_shadow_gobo_ps[falloff_idx]
                                    },
                                    &self.native.plane_layout,
                                    true,
                                    noao,
                                    Some(entry.srv.clone()),
                                    Some(gobo),
                                    &self.shadow_cmp_sampler,
                                    &self.linear_clamp,
                                )
                            } else {
                                (
                                    &self.native.plane_vs,
                                    if noao {
                                        &self.native.plane_shadow_noao_ps[falloff_idx]
                                    } else {
                                        &self.native.plane_shadow_ps[falloff_idx]
                                    },
                                    &self.native.plane_layout,
                                    true,
                                    noao,
                                    Some(entry.srv.clone()),
                                    None,
                                    &self.shadow_cmp_sampler,
                                    &self.point_clamp,
                                )
                            }
                        }
                    }
                } else {
                    match l.shape {
                        SceneLightShape::Spot => (
                            if is_volume {
                                &self.native.spot_vol_vs
                            } else {
                                &self.native.spot_vs
                            },
                            if l.spot_cone_falloff_deg > 1.0 {
                                &self.native.spot_ps[falloff_idx]
                            } else {
                                &self.native.spot_hard_ps[falloff_idx]
                            },
                            if is_volume {
                                &self.native.spot_vol_layout
                            } else {
                                &self.native.spot_layout
                            },
                            false,
                            false,
                            None,
                            None,
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                        SceneLightShape::Flat => {
                            if let Some(gobo) = gobo_srv {
                                (
                                    &self.native.plane_vs,
                                    &self.native.plane_gobo_ps[falloff_idx],
                                    &self.native.plane_layout,
                                    false,
                                    false,
                                    Some(gobo),
                                    None,
                                    &self.linear_clamp,
                                    &self.point_clamp,
                                )
                            } else {
                                (
                                    &self.native.plane_vs,
                                    &self.native.plane_ps[falloff_idx],
                                    &self.native.plane_layout,
                                    false,
                                    false,
                                    None,
                                    None,
                                    &self.shadow_cmp_sampler,
                                    &self.point_clamp,
                                )
                            }
                        }
                        SceneLightShape::Point => (
                            if is_volume {
                                &self.native.point_vol_vs
                            } else {
                                &self.native.point_vs
                            },
                            &self.native.point_ps[falloff_idx],
                            if is_volume {
                                &self.native.point_vol_layout
                            } else {
                                &self.native.point_layout
                            },
                            false,
                            false,
                            None,
                            None,
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                        SceneLightShape::Line => (
                            if is_volume {
                                &self.native.line_vol_vs
                            } else {
                                &self.native.point_vs
                            },
                            &self.native.line_ps[falloff_idx],
                            if is_volume {
                                &self.native.line_vol_layout
                            } else {
                                &self.native.point_layout
                            },
                            false,
                            false,
                            None,
                            None,
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                    }
                };

            unsafe {
                self.ctx.RSSetScissorRects(Some(&[scissor]));
                if cur_depth_mode != Some(depth_mode) {
                    let (rs, ds) = match depth_mode {
                        DepthSideMode::Front => {
                            (&self.rs_cull_back_scissor, &self.ds_local_light_front)
                        }
                        DepthSideMode::Back => {
                            (&self.rs_cull_front_scissor, &self.ds_local_light_back)
                        }
                        DepthSideMode::Quad => (&self.rs_cull_back_scissor, &self.ds_local_light),
                    };
                    self.ctx.RSSetState(rs);
                    self.ctx.OMSetDepthStencilState(ds, 0);
                    cur_depth_mode = Some(depth_mode);
                }
                if cur_mesh != Some(vol_mesh) {
                    let (vb, ib) = match vol_mesh {
                        VolMeshKind::Quad => (&self.native.quad_vb, &self.native.quad_ib),
                        VolMeshKind::Sphere => (&self.native.sphere_vb, &self.native.sphere_ib),
                        VolMeshKind::Cone => (&self.native.cone_vb, &self.native.cone_ib),
                        VolMeshKind::Box => (&self.native.box_vb, &self.native.box_ib),
                    };
                    let vb_stride = 12u32;
                    let vb_off = 0u32;
                    self.ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(vb.clone())),
                        Some(&vb_stride),
                        Some(&vb_off),
                    );
                    self.ctx.IASetIndexBuffer(ib, DXGI_FORMAT_R16_UINT, 0);
                    cur_mesh = Some(vol_mesh);
                }
                let layout_ptr = layout.as_raw() as usize;
                if cur_layout_ptr != layout_ptr {
                    self.ctx.IASetInputLayout(layout);
                    cur_layout_ptr = layout_ptr;
                }
                let vs_ptr = vs.as_raw() as usize;
                if cur_vs_ptr != vs_ptr {
                    self.ctx.VSSetShader(vs, None);
                    cur_vs_ptr = vs_ptr;
                }
                let ps_ptr = ps.as_raw() as usize;
                if cur_ps_ptr != ps_ptr {
                    self.ctx.PSSetShader(ps, None);
                    cur_ps_ptr = ps_ptr;
                }
                if cur_vs_cb_vol != Some(is_volume) {
                    let vs_cb = if is_volume {
                        self.cb_dir_light.clone()
                    } else {
                        self.cb_common.clone()
                    };
                    self.ctx.VSSetConstantBuffers(0, Some(&[Some(vs_cb)]));
                    cur_vs_cb_vol = Some(is_volume);
                }
                if cur_srv_layout_noao != Some(use_noao) {
                    if use_noao {
                        self.ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(bank.depth_copy_srv.clone()),
                                Some(self.spm_srv.clone()),
                                Some(bank.gbuf_0.clone()),
                                Some(bank.gbuf_1.clone()),
                                Some(bank.gbuf_2.clone()),
                                Some(bank.gbuf_4.clone()),
                                Some(self.attenuation_lut_srv.clone()),
                            ]),
                        );
                        self.ctx.PSSetSamplers(
                            0,
                            Some(&[
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.linear_clamp.clone()),
                            ]),
                        );
                    } else {
                        self.ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(bank.depth_copy_srv.clone()),
                                Some(bank.occlusion_srv.clone()),
                                Some(self.spm_srv.clone()),
                                Some(bank.gbuf_0.clone()),
                                Some(bank.gbuf_1.clone()),
                                Some(bank.gbuf_2.clone()),
                                Some(bank.gbuf_3.clone()),
                                Some(bank.gbuf_4.clone()),
                                Some(self.attenuation_lut_srv.clone()),
                            ]),
                        );
                        self.ctx.PSSetSamplers(
                            0,
                            Some(&[
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.point_clamp.clone()),
                                Some(self.linear_clamp.clone()),
                            ]),
                        );
                    }
                    cur_srv_layout_noao = Some(use_noao);
                }
                if cur_use_shadow_cbs != Some(use_shadow_cbs) {
                    if use_shadow_cbs {
                        self.ctx.PSSetConstantBuffers(
                            0,
                            Some(&[
                                Some(self.cb_common.clone()),
                                Some(self.cb_camera.clone()),
                                Some(self.cb_dir_light.clone()),
                                Some(bank.light_draw_cb.clone()),
                                Some(self.cb_shadow_bias.clone()),
                                Some(self.cb_omni_shadow.clone()),
                            ]),
                        );
                    } else {
                        self.ctx.PSSetConstantBuffers(
                            0,
                            Some(&[
                                Some(self.cb_common.clone()),
                                Some(self.cb_camera.clone()),
                                Some(self.cb_dir_light.clone()),
                                Some(bank.light_draw_cb.clone()),
                            ]),
                        );
                    }
                    cur_use_shadow_cbs = Some(use_shadow_cbs);
                }
                if use_noao {
                    self.ctx
                        .PSSetSamplers(6, Some(&[Some(s8.clone()), Some(s9.clone())]));
                    self.ctx
                        .PSSetShaderResources(7, Some(&[t9, t10, None, None]));
                } else {
                    self.ctx
                        .PSSetSamplers(8, Some(&[Some(s8.clone()), Some(s9.clone())]));
                    self.ctx.PSSetShaderResources(9, Some(&[t9, t10]));
                }
                let idx_count = match vol_mesh {
                    VolMeshKind::Quad => 6,
                    VolMeshKind::Sphere => self.native.sphere_index_count,
                    VolMeshKind::Cone => self.native.cone_index_count,
                    VolMeshKind::Box => self.native.box_index_count,
                };
                self.ctx.DrawIndexed(idx_count, 0, 0);
            }
        }
        unsafe {
            self.ctx.RSSetState(&self.rs_cull_back);
        }
        Ok(())
    }
}
