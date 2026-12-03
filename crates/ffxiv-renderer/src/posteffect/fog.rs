use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{ID3D11DeviceContext, ID3D11ShaderResourceView};

use super::targets::{update_fog_lut, viewport};
use super::{FogPassFrame, PostEffectPipeline};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

impl PostEffectPipeline {
    /// Pass 10 `Fog_GU.shcd`: exponential height + distance LUT fog (`!env.fog_enabled` is zero-cost no-op).
    pub(super) fn run_fog_pass_impl(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: FogPassFrame<'_>,
    ) -> Result<()> {
        let FogPassFrame {
            hdr_rtv,
            hdr_copy_srv,
            depth_copy_srv,
            linear_clamp,
            point_clamp,
            rs_cull_none,
            env,
            is_indoor: _,
            ..
        } = frame;
        if !env.fog_enabled {
            return Ok(());
        }
        let fog = &env.fog;
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let max_d = fog
            .fog_fade_distance
            .max(fog.fog_start_distance + 10.0)
            .max(50.0);
        let lut_key = [
            fog.fog_fade_distance.to_bits(),
            fog.fog_start_distance.to_bits(),
            fog.fog_intensity_0.to_bits(),
            fog.fog_blend.to_bits(),
            max_d.to_bits(),
        ];
        if self.last_fog_lut_key != Some(lut_key) {
            update_fog_lut(ctx, &self.color.fog_lut_tex, fog, max_d)?;
            self.last_fog_lut_key = Some(lut_key);
        }
        self.write_fog_constant_buffers(ctx, &frame, max_d)?;

        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            ctx.OMSetDepthStencilState(&self.states.ds_disabled, 0);
            ctx.RSSetState(rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.states.bs_fog_blend, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_fog_gu, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.buffers.cb_fog_drs.clone()),
                    Some(self.buffers.cb_fog_param.clone()),
                    Some(self.buffers.cb_exp_height_fog.clone()),
                    Some(self.buffers.cb_fog_c2w.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(hdr_copy_srv.clone()),
                    Some(self.color.fog_lut_srv.clone()),
                    Some(self.color.dummy_vol_shadow_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn write_fog_constant_buffers(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &FogPassFrame<'_>,
        max_d: f32,
    ) -> Result<()> {
        let fog = &frame.env.fog;
        if !self.fog_drs_written {
            let drs_cb: [[f32; 4]; 2] = [[1.0; 4], [1.0; 4]];
            update_dynamic_buffer(ctx, &self.buffers.cb_fog_drs, cast_slice(&drs_cb))?;
            self.fog_drs_written = true;
        }

        let near = frame.cam_near.max(0.01);
        let far = frame.cam_far.max(near + 1.0);
        let proj_a = 1.0 / far;
        let proj_b = (far - near) / (near * far);
        let hs = self.eye.frame_hdr_scale;
        let fog_param: [[f32; 4]; 8] = [
            [
                fog.fog_color[0] * hs,
                fog.fog_color[1] * hs,
                fog.fog_color[2] * hs,
                0.0,
            ],
            [
                fog.inscatter_color[0] * hs,
                fog.inscatter_color[1] * hs,
                fog.inscatter_color[2] * hs,
                1.0,
            ],
            [
                frame.env.sun_dir.x,
                frame.env.sun_dir.y,
                frame.env.sun_dir.z,
                1.0,
            ],
            [0.0, 0.0, 0.0, 0.5 / 256.0],
            [
                frame.cam_pos.x,
                frame.cam_pos.y,
                frame.cam_pos.z,
                255.0 / (256.0 * max_d),
            ],
            [proj_a, proj_b, 1.0 / max_d, 1e-5],
            [0.0; 4],
            [0.0; 4],
        ];
        update_dynamic_buffer(ctx, &self.buffers.cb_fog_param, cast_slice(&fog_param))?;

        let min_trans = (1.0 - fog.fog_min_opacity).clamp(0.0, 1.0);
        let exp_fog: [[f32; 4]; 3] = [
            [
                fog.start_distance,
                fog.fog_height_falloff,
                fog.fog_density,
                fog.exp_fog_height,
            ],
            [
                min_trans,
                fog.fog_height_falloff_2,
                fog.fog_density_2,
                fog.exp_fog_height + fog.exp_fog_height_2_delta,
            ],
            [
                if fog.is_dawntrail { 1.0 } else { 0.0 },
                fog.inscatter_intensity,
                fog.inscatter_exponent,
                fog.inscatter_start,
            ],
        ];
        update_dynamic_buffer(ctx, &self.buffers.cb_exp_height_fog, cast_slice(&exp_fog))?;

        let c2w = (frame.proj * frame.view).inverse();
        let mut c2w_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut c2w_rows, 0, c2w, 4);
        update_dynamic_buffer(ctx, &self.buffers.cb_fog_c2w, cast_slice(&c2w_rows))
    }
}
