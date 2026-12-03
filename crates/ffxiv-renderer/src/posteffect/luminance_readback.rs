use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, ID3D11DeviceContext, ID3D11Texture2D,
};

pub(super) fn read(
    ctx: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    flags: u32,
) -> windows::core::Result<f32> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: Each staging texture holds one R32_FLOAT texel. Copy it while the mapping is live.
    unsafe {
        ctx.Map(staging, 0, D3D11_MAP_READ, flags, Some(&mut mapped))?;
        let value = *mapped.pData.cast::<f32>();
        ctx.Unmap(staging, 0);
        Ok(value)
    }
}

impl super::PostEffectPipeline {
    // Core luminance readback helper used by diagnostic/comparison callers.
    pub(crate) fn captured_adapt_lum(&self, ctx: &ID3D11DeviceContext) -> Option<f32> {
        if !self.eye.adapt_valid {
            return None;
        }
        let count = self.luminance.adapt_readback_ring.len();
        let newest = (self.eye.adapt_readback_write_idx + count - 1) % count;
        read(ctx, &self.luminance.adapt_readback_ring[newest], 0)
            .ok()
            .filter(|value| value.is_finite())
    }
}
