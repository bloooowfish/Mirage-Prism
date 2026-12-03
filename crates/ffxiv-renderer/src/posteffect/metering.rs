use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::PostEffectPipeline;

/// 7.58 MeasureLum (0x140365810) caps each initial tap at a quarter destination texel.
/// The sampling CB writer at 0x140346310 divides the offsets by the destination size.
/// Both iterative (0x14215D6A0) and final 4→1 (0x14215D580) passes use a quarter
/// destination texel so all 16 source texels contribute equally to the 4×4 reduction.
pub fn sample_offsets(initial_source: Option<(u32, u32)>, destination: u32) -> [f32; 4] {
    let (x, y) = match initial_source {
        Some((w, h)) => ((w as f32 / 1024.0).min(0.25), (h as f32 / 1024.0).min(0.25)),
        None => (0.25, 0.25),
    };
    [x / destination as f32, y / destination as f32, 0.0, 0.0]
}

impl PostEffectPipeline {
    /// Three bilinear reductions feed MeasureLumInitial (PEM+4080 → +40A8 → +40C8,
    /// 0x140354329 and 0x140357120..0x14035720F). These scratch surfaces are reused
    /// by bloom later in the same frame after metering has finished reading them.
    pub(super) fn downsample_metering_input(
        &self,
        ctx: &ID3D11DeviceContext,
        hdr: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
    ) {
        let targets = &self.targets;
        let chain = [
            (hdr, &targets.glare_up_rtv, targets.half_dims),
            (
                &targets.glare_up_srv,
                &targets.bloom_b_rtv[0],
                targets.bloom_dims[0],
            ),
            (
                &targets.bloom_b_srv[0],
                &targets.bloom_b_rtv[1],
                targets.bloom_dims[1],
            ),
        ];
        // SAFETY: Every draw uses a source and destination belonging to distinct live textures
        // on this context. Unbinding the input avoids read/write aliasing when recycling targets.
        unsafe {
            ctx.VSSetShader(&self.shaders.post_vs, None);
            ctx.PSSetShader(&self.shaders.ps_downscale2x2, None);
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            for (source, target, (w, h)) in chain {
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: w as f32,
                    Height: h as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
                ctx.PSSetShaderResources(0, Some(&[Some(source.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
    }
}
