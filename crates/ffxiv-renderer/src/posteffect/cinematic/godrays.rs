use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec4};
use windows::Win32::Graphics::Direct3D11::{ID3D11DeviceContext, ID3D11ShaderResourceView};

use super::params::{GodraysPassFrame, pack_halo_param, pack_radial_blur_param};
use super::{CinematicPasses, dvr_pair, fullscreen_viewport};
use crate::assets::env::EvaluatedEnv;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

fn project_sun_uv(env: &EvaluatedEnv, view: Mat4, proj: Mat4) -> ([f32; 2], f32) {
    let light_pos_view =
        (view * Vec4::new(-env.sun_dir.x, -env.sun_dir.y, -env.sun_dir.z, 0.0)).truncate();
    let clip = proj
        * Vec4::new(
            light_pos_view.x,
            light_pos_view.y,
            light_pos_view.z.min(-0.1),
            1.0,
        );
    let sun_uv = if clip.w.abs() > 1e-4 {
        [
            (0.5 + 0.5 * (clip.x / clip.w)).clamp(0.0, 1.0),
            (0.5 - 0.5 * (clip.y / clip.w)).clamp(0.0, 1.0),
        ]
    } else {
        [0.5, 0.35]
    };
    let facing = (-light_pos_view.normalize_or_zero().z).clamp(0.0, 1.0);
    (sun_uv, facing)
}

impl CinematicPasses {
    pub(in crate::posteffect) fn run_godrays(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: GodraysPassFrame<'_>,
    ) -> Result<()> {
        // Project directional sun/moon key direction into screen UV
        let (sun_uv, facing) = project_sun_uv(frame.env, frame.view, frame.proj);
        self.run_radial_blur_passes(ctx, &frame, sun_uv)?;
        self.run_halo_pass(ctx, &frame, sun_uv, facing)?;
        self.run_godrays_merge(ctx, &frame)?;
        Ok(())
    }

    fn run_radial_blur_passes(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &GodraysPassFrame<'_>,
        sun_uv: [f32; 2],
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let qw = self.targets.q_w as f32;
        let qh = self.targets.q_h as f32;
        let dvr_q = dvr_pair(qw, qh, qw, qh);
        update_dynamic_buffer(ctx, &self.cb_dof_dvr, cast_slice(&dvr_q))?;
        let vp_q = fullscreen_viewport(qw, qh);

        // Pass 1 & 2: iterative RadialBlur.shcd marching samples toward projected light center
        for (pass_idx, (src_srv, dst_rtv)) in [
            (frame.bright_q_srv, &self.targets.godrays_a_rtv),
            (&self.targets.godrays_a_srv, &self.targets.godrays_b_rtv),
        ]
        .into_iter()
        .enumerate()
        {
            let rb = pack_radial_blur_param(
                sun_uv,
                if pass_idx == 0 { 0.80 } else { 0.65 },
                if pass_idx == 0 { 0.16 } else { 0.28 },
            );
            update_dynamic_buffer(ctx, &self.cb_radial_blur, cast_slice(&rb))?;
            // SAFETY: The radial blur pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
            unsafe {
                ctx.RSSetViewports(Some(&[vp_q]));
                ctx.OMSetRenderTargets(Some(&[Some(dst_rtv.clone())]), None);
                ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.VSSetShader(frame.post_vs, None);
                ctx.PSSetShader(&self.ps_radial_blur, None);
                ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.cb_dof_dvr.clone()),
                        Some(self.cb_radial_blur.clone()),
                    ]),
                );
                ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(frame.linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }
        Ok(())
    }

    fn run_halo_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &GodraysPassFrame<'_>,
        sun_uv: [f32; 2],
        facing: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;

        // Pass 3: Halo.shcd around projected sun direction modulated by ViewDepth sky mask
        let halo_rgb = if frame.env.lightshaft_present {
            frame.env.lightshaft_color
        } else {
            frame.env.dir_light_color_sq
        };
        let halo_cb = pack_halo_param(w / h.max(1.0), sun_uv, halo_rgb, 0.28 * facing);
        update_dynamic_buffer(ctx, &self.cb_halo, cast_slice(&halo_cb))?;
        // SAFETY: The halo pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.halo_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_halo, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_dof_dvr.clone()), Some(self.cb_halo.clone())]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(frame.view_depth_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(frame.point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_godrays_merge(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &GodraysPassFrame<'_>,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;

        // Pass 4: GodraysMerge.shcd additively onto hdr_rtv (RGB only, preserving HDR.a)
        update_dynamic_buffer(
            ctx,
            &self.cb_godrays_merge,
            cast_slice(&[0.35f32, 0.14, 0.0, 0.0]),
        )?;
        // SAFETY: The godrays merge pass borrows live same-device views, buffers, and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[fullscreen_viewport(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(frame.hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_add_rgb, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.PSSetShader(&self.ps_godrays_merge, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(frame.cb_common_tex.clone()),
                    Some(self.cb_godrays_merge.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.godrays_b_srv.clone()),
                    Some(self.targets.halo_srv.clone()),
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
            ctx.OMSetBlendState(frame.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
