use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_WRITE, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;
use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::assets::shcd::ShcdProgram;
use crate::renderer::shaders::compile_hlsl;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct BlurStepParam {
    pub step: [f32; 2],
    pub pad: [f32; 2],
}

pub(super) struct ColorFilterCb {
    pub matrix: [[f32; 4]; 3],
    pub lut_param: [f32; 4],
}

pub(super) struct LumTarget {
    pub size: u32,
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
}

impl LumTarget {
    pub(super) fn new(device: &ID3D11Device, size: u32) -> Result<Self> {
        let (_, rtv, srv) = create_rt(device, size, size, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        Ok(Self { size, rtv, srv })
    }
}

pub(super) struct PostTargets {
    pub width: u32,
    pub height: u32,
    pub bloom_dims: [(u32, u32); 3],
    pub post_a_rtv: ID3D11RenderTargetView,
    pub post_a_srv: ID3D11ShaderResourceView,
    pub post_b_rtv: ID3D11RenderTargetView,
    pub post_b_srv: ID3D11ShaderResourceView,
    pub taa_rtv: [ID3D11RenderTargetView; 2],
    pub taa_srv: [ID3D11ShaderResourceView; 2],
    pub view_depth_rtv: ID3D11RenderTargetView,
    pub view_depth_srv: ID3D11ShaderResourceView,
    pub glare_src_rtv: ID3D11RenderTargetView,
    pub glare_src_srv: ID3D11ShaderResourceView,
    pub bloom_a_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_a_srv: [ID3D11ShaderResourceView; 3],
    pub bloom_b_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_b_srv: [ID3D11ShaderResourceView; 3],
}

impl PostTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let bloom_dims = [
            ((width / 4).max(16), (height / 4).max(16)),
            ((width / 8).max(8), (height / 8).max(8)),
            ((width / 16).max(4), (height / 16).max(4)),
        ];
        let (_, post_a_rtv, post_a_srv) =
            create_rt(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, post_b_rtv, post_b_srv) =
            create_rt(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, taa0_rtv, taa0_srv) =
            create_rt(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, taa1_rtv, taa1_srv) =
            create_rt(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, view_depth_rtv, view_depth_srv) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R8G8B8A8_UNORM,
        )?;
        let (_, glare_src_rtv, glare_src_srv) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba0_r, ba0_s) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb0_r, bb0_s) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba1_r, ba1_s) = create_rt(
            device,
            bloom_dims[1].0,
            bloom_dims[1].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb1_r, bb1_s) = create_rt(
            device,
            bloom_dims[1].0,
            bloom_dims[1].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba2_r, ba2_s) = create_rt(
            device,
            bloom_dims[2].0,
            bloom_dims[2].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb2_r, bb2_s) = create_rt(
            device,
            bloom_dims[2].0,
            bloom_dims[2].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        Ok(Self {
            width,
            height,
            bloom_dims,
            post_a_rtv,
            post_a_srv,
            post_b_rtv,
            post_b_srv,
            taa_rtv: [taa0_rtv, taa1_rtv],
            taa_srv: [taa0_srv, taa1_srv],
            view_depth_rtv,
            view_depth_srv,
            glare_src_rtv,
            glare_src_srv,
            bloom_a_rtv: [ba0_r, ba1_r, ba2_r],
            bloom_a_srv: [ba0_s, ba1_s, ba2_s],
            bloom_b_rtv: [bb0_r, bb1_r, bb2_r],
            bloom_b_srv: [bb0_s, bb1_s, bb2_s],
        })
    }
}

pub(super) fn build_color_filter_cb(env: &EvaluatedEnv) -> ColorFilterCb {
    let sat = env.color_filter_saturation;
    let inv = 1.0 - sat;
    let rw = 0.299 * inv;
    let gw = 0.587 * inv;
    let bw = 0.114 * inv;
    ColorFilterCb {
        matrix: [
            [rw + sat, gw, bw, env.color_filter_brightness],
            [rw, gw + sat, bw, env.color_filter_brightness],
            [rw, gw, bw + sat, env.color_filter_brightness],
        ],
        lut_param: [255.0 / 256.0, 0.5 / 256.0, env.color_filter_strength, 0.0],
    }
}

pub(super) fn create_color_lut_tex(
    device: &ID3D11Device,
    env: &ZoneEnvironment,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let mut pixels = [0u8; 256 * 4];
    let bp = env.color_filter_black_point;
    let wp = env.color_filter_white_point.max(bp + 0.05);
    let contrast = env.color_filter_contrast;
    for i in 0..256 {
        let t = i as f32 / 255.0;
        let scaled = ((t - bp) / (wp - bp)).clamp(0.0, 1.0);
        let contrasted = (((scaled - 0.5) * contrast) + 0.5).clamp(0.0, 1.0);
        let v = (contrasted * 255.0).round() as u8;
        pixels[i * 4] = v;
        pixels[i * 4 + 1] = v;
        pixels[i * 4 + 2] = v;
        pixels[i * 4 + 3] = 255;
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 256,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: 256 * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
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
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

pub(super) fn load_shcd_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading ShCd PS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(&prog.bytecode, None, Some(&mut ps))
            .with_context(|| format!("CreatePixelShader failed for {path}"))?;
    }
    ps.ok_or_else(|| anyhow!("CreatePixelShader returned null for {path}"))
}

pub(super) fn create_vs(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11VertexShader> {
    let bc = compile_hlsl(src, entry, "vs_5_0")?;
    let mut vs = None;
    unsafe {
        device.CreateVertexShader(&bc, None, Some(&mut vs))?;
    }
    Ok(vs.unwrap())
}

pub(super) fn create_ps(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11PixelShader> {
    let bc = compile_hlsl(src, entry, "ps_5_0")?;
    let mut ps = None;
    unsafe {
        device.CreatePixelShader(&bc, None, Some(&mut ps))?;
    }
    Ok(ps.unwrap())
}

pub(super) fn create_rt(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<(
    ID3D11Texture2D,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    let mut rtv = None;
    let mut srv = None;
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateRenderTargetView(&t, None, Some(&mut rtv))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, rtv.unwrap(), srv.unwrap()))
    }
}

pub(super) fn create_dyn_cb(device: &ID3D11Device, byte_width: u32) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf = None;
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    Ok(buf.unwrap())
}

pub(super) fn write_cb(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, data: &[u8]) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub(super) fn create_blend(
    device: &ID3D11Device,
    enable: bool,
    src_blend: D3D11_BLEND,
    dest_blend: D3D11_BLEND,
    write_mask: u8,
) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        enable,
        src_blend,
        dest_blend,
        D3D11_BLEND_ONE,
        D3D11_BLEND_ZERO,
        write_mask,
    )
}

pub(super) fn create_blend_separate(
    device: &ID3D11Device,
    enable: bool,
    src_blend: D3D11_BLEND,
    dest_blend: D3D11_BLEND,
    src_blend_alpha: D3D11_BLEND,
    dest_blend_alpha: D3D11_BLEND,
    write_mask: u8,
) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: enable.into(),
        SrcBlend: src_blend,
        DestBlend: dest_blend,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: src_blend_alpha,
        DestBlendAlpha: dest_blend_alpha,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: write_mask,
    };
    let mut b = None;
    unsafe {
        device.CreateBlendState(&desc, Some(&mut b))?;
    }
    Ok(b.unwrap())
}

pub(super) fn create_disabled_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: false.into(),
        ..Default::default()
    };
    let mut ds = None;
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}
