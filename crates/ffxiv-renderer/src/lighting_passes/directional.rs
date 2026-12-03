use anyhow::Result;
use glam::{Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use crate::renderer::Renderer;
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::{pack_directional_light_param, pack_fake_specular_param};

impl Renderer {
    pub(crate) fn render_directional_shadow_and_lighting(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        unbind_ps_srvs(&self.gpu.ctx);
        let key_dir = frame.eval_env.sun_dir;
        if frame.options.atmosphere.is_indoor {
            return self.render_indoor_directional_pass(frame);
        }
        if frame.options.shadow.enabled {
            self.render_directional_shadow_mask(frame, key_dir)?;
        } else {
            // SAFETY: With shadows disabled the frame retains the mask RTV being cleared to four white
            // components.
            unsafe {
                self.gpu.ctx.ClearRenderTargetView(
                    &self.gpu.targets.shadow_mask_rtv,
                    &[1.0, 1.0, 1.0, 1.0],
                );
            }
        }
        self.render_key_directional_light_pass(frame, key_dir, active_occlusion_srv)
    }

    fn render_indoor_directional_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        // SAFETY: The indoor clears target the frame's distinct shadow mask, diffuse light and
        // specular light RTVs with four-component clear colors.
        unsafe {
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
        }
        if frame.eval_env.fake_specular_count > 0 {
            self.render_indoor_fake_specular_pass(frame)?;
        }
        Ok(())
    }

    fn render_indoor_fake_specular_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let lp_dummy = pack_directional_light_param(Vec3::Y, [0.0; 3], [0.0; 3]);
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_dummy)?;
        let fs_bytes = pack_fake_specular_param(
            &frame.eval_env.fake_specular_dirs_world,
            &frame.eval_env.fake_specular_colors,
            frame.view,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_fake_specular, &fs_bytes)?;
        let ps = &self.native.dir.fake_spec_ps[(frame.eval_env.fake_specular_count - 1).min(2)];
        let light_rtvs = [
            Some(self.gpu.targets.light_diff_rtv.clone()),
            Some(self.gpu.targets.light_spec_rtv.clone()),
        ];
        // SAFETY: The indoor fake-specular quad has a single 12-byte stream and a six-index u16
        // buffer. Its color targets share the frame DSV extent.
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.gpu.targets.depth_dsv));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_dir_light, 1);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
            self.gpu.ctx.IASetInputLayout(&self.native.dir.layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.meshes.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.gpu
                .ctx
                .IASetIndexBuffer(&self.native.meshes.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.native.dir.vs, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
            self.gpu.ctx.PSSetShader(ps, None);
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                    Some(self.scratch.cb_dir_light.clone()),
                    Some(self.states.cb_dir_draw_zero.clone()),
                    Some(self.scratch.cb_fake_specular.clone()),
                ]),
            );
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.gpu.targets.depth_copy_srv.clone()),
                    Some(self.states.spm_srv.clone()),
                    Some(self.gpu.targets.gbuf_srv[0].clone()),
                    Some(self.gpu.targets.gbuf_srv[1].clone()),
                    Some(self.gpu.targets.gbuf_srv[2].clone()),
                ]),
            );
            self.gpu.ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                ]),
            );
            self.gpu.ctx.DrawIndexed(6, 0, 0);
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }

    fn bind_directional_quad_targets(&self) {
        let light_rtvs = [
            Some(self.gpu.targets.light_diff_rtv.clone()),
            Some(self.gpu.targets.light_spec_rtv.clone()),
        ];
        // SAFETY: The two directional-light outputs and frame DSV have the same sample dimensions. One
        // retained quad VB has one stride/offset and six u16 indices.
        unsafe {
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.gpu.targets.depth_dsv));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_dir_light, 1);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(&self.native.dir.layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.meshes.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.gpu
                .ctx
                .IASetIndexBuffer(&self.native.meshes.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.gpu.ctx.VSSetShader(&self.native.dir.vs, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
        }
    }

    fn bind_key_light_ps_bindings(
        &self,
        active_occlusion_srv: &ID3D11ShaderResourceView,
        enable_shadows: bool,
    ) {
        // SAFETY: The key-light shader reads frame depth/G-buffer SRVs distinct from the bound light
        // outputs and uses matching constant buffers and samplers.
        unsafe {
            if enable_shadows {
                self.gpu
                    .ctx
                    .PSSetShader(&self.native.dir.shadow_masked_ps, None);
                self.gpu.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.scratch.cb_common.clone()),
                        Some(self.scratch.cb_camera.clone()),
                        Some(self.scratch.cb_dir_light.clone()),
                        Some(self.states.cb_dir_draw_zero.clone()),
                        Some(self.states.cb_cloud_zero.clone()),
                        Some(self.scratch.cb_dir_shadow.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.gpu.targets.depth_copy_srv.clone()),
                        Some(self.states.sss_zero_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(self.gpu.targets.gbuf_srv[0].clone()),
                        Some(self.gpu.targets.gbuf_srv[1].clone()),
                        Some(self.gpu.targets.gbuf_srv[2].clone()),
                        Some(self.gpu.targets.gbuf_srv[4].clone()),
                        Some(self.states.white_1x1_srv.clone()),
                        Some(self.gpu.targets.shadow_mask_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            } else {
                self.gpu.ctx.PSSetShader(&self.native.dir.ps, None);
                self.gpu.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.scratch.cb_common.clone()),
                        Some(self.scratch.cb_camera.clone()),
                        Some(self.scratch.cb_dir_light.clone()),
                        Some(self.states.cb_dir_draw_zero.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.gpu.targets.depth_copy_srv.clone()),
                        Some(active_occlusion_srv.clone()),
                        Some(self.states.sss_zero_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(self.gpu.targets.gbuf_srv[0].clone()),
                        Some(self.gpu.targets.gbuf_srv[1].clone()),
                        Some(self.gpu.targets.gbuf_srv[2].clone()),
                        Some(self.gpu.targets.gbuf_srv[4].clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                    ]),
                );
            }
        }
    }

    fn render_key_directional_light_pass(
        &mut self,
        frame: &FrameInputs<'_>,
        key_dir: Vec3,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let FrameInputs {
            view,
            eval_env,
            level_scale,
            options,
            ..
        } = *frame;

        // 5. DIRECTIONAL LIGHTING PASSES (directionallighting.shpk)
        self.bind_directional_quad_targets();

        let key_diff = if self.scene_gpu.territory_id == 0 {
            [0.95 * level_scale, 0.90 * level_scale, 0.82 * level_scale]
        } else {
            [
                eval_env.dir_light_color_sq[0] * level_scale,
                eval_env.dir_light_color_sq[1] * level_scale,
                eval_env.dir_light_color_sq[2] * level_scale,
            ]
        };
        let dir_spec_gain = if self.scene_gpu.territory_id == 0 {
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
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_key)?;
        // SAFETY: The key-light shader reads frame depth/G-buffer SRVs distinct from the bound light
        // outputs and draws exactly the six bound quad indices.
        unsafe {
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        self.bind_key_light_ps_bindings(active_occlusion_srv, options.shadow.enabled);
        // SAFETY: The quad VB/IB and directional light targets remain bound through the draw and unbind.
        unsafe {
            self.gpu.ctx.DrawIndexed(6, 0, 0);
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }
}
