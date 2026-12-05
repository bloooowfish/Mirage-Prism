use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE3D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11Device, ID3D11DeviceContext,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11Texture3D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_SAMPLE_DESC,
};

use super::color_lut::{generate_color_filter_lut, parse_output_lut_3d_bgrx};
use crate::assets::GameAssets;
use crate::assets::env::FogKey;
use crate::renderer::d3d_helpers::create_rt_target;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct BlurStepParam {
    pub step: [f32; 2],
    pub pad: [f32; 2],
}

pub(super) struct ColorFilterDarkBlendCb {
    pub main_matrix: [[f32; 4]; 3],
    pub dark_matrix: [[f32; 4]; 3],
    pub lut_param: [f32; 4],
    pub dark_param: [f32; 4],
}

pub(super) const fn viewport(w: f32, h: f32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: w,
        Height: h,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}

pub(super) fn create_dynamic_a8_lut_ring(
    device: &ID3D11Device,
) -> Result<[(ID3D11Texture2D, ID3D11ShaderResourceView); 3]> {
    let mut ring = Vec::with_capacity(3);
    let init_lut = generate_color_filter_lut(0.0, 1.0, 0.0, 0.0);
    for _ in 0..3 {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 256,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: init_lut.as_ptr().cast(),
            SysMemPitch: 256,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        let mut srv = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
            let t = tex.unwrap();
            device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
            ring.push((t, srv.unwrap()));
        }
    }
    ring.try_into().map_err(|_| anyhow!("LUT ring init failed"))
}

pub(super) fn update_a8_lut(
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    lut: &[u8; 256],
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    crate::renderer::profiler::note_dynamic_upload();
    // SAFETY: The mapped 256x1 A8 destination fits the entire 256-byte LUT and is distinct from its source.
    unsafe {
        ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(lut.as_ptr(), mapped.pData.cast::<u8>(), 256);
        ctx.Unmap(tex, 0);
    }
    Ok(())
}

pub(super) fn create_1x1x1_r8_3d_srv(
    device: &ID3D11Device,
    val: u8,
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE3D_DESC {
        Width: 1,
        Height: 1,
        Depth: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let pixel = [val];
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: 1,
        SysMemSlicePitch: 1,
    };
    let mut tex: Option<ID3D11Texture3D> = None;
    let mut srv = None;
    // SAFETY: The single R8 texel stays live until the 1x1x1 volume has been initialized.
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView 3D failed"))
}

pub(super) fn create_identity_3d_lut_16(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let mut data = Vec::with_capacity(16 * 16 * 16 * 4);
    for z in 0..16usize {
        let b = ((z * 255 + 7) / 15) as u8;
        for y in 0..16usize {
            let g = ((y * 255 + 7) / 15) as u8;
            for x in 0..16usize {
                let r = ((x * 255 + 7) / 15) as u8;
                data.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }
    upload_rgba8_3d_lut(device, 16, 16, 16, &data)
}

pub(super) fn load_output_lut_3d_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading 3D LUT {path}"))?;
    let (w, h, d, rgba) = parse_output_lut_3d_bgrx(&bytes)?;
    upload_rgba8_3d_lut(device, w, h, d, &rgba)
}

fn upload_rgba8_3d_lut(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    d: u32,
    rgba: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE3D_DESC {
        Width: w,
        Height: h,
        Depth: d,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: rgba.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: w * h * 4,
    };
    let mut tex: Option<ID3D11Texture3D> = None;
    let mut srv = None;
    // SAFETY: Both LUT producers provide width * height * depth RGBA texels and retain that storage through creation.
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture3D (LUT) returned null"))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView 3D LUT failed"))
}

pub(super) fn create_dynamic_fog_lut(
    device: &ID3D11Device,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 256,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    let zero = [0u16; 256 * 4];
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: zero.as_ptr().cast(),
        SysMemPitch: 256 * 8,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

pub(super) fn update_fog_lut(
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    fog: &FogKey,
    max_dist: f32,
) -> Result<()> {
    let mut rows = [[0u16; 4]; 256];
    let max_d = max_dist.max(10.0);
    let fade_range = fog.fog_fade_distance.max(1.0);
    for (i, cell) in rows.iter_mut().enumerate() {
        let u = i as f32 / 255.0;
        let dist = u * max_d;
        let t = ((dist - fog.fog_start_distance) / fade_range).clamp(0.0, 1.0);
        let alpha = (t * fog.fog_intensity_0).clamp(0.0, 1.0);
        let sky_blend = (alpha * fog.fog_blend).clamp(0.0, 1.0);
        *cell = [
            half::f16::from_f32(alpha).to_bits(),
            half::f16::from_f32(sky_blend).to_bits(),
            0,
            half::f16::from_f32(1.0).to_bits(),
        ];
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    crate::renderer::profiler::note_dynamic_upload();
    // SAFETY: The mapped 256x1 RGBA16F texture holds 256 eight-byte texels, the size copied from rows.
    unsafe {
        ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(
            rows.as_ptr().cast::<u8>(),
            mapped.pData.cast::<u8>(),
            256 * 8,
        );
        ctx.Unmap(tex, 0);
    }
    Ok(())
}

pub(super) struct LumTarget {
    pub size: u32,
    pub tex: ID3D11Texture2D,
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
}

impl LumTarget {
    pub(super) fn new(device: &ID3D11Device, size: u32) -> Result<Self> {
        // 0x140365100 selects R32F (0x2150) for the final 1x1 meter and RGBA16F
        // (0x2460) for its larger intermediates. Both 1x1 AdaptLum targets are R32F
        // at 0x140365BF4. The Bloom/ToneMap LUT keeps its own independent format.
        let format = if size == 1 {
            DXGI_FORMAT_R32_FLOAT
        } else {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        };
        let (tex, rtv, srv) = create_rt_target(device, size, size, format)?;
        Ok(Self {
            size,
            tex,
            rtv,
            srv,
        })
    }
}

pub(super) fn create_1x1_rgba32f_srv(
    device: &ID3D11Device,
    val: [f32; 4],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: val.as_ptr().cast(),
        SysMemPitch: 16,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The four local f32 channels initialize the entire single RGBA32F texel.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (1x1 RGBA32F) null"))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (1x1 RGBA32F) null"))
}

pub(super) fn create_1x1_r32f_staging(device: &ID3D11Device) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32_FLOAT,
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
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    tex.ok_or_else(|| anyhow!("CreateTexture2D (1x1 staging) null"))
}

pub(super) fn create_dynamic_rgba16f_tex(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

/// Retail 7.58 post-tonemap targets (`0x1402D5150`, `0x14035C260`):
/// `post_a` (`RTM+104`), `post_b` (`RTM+600`), and temporal history (`RTM+1680`)
/// use `R16G16B16A16_FLOAT` (`9312`) so `ToneMapping.shcd` highlights > 1.0 survive
/// filtering/AA; final pre-`ToneAdjust` `post_ldr` (`RTM+880`) uses `R8G8B8A8_UNORM` (`5200`).
pub(crate) const POST_HDR_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
pub(crate) const POST_LDR_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

pub(super) struct PostTargets {
    pub width: u32,
    pub height: u32,
    pub half_dims: (u32, u32),
    pub bloom_dims: [(u32, u32); 3],
    pub post_a_rtv: ID3D11RenderTargetView,
    pub post_a_srv: ID3D11ShaderResourceView,
    pub post_b_rtv: ID3D11RenderTargetView,
    pub post_b_srv: ID3D11ShaderResourceView,
    pub post_ldr_rtv: ID3D11RenderTargetView,
    pub post_ldr_srv: ID3D11ShaderResourceView,
    pub taa_rtv: [ID3D11RenderTargetView; 2],
    pub taa_srv: [ID3D11ShaderResourceView; 2],
    pub view_depth_rtv: ID3D11RenderTargetView,
    pub view_depth_srv: ID3D11ShaderResourceView,
    pub glare_src_rtv: [ID3D11RenderTargetView; 2],
    pub glare_src_srv: [ID3D11ShaderResourceView; 2],
    pub glare_up_rtv: ID3D11RenderTargetView,
    pub glare_up_srv: ID3D11ShaderResourceView,
    pub bloom_a_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_a_srv: [ID3D11ShaderResourceView; 3],
    pub bloom_b_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_b_srv: [ID3D11ShaderResourceView; 3],
}

impl PostTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_dims = ((width / 2).max(16), (height / 2).max(16));
        let bloom_dims = [
            ((width / 4).max(16), (height / 4).max(16)),
            ((width / 8).max(8), (height / 8).max(8)),
            ((width / 16).max(4), (height / 16).max(4)),
        ];
        let f16 = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let (_, post_a_rtv, post_a_srv) = create_rt_target(device, width, height, POST_HDR_FORMAT)?;
        let (_, post_b_rtv, post_b_srv) = create_rt_target(device, width, height, POST_HDR_FORMAT)?;
        let (_, post_ldr_rtv, post_ldr_srv) =
            create_rt_target(device, width, height, POST_LDR_FORMAT)?;
        let (_, taa0_rtv, taa0_srv) = create_rt_target(device, width, height, POST_HDR_FORMAT)?;
        let (_, taa1_rtv, taa1_srv) = create_rt_target(device, width, height, POST_HDR_FORMAT)?;
        let (_, view_depth_rtv, view_depth_srv) =
            create_rt_target(device, half_dims.0, half_dims.1, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, glare_src0_rtv, glare_src0_srv) =
            create_rt_target(device, half_dims.0, half_dims.1, f16)?;
        let (_, glare_src1_rtv, glare_src1_srv) =
            create_rt_target(device, half_dims.0, half_dims.1, f16)?;
        let (_, glare_up_rtv, glare_up_srv) =
            create_rt_target(device, half_dims.0, half_dims.1, f16)?;
        let (_, ba0_r, ba0_s) = create_rt_target(device, bloom_dims[0].0, bloom_dims[0].1, f16)?;
        let (_, bb0_r, bb0_s) = create_rt_target(device, bloom_dims[0].0, bloom_dims[0].1, f16)?;
        let (_, ba1_r, ba1_s) = create_rt_target(device, bloom_dims[1].0, bloom_dims[1].1, f16)?;
        let (_, bb1_r, bb1_s) = create_rt_target(device, bloom_dims[1].0, bloom_dims[1].1, f16)?;
        let (_, ba2_r, ba2_s) = create_rt_target(device, bloom_dims[2].0, bloom_dims[2].1, f16)?;
        let (_, bb2_r, bb2_s) = create_rt_target(device, bloom_dims[2].0, bloom_dims[2].1, f16)?;
        Ok(Self {
            width,
            height,
            half_dims,
            bloom_dims,
            post_a_rtv,
            post_a_srv,
            post_b_rtv,
            post_b_srv,
            post_ldr_rtv,
            post_ldr_srv,
            taa_rtv: [taa0_rtv, taa1_rtv],
            taa_srv: [taa0_srv, taa1_srv],
            view_depth_rtv,
            view_depth_srv,
            glare_src_rtv: [glare_src0_rtv, glare_src1_rtv],
            glare_src_srv: [glare_src0_srv, glare_src1_srv],
            glare_up_rtv,
            glare_up_srv,
            bloom_a_rtv: [ba0_r, ba1_r, ba2_r],
            bloom_a_srv: [ba0_s, ba1_s, ba2_s],
            bloom_b_rtv: [bb0_r, bb1_r, bb2_r],
            bloom_b_srv: [bb0_s, bb1_s, bb2_s],
        })
    }
}
