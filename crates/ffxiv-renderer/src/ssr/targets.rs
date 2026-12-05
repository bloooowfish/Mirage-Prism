use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_UNORDERED_ACCESS, D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_EQUAL,
    D3D11_COMPARISON_FUNC, D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCIL_VIEW_DESC,
    D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ALL, D3D11_DEPTH_WRITE_MASK_ZERO,
    D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RTV_DIMENSION_TEXTURE2D,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_REPLACE,
    D3D11_TEXTURE2D_DESC, D3D11_UAV_DIMENSION_TEXTURE2D, D3D11_UNORDERED_ACCESS_VIEW_DESC,
    D3D11_USAGE_DEFAULT, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R24G8_TYPELESS,
    DXGI_SAMPLE_DESC,
};

use crate::renderer::d3d_helpers::create_rt_target;

pub(super) struct SsrTargets {
    pub(super) half_w: u32,
    pub(super) half_h: u32,
    pub(super) mips: u32,
    pub(super) hiz_srv: ID3D11ShaderResourceView,
    pub(super) hiz_uavs: [ID3D11UnorderedAccessView; 4],
    pub(super) ssr_dsv: ID3D11DepthStencilView,
    pub(super) ssr_normal_rtv: ID3D11RenderTargetView,
    pub(super) ssr_normal_srv: ID3D11ShaderResourceView,
    pub(super) ssr_mask_rtv: ID3D11RenderTargetView,
    pub(super) ssr_mask_srv: ID3D11ShaderResourceView,
    pub(super) ssr_ray_rtvs: Vec<ID3D11RenderTargetView>,
    pub(super) ssr_ray_srv: ID3D11ShaderResourceView,
    pub(super) ssr_tmp_rtvs: Vec<ID3D11RenderTargetView>,
    pub(super) ssr_tmp_srv: ID3D11ShaderResourceView,
}

/// Half-resolution water reflection chain, created on the first water SSR frame.
pub(super) struct SsrWaterTargets {
    pub(super) water_ray_rtv: ID3D11RenderTargetView,
    pub(super) water_ray_srv: ID3D11ShaderResourceView,
    pub(super) water_tmp_rtv: ID3D11RenderTargetView,
    pub(super) water_tmp_srv: ID3D11ShaderResourceView,
    pub(super) water_blur_rtv: ID3D11RenderTargetView,
    pub(super) water_blur_srv: ID3D11ShaderResourceView,
}

pub(super) fn create_ssr_water_targets(
    device: &ID3D11Device,
    half_w: u32,
    half_h: u32,
) -> Result<SsrWaterTargets> {
    let (_, water_ray_rtv, water_ray_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, water_tmp_rtv, water_tmp_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, water_blur_rtv, water_blur_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    Ok(SsrWaterTargets {
        water_ray_rtv,
        water_ray_srv,
        water_tmp_rtv,
        water_tmp_srv,
        water_blur_rtv,
        water_blur_srv,
    })
}

pub(super) fn create_ssr_targets(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<SsrTargets> {
    let half_w = (width / 2).max(8);
    let half_h = (height / 2).max(8);
    let mips = ((half_w.min(half_h) as f32).log2().floor() as u32 + 1).clamp(1, 7);

    // 4-mip half-res R16G16_FLOAT Hi-Z texture for CreateHierarchicalZ.shcd
    let hiz_desc = D3D11_TEXTURE2D_DESC {
        Width: half_w,
        Height: half_h,
        MipLevels: 4,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut hiz_tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&hiz_desc, None, Some(&mut hiz_tex))?;
    }
    let hiz_tex = hiz_tex.unwrap();
    let mut hiz_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16G16_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    hiz_srv_desc.Anonymous.Texture2D.MipLevels = 4;
    let mut hiz_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&hiz_tex, Some(&hiz_srv_desc), Some(&mut hiz_srv))?;
    }
    let hiz_srv = hiz_srv.unwrap();
    let mut hiz_uavs_vec = Vec::with_capacity(4);
    for mip in 0..4u32 {
        let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16_FLOAT,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        uav_desc.Anonymous.Texture2D.MipSlice = mip;
        let mut uav = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateUnorderedAccessView(&hiz_tex, Some(&uav_desc), Some(&mut uav))?;
        }
        hiz_uavs_vec.push(uav.unwrap());
    }
    let hiz_uavs: [ID3D11UnorderedAccessView; 4] = hiz_uavs_vec.try_into().unwrap();

    // Half-res D24S8 depth/stencil buffer
    let d_desc = D3D11_TEXTURE2D_DESC {
        Width: half_w,
        Height: half_h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R24G8_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut d_tex: Option<ID3D11Texture2D> = None;
    let mut ssr_dsv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&d_desc, None, Some(&mut d_tex))?;
        let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        device.CreateDepthStencilView(&d_tex.unwrap(), Some(&dsv_desc), Some(&mut ssr_dsv))?;
    }
    let ssr_dsv = ssr_dsv.unwrap();

    let (_, ssr_normal_rtv, ssr_normal_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R8G8B8A8_UNORM)?;
    let (_, ssr_mask_rtv, ssr_mask_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R8G8B8A8_UNORM)?;

    let (ssr_ray_rtvs, ssr_ray_srv) =
        create_mip_rt_chain(device, half_w, half_h, mips, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (ssr_tmp_rtvs, ssr_tmp_srv) =
        create_mip_rt_chain(device, half_w, half_h, mips, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    Ok(SsrTargets {
        half_w,
        half_h,
        mips,
        hiz_srv,
        hiz_uavs,
        ssr_dsv,
        ssr_normal_rtv,
        ssr_normal_srv,
        ssr_mask_rtv,
        ssr_mask_srv,
        ssr_ray_rtvs,
        ssr_ray_srv,
        ssr_tmp_rtvs,
        ssr_tmp_srv,
    })
}

fn create_mip_rt_chain(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    mips: u32,
    fmt: DXGI_FORMAT,
) -> Result<(Vec<ID3D11RenderTargetView>, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: mips,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = mips;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }

    let mut rtvs = Vec::with_capacity(mips as usize);
    for m in 0..mips {
        let mut rtv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: fmt,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        rtv_desc.Anonymous.Texture2D.MipSlice = m;
        let mut rtv = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateRenderTargetView(&tex, Some(&rtv_desc), Some(&mut rtv))?;
        }
        rtvs.push(rtv.unwrap());
    }

    Ok((rtvs, srv.unwrap()))
}

pub(super) fn create_stencil_write_ds(
    device: &ID3D11Device,
    depth_enable: bool,
    depth_func: D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: depth_enable.into(),
        DepthWriteMask: if depth_enable {
            D3D11_DEPTH_WRITE_MASK_ALL
        } else {
            D3D11_DEPTH_WRITE_MASK_ZERO
        },
        DepthFunc: depth_func,
        StencilEnable: true.into(),
        StencilReadMask: 0xFF,
        StencilWriteMask: 0xFF,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (SSR write) returned null"))
}

pub(super) fn create_stencil_equal_ds(
    device: &ID3D11Device,
    depth_enable: bool,
    depth_func: D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: depth_enable.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: depth_func,
        StencilEnable: true.into(),
        StencilReadMask: 0xFF,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (SSR equal) returned null"))
}
