use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_FLAG_DO_NOT_WAIT, ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};

use super::color_lut::step_hdr_scale_ema;
use super::targets::viewport;
use super::{PostEffectPipeline, PreTonemapFrame, luminance_readback, metering};
use crate::assets::env::EvaluatedEnv;
use crate::renderer::d3d_helpers::update_dynamic_buffer;

pub(super) struct EyeAdaptationState {
    pub(super) adapt_readback_pending: [bool; 3],
    pub(super) adapt_readback_write_idx: usize,
    pub(super) hdr_lum_ema: f32,
    pub(super) hdr_lum_ema_valid: bool,
    pub(super) frame_hdr_scale: f32,
    pub(super) frame_max_lum: f32,
    pub(super) adapt_idx: usize,
    pub(super) adapt_valid: bool,
    pub(super) last_exposure_lum: f32,
}

impl Default for EyeAdaptationState {
    fn default() -> Self {
        Self {
            adapt_readback_pending: [false; 3],
            adapt_readback_write_idx: 0,
            hdr_lum_ema: 1.0,
            hdr_lum_ema_valid: false,
            frame_hdr_scale: 1.0,
            frame_max_lum: 4.0,
            adapt_idx: 0,
            adapt_valid: false,
            last_exposure_lum: -1.0,
        }
    }
}

impl EyeAdaptationState {
    /// Consumes oldest non-blocking 1x1 staging luminance readback to compute the 1-frame-delayed
    /// retail `hdrScale` EMA (`avgLumEma = 0.9*prev + 0.1*curLum`, `hdrScale = clamp(sqrt(ema)*0.7, 0.1, 2.0)`).
    /// When `enable_auto_exposure == false`, returns `(hdrScale = 1.0, max_lum = 4.0)` with zero GPU work.
    pub(super) fn begin_frame_hdr_scale(
        &mut self,
        ctx: &ID3D11DeviceContext,
        readback_ring: &[ID3D11Texture2D; 3],
        enable_auto_exposure: bool,
        blocking_readback: bool,
    ) -> f32 {
        if !enable_auto_exposure {
            self.hdr_lum_ema_valid = false;
            self.adapt_readback_pending = [false; 3];
            self.frame_hdr_scale = 1.0;
            self.frame_max_lum = 4.0;
            return 1.0;
        }
        let map_flags = if blocking_readback {
            0
        } else {
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32
        };
        for step in 0..3 {
            let idx = (self.adapt_readback_write_idx + step) % 3;
            if !self.adapt_readback_pending[idx] {
                continue;
            }
            if let Ok(adapted_lum) = luminance_readback::read(ctx, &readback_ring[idx], map_flags) {
                self.adapt_readback_pending[idx] = false;
                if adapted_lum.is_finite() {
                    let prev = self.hdr_lum_ema_valid.then_some(self.hdr_lum_ema);
                    let (ema, hs, ml) = step_hdr_scale_ema(prev, adapted_lum);
                    self.hdr_lum_ema = ema;
                    self.hdr_lum_ema_valid = true;
                    self.frame_hdr_scale = hs;
                    self.frame_max_lum = ml;
                }
            }
        }
        self.frame_hdr_scale
    }
}

impl PostEffectPipeline {
    pub(super) fn run_eye_adaptation(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &PreTonemapFrame<'_>,
    ) -> Result<ID3D11ShaderResourceView> {
        if !frame.enable_auto_exposure {
            return Ok(self.apply_manual_exposure(ctx, frame.env, frame.exposure));
        }
        self.downsample_metering_input(ctx, frame.hdr_srv, frame.linear_clamp);
        self.run_luminance_reduction(ctx, frame.linear_clamp)?;
        self.run_adapt_lum_pass(
            ctx,
            frame.point_clamp,
            frame.env,
            frame.exposure,
            frame.dt_sec,
        )
    }

    fn apply_manual_exposure(
        &mut self,
        ctx: &ID3D11DeviceContext,
        env: &EvaluatedEnv,
        exposure: f32,
    ) -> ID3D11ShaderResourceView {
        self.eye.adapt_valid = false;
        let adapted = (exposure * env.tonemap_exposure).clamp(0.05, 8.0);
        if (adapted - self.eye.last_exposure_lum).abs() > 1e-4 {
            let half_vals = [
                half::f16::from_f32(adapted).to_bits(),
                half::f16::from_f32(adapted).to_bits(),
                half::f16::from_f32(adapted).to_bits(),
                half::f16::from_f32(1.0).to_bits(),
            ];
            crate::renderer::profiler::note_dynamic_upload();
            // SAFETY: The four half-float channels supply eight readable bytes for the single RGBA16F texel.
            unsafe {
                ctx.UpdateSubresource(
                    &self.luminance.adapted_lum_tex,
                    0,
                    None,
                    half_vals.as_ptr().cast(),
                    8,
                    0,
                );
            }
            self.eye.last_exposure_lum = adapted;
        }
        self.luminance.adapted_lum_srv.clone()
    }

    fn run_luminance_reduction(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let stages = [
            (
                &self.shaders.ps_measure_lum_init,
                &self.targets.bloom_b_srv[1],
            ),
            (
                &self.shaders.ps_measure_lum_iter,
                &self.luminance.lum_chain[0].srv,
            ),
            (
                &self.shaders.ps_measure_lum_iter,
                &self.luminance.lum_chain[1].srv,
            ),
            (
                &self.shaders.ps_measure_lum_final,
                &self.luminance.lum_chain[2].srv,
            ),
        ];
        let hs = self.eye.frame_hdr_scale;
        update_dynamic_buffer(
            ctx,
            &self.buffers.cb_lum_mul,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;
        for (idx, ((ps, src_srv), dst)) in stages
            .into_iter()
            .zip(&self.luminance.lum_chain)
            .enumerate()
        {
            let source = (idx == 0).then_some(self.targets.bloom_dims[1]);
            let offsets = metering::sample_offsets(source, dst.size);
            update_dynamic_buffer(ctx, &self.buffers.cb_lum_step, cast_slice(&offsets))?;
            let sz = dst.size as f32;
            // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
            unsafe {
                ctx.RSSetViewports(Some(&[viewport(sz, sz)]));
                ctx.OMSetRenderTargets(Some(&[Some(dst.rtv.clone())]), None);
                ctx.VSSetShader(&self.shaders.lum_vs, None);
                ctx.VSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_lum_step.clone())]));
                ctx.PSSetShader(ps, None);
                if idx == 0 {
                    ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_lum_mul.clone())]));
                }
                ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }
        Ok(())
    }

    fn run_adapt_lum_pass(
        &mut self,
        ctx: &ID3D11DeviceContext,
        point_clamp: &ID3D11SamplerState,
        env: &EvaluatedEnv,
        exposure: f32,
        dt_sec: f32,
    ) -> Result<ID3D11ShaderResourceView> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let prev_idx = self.eye.adapt_idx;
        let next_idx = 1 - prev_idx;
        let adapt_speed = 10.0f32.powf(env.tonemap_adapt_rate - 1.0);
        let z = if !self.eye.adapt_valid {
            1.0
        } else {
            (1.0 - 0.98f32.powf(dt_sec * adapt_speed * 30.0)).clamp(0.01, 1.0)
        };
        let key_sq = (env.tonemap_key_lum * env.tonemap_key_lum) * exposure;
        let adapt_cb = [env.tonemap_min_exp, env.tonemap_max_exp, z, key_sq];
        update_dynamic_buffer(ctx, &self.buffers.cb_adapt, cast_slice(&adapt_cb))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(1.0, 1.0)]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.luminance.adapted_auto[next_idx].rtv.clone())]),
                None,
            );
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_adapt_lum, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.buffers.cb_adapt.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.luminance.lum_chain[3].srv.clone()),
                    Some(self.luminance.adapted_auto[prev_idx].srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
            ctx.CopyResource(
                &self.luminance.adapt_readback_ring[self.eye.adapt_readback_write_idx],
                &self.luminance.adapted_auto[next_idx].tex,
            );
        }
        self.eye.adapt_readback_pending[self.eye.adapt_readback_write_idx] = true;
        self.eye.adapt_readback_write_idx = (self.eye.adapt_readback_write_idx + 1) % 3;
        self.eye.adapt_idx = next_idx;
        self.eye.adapt_valid = true;
        Ok(self.luminance.adapted_auto[next_idx].srv.clone())
    }
}
