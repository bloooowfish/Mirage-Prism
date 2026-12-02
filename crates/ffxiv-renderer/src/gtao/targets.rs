use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_WRITE, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_WRITE_MASK_ALL, D3D11_DSV_DIMENSION_TEXTURE2D,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_UAV_DIMENSION_TEXTURE2D, D3D11_UNORDERED_ACCESS_VIEW_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, ID3D11Buffer,
    ID3D11ComputeShader, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16_FLOAT, DXGI_FORMAT_R16_UNORM,
    DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R24_UNORM_X8_TYPELESS, DXGI_FORMAT_R24G8_TYPELESS,
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::core::s;

use super::constants::{HILBERT_WIDTH, gtao_half_extent, hilbert_index};
use crate::assets::GameAssets;
use crate::assets::shcd::ShcdProgram;
use crate::renderer::gpu_cache::create_2d_srv;

pub struct GtaoTargets {
    pub width: u32,
    pub height: u32,
    pub half_width: u32,
    pub half_height: u32,
    pub(super) half_depth_dsv: [ID3D11DepthStencilView; 2],
    pub(super) half_depth_srv: [ID3D11ShaderResourceView; 2],
    pub(super) half_normal_rtv: ID3D11RenderTargetView,
    pub(super) half_normal_srv: ID3D11ShaderResourceView,
    pub(super) prefilter_srv: ID3D11ShaderResourceView,
    pub(super) prefilter_uavs: [ID3D11UnorderedAccessView; 5],
    pub(super) ao_a_srv: ID3D11ShaderResourceView,
    pub(super) ao_a_uav: ID3D11UnorderedAccessView,
    pub(super) ao_b_srv: ID3D11ShaderResourceView,
    pub(super) ao_b_uav: ID3D11UnorderedAccessView,
    pub(super) edges_srv: ID3D11ShaderResourceView,
    pub(super) edges_uav: ID3D11UnorderedAccessView,
    pub(super) occ_srv: [ID3D11ShaderResourceView; 2],
    pub(super) occ_uav: [ID3D11UnorderedAccessView; 2],
    pub(super) velocity_srv: ID3D11ShaderResourceView,
    pub(super) velocity_uav: ID3D11UnorderedAccessView,
}

impl GtaoTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let (half_width, half_height) = gtao_half_extent(width, height);
        let (hd0_dsv, hd0_srv) = create_half_depth_target(device, half_width, half_height)?;
        let (hd1_dsv, hd1_srv) = create_half_depth_target(device, half_width, half_height)?;
        let (half_normal_rtv, half_normal_srv) =
            create_half_normal_target(device, half_width, half_height)?;
        let (prefilter_srv, prefilter_uavs) =
            create_prefilter_pyramid(device, half_width, half_height)?;

        let (ao_a_srv, ao_a_uav) =
            create_rw_2d(device, half_width, half_height, DXGI_FORMAT_R8_UNORM)?;
        let (ao_b_srv, ao_b_uav) =
            create_rw_2d(device, half_width, half_height, DXGI_FORMAT_R8_UNORM)?;
        let (edges_srv, edges_uav) =
            create_rw_2d(device, half_width, half_height, DXGI_FORMAT_R8_UNORM)?;
        let (occ0_srv, occ0_uav) =
            create_rw_2d(device, half_width, half_height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (occ1_srv, occ1_uav) =
            create_rw_2d(device, half_width, half_height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        // `ScreenSpaceVelocity` remains full-res (`W x H`) because post-tonemap TAA and VFX share it.
        let (velocity_srv, velocity_uav) =
            create_rw_2d(device, width, height, DXGI_FORMAT_R16G16_FLOAT)?;

        Ok(Self {
            width,
            height,
            half_width,
            half_height,
            half_depth_dsv: [hd0_dsv, hd1_dsv],
            half_depth_srv: [hd0_srv, hd1_srv],
            half_normal_rtv,
            half_normal_srv,
            prefilter_srv,
            prefilter_uavs,
            ao_a_srv,
            ao_a_uav,
            ao_b_srv,
            ao_b_uav,
            edges_srv,
            edges_uav,
            occ_srv: [occ0_srv, occ1_srv],
            occ_uav: [occ0_uav, occ1_uav],
            velocity_srv,
            velocity_uav,
        })
    }
}

fn create_half_depth_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11DepthStencilView, ID3D11ShaderResourceView)> {
    // Retail `RTM+1528[0..2]` format `0x8250`: `R24G8_TYPELESS` with `D24_UNORM_S8_UINT` DSV
    // and `R24_UNORM_X8_TYPELESS` SRV.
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
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: The device borrows the descriptor and initializes the output slot before views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.ok_or_else(|| anyhow!("CreateTexture2D half_depth failed"))?;

    let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    let mut dsv = None;
    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = 1;
    let mut srv = None;
    // SAFETY: `tex` belongs to `device` and stays alive while creating its compatible DSV and SRV.
    unsafe {
        device.CreateDepthStencilView(&tex, Some(&dsv_desc), Some(&mut dsv))?;
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }
    Ok((
        dsv.ok_or_else(|| anyhow!("CreateDepthStencilView half_depth returned null"))?,
        srv.ok_or_else(|| anyhow!("CreateShaderResourceView half_depth returned null"))?,
    ))
}

fn create_half_normal_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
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
    // SAFETY: The device borrows the descriptor and initializes the output slot before views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.ok_or_else(|| anyhow!("CreateTexture2D half_normal failed"))?;

    let mut rtv = None;
    let mut srv = None;
    // SAFETY: `tex` belongs to `device` and stays alive while creating its RTV and SRV.
    unsafe {
        device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
    }
    Ok((
        rtv.ok_or_else(|| anyhow!("CreateRenderTargetView half_normal returned null"))?,
        srv.ok_or_else(|| anyhow!("CreateShaderResourceView half_normal returned null"))?,
    ))
}

fn create_prefilter_pyramid(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11ShaderResourceView, [ID3D11UnorderedAccessView; 5])> {
    let pre_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 5,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut pre_tex = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&pre_desc, None, Some(&mut pre_tex))?;
    }
    let pre_tex = pre_tex.ok_or_else(|| anyhow!("CreateTexture2D prefilter_depth failed"))?;

    let mut pre_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    pre_srv_desc.Anonymous.Texture2D.MipLevels = 5;
    let mut prefilter_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&pre_tex, Some(&pre_srv_desc), Some(&mut prefilter_srv))?;
    }
    let prefilter_srv = prefilter_srv
        .ok_or_else(|| anyhow!("CreateShaderResourceView prefilter_depth returned null"))?;

    let mut uavs: Vec<ID3D11UnorderedAccessView> = Vec::with_capacity(5);
    for mip in 0..5u32 {
        let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16_FLOAT,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        uav_desc.Anonymous.Texture2D.MipSlice = mip;
        let mut uav = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateUnorderedAccessView(&pre_tex, Some(&uav_desc), Some(&mut uav))?;
        }
        uavs.push(uav.ok_or_else(|| anyhow!("CreateUnorderedAccessView mip {mip} returned null"))?);
    }
    let prefilter_uavs: [ID3D11UnorderedAccessView; 5] = uavs
        .try_into()
        .map_err(|_| anyhow!("Failed collecting 5 prefilter UAVs"))?;
    Ok((prefilter_srv, prefilter_uavs))
}

fn create_rw_2d(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<(ID3D11ShaderResourceView, ID3D11UnorderedAccessView)> {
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
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.ok_or_else(|| anyhow!("CreateTexture2D RW 2D returned null"))?;

    let mut srv = None;
    let mut uav = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        device.CreateUnorderedAccessView(&tex, None, Some(&mut uav))?;
    }
    Ok((
        srv.ok_or_else(|| anyhow!("CreateShaderResourceView RW 2D returned null"))?,
        uav.ok_or_else(|| anyhow!("CreateUnorderedAccessView RW 2D returned null"))?,
    ))
}

pub(super) fn create_hilbert_lut_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let mut data = vec![0u16; (HILBERT_WIDTH * HILBERT_WIDTH) as usize];
    for y in 0..HILBERT_WIDTH {
        for x in 0..HILBERT_WIDTH {
            data[(y * HILBERT_WIDTH + x) as usize] = hilbert_index(x, y);
        }
    }
    create_2d_srv(
        device,
        DXGI_FORMAT_R16_UNORM,
        HILBERT_WIDTH,
        HILBERT_WIDTH,
        &[D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: HILBERT_WIDTH * 2,
            SysMemSlicePitch: 0,
        }],
    )
}

pub(super) fn create_depth_write_always_ds(
    device: &ID3D11Device,
) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: false.into(),
        ..Default::default()
    };
    let mut ds = None;
    // SAFETY: The descriptor is initialized on the stack and stays live through state creation.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState depth_write_always returned null"))
}

pub(super) fn load_cs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ComputeShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading compute ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut cs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateComputeShader(&prog.bytecode, None, Some(&mut cs))
            .with_context(|| format!("CreateComputeShader failed for {path}"))?;
    }
    cs.ok_or_else(|| anyhow!("CreateComputeShader returned null for {path}"))
}

pub(super) fn load_vs_pos4(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<(ID3D11VertexShader, ID3D11InputLayout)> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading vertex ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut vs = None;
    let elems = [D3D11_INPUT_ELEMENT_DESC {
        SemanticName: s!("POSITION"),
        SemanticIndex: 0,
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: 0,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    }];
    let mut layout = None;
    // SAFETY: The device reads the borrowed shader bytecode and static element descriptor during creation.
    unsafe {
        device
            .CreateVertexShader(&prog.bytecode, None, Some(&mut vs))
            .with_context(|| format!("CreateVertexShader failed for {path}"))?;
        device
            .CreateInputLayout(&elems, &prog.bytecode, Some(&mut layout))
            .with_context(|| format!("CreateInputLayout failed for {path}"))?;
    }
    Ok((
        vs.ok_or_else(|| anyhow!("CreateVertexShader returned null for {path}"))?,
        layout.ok_or_else(|| anyhow!("CreateInputLayout returned null for {path}"))?,
    ))
}

pub(super) fn load_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading pixel ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut ps = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreatePixelShader(&prog.bytecode, None, Some(&mut ps))
            .with_context(|| format!("CreatePixelShader failed for {path}"))?;
    }
    ps.ok_or_else(|| anyhow!("CreatePixelShader returned null for {path}"))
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
    // SAFETY: The descriptor and output slot are valid for buffer creation; no initial CPU data is requested.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (gtao CB) returned null"))
}

pub(super) fn create_immutable_cb(device: &ID3D11Device, data: &[u8]) -> Result<ID3D11Buffer> {
    create_immutable_raw(device, data, D3D11_BIND_CONSTANT_BUFFER.0 as u32)
}

pub(super) fn create_immutable_vb(device: &ID3D11Device, data: &[u8]) -> Result<ID3D11Buffer> {
    create_immutable_raw(device, data, D3D11_BIND_VERTEX_BUFFER.0 as u32)
}

fn create_immutable_raw(
    device: &ID3D11Device,
    data: &[u8],
    bind_flags: u32,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: data.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind_flags,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let sub = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    let mut buf = None;
    // SAFETY: The descriptor and initial payload slice stay live through immutable buffer creation.
    unsafe {
        device.CreateBuffer(&desc, Some(&sub), Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (immutable gtao buffer) returned null"))
}

pub(super) fn write_dyn_cb(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    data: &[u8],
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The caller packs at most the destination constant buffer size; the successful write mapping is separate from data and is unmapped after copying.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}
