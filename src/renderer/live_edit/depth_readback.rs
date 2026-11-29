use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R24G8_TYPELESS, DXGI_SAMPLE_DESC};

use crate::renderer::culling::depth_vis::DepthVisibilityBuffer;

const INV_D24_MAX: f32 = 1.0 / 16_777_215.0;

#[derive(Default)]
pub(crate) struct DepthReadbackCache {
    staging: Option<ID3D11Texture2D>,
    size: (u32, u32),
}

impl DepthReadbackCache {
    fn ensure_staging(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Option<&ID3D11Texture2D> {
        if self.size != (width, height) || self.staging.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R24G8_TYPELESS,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            // SAFETY: The device reads the stack-local descriptor and writes the owning COM pointer into `tex`.
            let hr = unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) };
            if hr.is_err() {
                self.staging = None;
                self.size = (0, 0);
                return None;
            }
            self.staging = tex;
            self.size = (width, height);
        }
        self.staging.as_ref()
    }

    pub(crate) fn read_marquee_depth(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        depth_copy_tex: &ID3D11Texture2D,
        full_size: [u32; 2],
        bounds: [u32; 4],
        depth_vp: Mat4,
    ) -> Option<DepthVisibilityBuffer> {
        let [full_w, full_h] = full_size;
        let [x0, y0, x1, y1] = bounds;
        if full_w == 0 || full_h == 0 || x0 >= x1 || x1 > full_w || y0 >= y1 || y1 > full_h {
            return None;
        }

        let staging = self.ensure_staging(device, full_w, full_h)?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `staging` matches `depth_copy_tex` dimensions and `DXGI_FORMAT_R24G8_TYPELESS` layout.
        unsafe {
            ctx.CopyResource(staging, depth_copy_tex);
            if ctx
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .is_err()
            {
                return None;
            }
        }

        let depths = decode_mapped_depth_crop(ctx, staging, &mapped, full_w, bounds);
        DepthVisibilityBuffer::new(depths?, bounds, full_size, depth_vp)
    }
}

fn decode_mapped_depth_crop(
    ctx: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    full_w: u32,
    bounds: [u32; 4],
) -> Option<Vec<f32>> {
    let [x0, y0, x1, y1] = bounds;
    let rect_w = (x1 - x0) as usize;
    let rect_h = (y1 - y0) as usize;
    let row_pitch = mapped.RowPitch as usize;
    let min_pitch = (full_w as usize).checked_mul(4)?;
    if mapped.pData.is_null() || row_pitch < min_pitch {
        // SAFETY: `staging` was successfully mapped by the caller and is unmapped once before returning.
        unsafe {
            ctx.Unmap(staging, 0);
        }
        return None;
    }

    let mut depths = Vec::with_capacity(rect_w.checked_mul(rect_h)?);
    // SAFETY: `mapped.pData` covers `y1` rows of `row_pitch` bytes (`row_pitch >= full_w * 4`),
    // `x1 <= full_w`, and `staging` remains mapped until `Unmap` below.
    unsafe {
        let base_ptr = mapped.pData.cast::<u8>();
        for py in y0..y1 {
            let row_ptr = base_ptr.add(py as usize * row_pitch).cast::<u32>();
            let row = std::slice::from_raw_parts(row_ptr, full_w as usize);
            for &packed in &row[x0 as usize..x1 as usize] {
                let d24 = packed & 0x00FF_FFFF;
                depths.push(d24 as f32 * INV_D24_MAX);
            }
        }
        ctx.Unmap(staging, 0);
    }
    Some(depths)
}
