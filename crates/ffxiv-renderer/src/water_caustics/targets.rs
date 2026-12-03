use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_GREATER_EQUAL,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_STENCIL_OP_DECR,
    D3D11_STENCIL_OP_INCR, D3D11_STENCIL_OP_KEEP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R24G8_TYPELESS,
    DXGI_SAMPLE_DESC,
};

use crate::renderer::d3d_helpers::create_rt_target;

pub(super) struct CausticsTargets {
    pub(super) half_w: u32,
    pub(super) half_h: u32,
    pub(super) depth_dsv: ID3D11DepthStencilView,
    pub(super) result_rtv: ID3D11RenderTargetView,
    pub(super) result_srv: ID3D11ShaderResourceView,
    pub(super) pos_rtv: ID3D11RenderTargetView,
    pub(super) pos_srv: ID3D11ShaderResourceView,
    pub(super) work_rtv: ID3D11RenderTargetView,
    pub(super) work_srv: ID3D11ShaderResourceView,
    pub(super) blur_rtv: ID3D11RenderTargetView,
    pub(super) blur_srv: ID3D11ShaderResourceView,
}

impl CausticsTargets {
    pub(super) fn new(device: &ID3D11Device, full_w: u32, full_h: u32) -> Result<Self> {
        let half_w = (full_w / 2).max(1);
        let half_h = (full_h / 2).max(1);

        let depth_desc = D3D11_TEXTURE2D_DESC {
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
        let mut depth_tex = None;
        let mut depth_dsv = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&depth_desc, None, Some(&mut depth_tex))?;
            let dt = depth_tex.unwrap();
            let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            dsv_desc.Anonymous.Texture2D.MipSlice = 0;
            device.CreateDepthStencilView(&dt, Some(&dsv_desc), Some(&mut depth_dsv))?;
        }

        let (_, result_rtv, result_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, pos_rtv, pos_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, work_rtv, work_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, blur_rtv, blur_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

        Ok(Self {
            half_w,
            half_h,
            depth_dsv: depth_dsv.unwrap(),
            result_rtv,
            result_srv,
            pos_rtv,
            pos_srv,
            work_rtv,
            work_srv,
            blur_rtv,
            blur_srv,
        })
    }
}

pub(super) fn create_prism_stencil_state(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    create_ds(
        device,
        D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
            StencilEnable: true.into(),
            StencilReadMask: 0xFF,
            StencilWriteMask: 0xFF,
            FrontFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_DECR,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
            BackFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_INCR,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
        },
    )
}

pub(super) fn create_ds(
    device: &ID3D11Device,
    desc: D3D11_DEPTH_STENCIL_DESC,
) -> Result<ID3D11DepthStencilState> {
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (caustics) null"))
}
