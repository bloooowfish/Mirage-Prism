use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{ID3D11DeviceContext, ID3D11ShaderResourceView};

use super::params::MotionBlurPassFrame;
use super::{CinematicPasses, fullscreen_viewport};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

impl CinematicPasses {
    pub(in crate::posteffect) fn run_motion_blur(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: MotionBlurPassFrame<'_>,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let s = frame.strength.clamp(0.0, 2.0);

        let mut prev_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut prev_rows, 0, frame.cam_vel_mat, 4);
        update_dynamic_buffer(ctx, &self.cb_mb_prev, cast_slice(&prev_rows))?;
        update_dynamic_buffer(ctx, &self.cb_mb_len, cast_slice(&[s * 0.35, 0.0, 0.0, 0.0]))?;
        update_dynamic_buffer(
            ctx,
            &self.cb_mb_strength,
            cast_slice(&[s * 12.0, 0.0, 0.0, 0.0]),
        )?;

        let vp_half = fullscreen_viewport(hw, hh);
        // SAFETY: The fullscreen passes borrow live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[vp_half]));
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(frame.post_vs, None);

            // 1. CameraVelocity.shcd -> mb_vel
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_vel_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_vel, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_prev.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(frame.depth_copy_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 2. CameraSpeed.shcd -> mb_speed
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_speed_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_speed, None);
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.src_srv.clone()),
                    Some(self.targets.mb_vel_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.linear_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3. CameraMotionBlur.shcd -> mb_blur
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.mb_blur_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_mb, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_len.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.mb_speed_srv.clone()),
                    Some(self.targets.mb_vel_srv.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 4. CameraMotionBlurMerge.shcd -> dst_rtv (full-res)
            ctx.RSSetViewports(Some(&[fullscreen_viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(frame.dst_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_cam_mb_merge, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_mb_strength.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(frame.src_srv.clone()),
                    Some(self.targets.mb_blur_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(frame.point_clamp.clone()),
                    Some(frame.linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
