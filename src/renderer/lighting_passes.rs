use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_VIEWPORT, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::Renderer;
use super::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use super::params::{
    compute_light_scissor, compute_shadow_matrices, pack_directional_light_param,
    pack_directional_shadow_param, pack_local_light_param,
};
use super::types::{RenderOptions, SHADOW_MAP_SIZE};
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::{Camera, pack_common_parameter};
use crate::renderer::omni_shadow::{BakedShadowKind, pack_omni_shadow_param};
use crate::scene::SceneLightShape;

impl Renderer {
    #[allow(clippy::too_many_arguments)]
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
        if options.enable_shadows {
            let (shadow_view, shadow_proj) = compute_shadow_matrices(
                camera,
                key_dir,
                self.bounds_min,
                self.bounds_max,
                self.territory_id,
            );
            let shadow_proj_t = shadow_proj.transpose();
            update_dynamic_buffer(
                &self.ctx,
                &self.cb_shadow_proj,
                cast_slice(&shadow_proj_t.to_cols_array()),
            )?;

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

            for batch in &self.batches {
                if batch.mesh_index_count == 0 || batch.is_transparent {
                    continue;
                }
                let active_indices: Vec<usize> = batch
                    .instances
                    .iter()
                    .enumerate()
                    .filter(|(_, inst)| options.show_furniture || !inst.is_furniture)
                    .map(|(i, _)| i)
                    .collect();
                if active_indices.is_empty() {
                    continue;
                }
                let rs = if batch.two_sided {
                    &self.rs_shadow_none
                } else {
                    &self.rs_shadow_back
                };
                unsafe {
                    self.ctx.RSSetState(rs);
                    self.ctx.IASetInputLayout(&batch.shadow_layout);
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

                for chunk in active_indices.chunks(33) {
                    self.instance_scratch.fill(0.0);
                    for (ci, &inst_idx) in chunk.iter().enumerate() {
                        let inst = &batch.instances[inst_idx];
                        let mv_t = (shadow_view * inst.world).transpose();
                        let off = ci * 24;
                        self.instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                        self.instance_scratch[off + 4..off + 8]
                            .copy_from_slice(&mv_t.y_axis.to_array());
                        self.instance_scratch[off + 8..off + 12]
                            .copy_from_slice(&mv_t.z_axis.to_array());
                    }
                    update_dynamic_buffer(
                        &self.ctx,
                        &self.cb_instancing,
                        cast_slice(&self.instance_scratch),
                    )?;
                    unsafe {
                        self.ctx.DrawIndexedInstanced(
                            batch.mesh_index_count,
                            chunk.len() as u32,
                            batch.mesh_start_index,
                            0,
                            0,
                        );
                    }
                }
            }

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
                eval_env.key_light_rgb[0] * eval_env.key_light_intensity * level_scale,
                eval_env.key_light_rgb[1] * eval_env.key_light_intensity * level_scale,
                eval_env.key_light_rgb[2] * eval_env.key_light_intensity * level_scale,
            ]
        };
        let key_spec = [
            key_diff[0] * 0.70,
            key_diff[1] * 0.70,
            key_diff[2] * 0.70,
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
        }

        // 5b. Secondary soft bounce fill light
        unbind_ps_srvs(&self.ctx);
        let fill_dir = Vec3::new(-0.45, -0.50, -0.55).normalize();
        let fill_dir_view = (view * Vec4::from((fill_dir, 0.0)))
            .truncate()
            .normalize_or_zero();
        let lp_fill = pack_directional_light_param(
            fill_dir_view,
            [0.14 * level_scale, 0.16 * level_scale, 0.21 * level_scale],
            [0.05 * level_scale, 0.06 * level_scale, 0.08 * level_scale],
        );
        update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_fill)?;
        unsafe {
            self.ctx
                .OMSetBlendState(&self.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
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
            self.ctx.DrawIndexed(6, 0, 0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_local_lights(
        &mut self,
        camera: &Camera,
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
        if !options.enable_point_lights || self.scene_lights.is_empty() {
            return Ok(());
        }
        unbind_ps_srvs(&self.ctx);
        let light_rtvs = [
            Some(self.targets.light_diff_rtv.clone()),
            Some(self.targets.light_spec_rtv.clone()),
        ];
        unsafe {
            self.ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.targets.depth_dsv));
            self.ctx
                .OMSetBlendState(&self.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.ctx.OMSetDepthStencilState(&self.ds_local_light, 0);
            self.ctx.RSSetState(&self.rs_cull_back_scissor);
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
            self.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.depth_copy_srv.clone()),
                    Some(active_occlusion_srv.clone()),
                    Some(self.spm_srv.clone()),
                    Some(self.targets.gbuf_srv[0].clone()),
                    Some(self.targets.gbuf_srv[1].clone()),
                    Some(self.targets.gbuf_srv[2].clone()),
                    Some(self.targets.gbuf_srv[3].clone()),
                    Some(self.targets.gbuf_srv[4].clone()),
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

        for (light_idx, l) in self.scene_lights.iter().enumerate() {
            if l.from_furniture && !options.show_furniture {
                continue;
            }
            let is_window_flat = l.shape == SceneLightShape::Flat && l.follows_directional_light;
            let base_scale = if is_window_flat || l.from_furniture {
                1.0
            } else if l.is_chandelier {
                level_scale
            } else {
                level_scale.clamp(0.01, 1.0)
            };
            let daylight_scale = if is_window_flat {
                0.08 + 0.92 * eval_env.daylight_factor
            } else {
                1.0
            };
            let amp = self.light_flicker_amp.get(light_idx).copied().unwrap_or(0.0);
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
            let l_scale = base_scale * daylight_scale * flicker;
            if l_scale <= 0.001 {
                continue;
            }
            let pos_v = (view * Vec4::from((l.position, 1.0))).truncate();
            let Some(scissor) = compute_light_scissor(
                pos_v,
                l.effective_range,
                proj,
                camera.near,
                self.targets.width,
                self.targets.height,
            ) else {
                continue;
            };

            let lp_bytes = pack_local_light_param(l, eval_env, view, inv_view, l_scale, 0.08);
            update_dynamic_buffer(&self.ctx, &self.cb_dir_light, &lp_bytes)?;

            let falloff_idx = l.falloff_type as usize;
            let shadow_entry = if options.enable_omni_shadows {
                self.omni_shadows.get_for_light(light_idx)
            } else {
                None
            };
            let gobo_srv = self.light_gobo_srvs.get(light_idx).and_then(|g| g.clone());

            let (vs, ps, layout, use_shadow_cbs, t9, t10, s8, s9) =
                if let Some(entry) = shadow_entry {
                    let omni_bytes = pack_omni_shadow_param(entry, inv_view);
                    update_dynamic_buffer(&self.ctx, &self.cb_omni_shadow, &omni_bytes)?;
                    match entry.kind {
                        BakedShadowKind::Omni => (
                            &self.native.point_vs,
                            &self.native.point_shadow_ps[falloff_idx],
                            &self.native.point_layout,
                            true,
                            Some(entry.srv.clone()),
                            Some(self.omni_shadows.index_cube_srv.clone()),
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                        BakedShadowKind::Spot => (
                            &self.native.spot_vs,
                            &self.native.spot_shadow_ps[falloff_idx],
                            &self.native.spot_layout,
                            true,
                            Some(entry.srv.clone()),
                            None,
                            &self.shadow_cmp_sampler,
                            &self.point_clamp,
                        ),
                        BakedShadowKind::Plane => {
                            if let Some(gobo) = gobo_srv {
                                (
                                    &self.native.plane_vs,
                                    &self.native.plane_shadow_gobo_ps[falloff_idx],
                                    &self.native.plane_layout,
                                    true,
                                    Some(entry.srv.clone()),
                                    Some(gobo),
                                    &self.shadow_cmp_sampler,
                                    &self.linear_clamp,
                                )
                            } else {
                                (
                                    &self.native.plane_vs,
                                    &self.native.plane_shadow_ps[falloff_idx],
                                    &self.native.plane_layout,
                                    true,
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
                            &self.native.spot_vs,
                            &self.native.spot_ps[falloff_idx],
                            &self.native.spot_layout,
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
                                    None,
                                    None,
                                    &self.shadow_cmp_sampler,
                                    &self.point_clamp,
                                )
                            }
                        }
                        SceneLightShape::Point | SceneLightShape::Line => (
                            &self.native.point_vs,
                            &self.native.point_ps[falloff_idx],
                            &self.native.point_layout,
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
                self.ctx.IASetInputLayout(layout);
                self.ctx.VSSetShader(vs, None);
                self.ctx.PSSetShader(ps, None);
                self.ctx
                    .PSSetSamplers(8, Some(&[Some(s8.clone()), Some(s9.clone())]));
                if use_shadow_cbs {
                    self.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.cb_common.clone()),
                            Some(self.cb_camera.clone()),
                            Some(self.cb_dir_light.clone()),
                            Some(self.cb_dir_draw_zero.clone()),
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
                            Some(self.cb_dir_draw_zero.clone()),
                        ]),
                    );
                }
                self.ctx.PSSetShaderResources(9, Some(&[t9, t10]));
                self.ctx.DrawIndexed(6, 0, 0);
            }
        }
        unsafe {
            self.ctx.RSSetState(&self.rs_cull_back);
        }
        Ok(())
    }
}
