mod dxbc;

pub(crate) use dxbc::{dxbc_ps_output_count, dxbc_ps_uses_discard};

use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
    D3D11_SRV_DIMENSION_TEXTURECUBE, D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_EQUAL,
    D3D11_COMPARISON_FUNC, D3D11_COMPARISON_GREATER_EQUAL, D3D11_COMPARISON_LESS,
    D3D11_COMPARISON_LESS_EQUAL, D3D11_COMPARISON_NEVER, D3D11_COMPARISON_NOT_EQUAL,
    D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_MODE, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ALL,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_DSV_DIMENSION_TEXTURE2DARRAY,
    D3D11_FILL_MODE, D3D11_FILTER, D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_RESOURCE_MISC_TEXTURECUBE, D3D11_SAMPLER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_REPLACE,
    D3D11_STENCIL_OP_ZERO, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_BORDER,
    D3D11_TEXTURE_ADDRESS_MODE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D32_FLOAT,
    DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R24_UNORM_X8_TYPELESS, DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_R32_FLOAT,
    DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;

pub(super) struct FrameTargets {
    pub width: u32,
    pub height: u32,
    #[expect(
        dead_code,
        reason = "remediation: frame targets retain owning texture handles alongside the G-buffer views"
    )]
    pub gbuf_tex: [ID3D11Texture2D; 5],
    pub gbuf_rtv: [ID3D11RenderTargetView; 5],
    pub gbuf_srv: [ID3D11ShaderResourceView; 5],
    pub depth_tex: ID3D11Texture2D,
    pub depth_dsv: ID3D11DepthStencilView,
    pub depth_copy_tex: ID3D11Texture2D,
    pub depth_copy_srv: ID3D11ShaderResourceView,
    pub depth_prev_tex: ID3D11Texture2D,
    pub depth_prev_srv: ID3D11ShaderResourceView,
    pub view_pos_rtv: ID3D11RenderTargetView,
    pub view_pos_srv: ID3D11ShaderResourceView,
    pub shadow_mask_rtv: ID3D11RenderTargetView,
    pub shadow_mask_srv: ID3D11ShaderResourceView,
    pub light_diff_rtv: ID3D11RenderTargetView,
    pub light_diff_srv: ID3D11ShaderResourceView,
    pub light_spec_rtv: ID3D11RenderTargetView,
    pub light_spec_srv: ID3D11ShaderResourceView,
    pub hdr_tex: ID3D11Texture2D,
    pub hdr_rtv: ID3D11RenderTargetView,
    pub hdr_srv: ID3D11ShaderResourceView,
    pub hdr_copy_tex: ID3D11Texture2D,
    pub hdr_copy_srv: ID3D11ShaderResourceView,
    pub present_tex: Option<ID3D11Texture2D>,
    pub present_rtv: ID3D11RenderTargetView,
    pub staging_readback: ID3D11Texture2D,
}

pub(super) fn unbind_ps_srvs(ctx: &ID3D11DeviceContext) {
    let empty: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
    // SAFETY: The resource-slot slice is valid for the duration of the context call.
    unsafe {
        ctx.PSSetShaderResources(0, Some(&empty));
    }
}

pub(super) fn update_dynamic_buffer(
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

pub(super) fn create_dynamic_cb(device: &ID3D11Device, byte_width: u32) -> Result<ID3D11Buffer> {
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
    buf.ok_or_else(|| anyhow!("CreateBuffer (dynamic CB) returned null"))
}

pub(super) fn create_shadow_depth_target(
    device: &ID3D11Device,
    size: u32,
) -> Result<(
    [ID3D11DepthStencilView; super::types::DIR_SHADOW_CASCADE_COUNT],
    ID3D11ShaderResourceView,
)> {
    const CASCADES: usize = super::types::DIR_SHADOW_CASCADE_COUNT;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: CASCADES as u32,
        Format: DXGI_FORMAT_R32_TYPELESS,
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
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut dsvs = Vec::with_capacity(CASCADES);
    for i in 0..CASCADES {
        let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2DARRAY,
            ..Default::default()
        };
        dsv_desc.Anonymous.Texture2DArray.MipSlice = 0;
        dsv_desc.Anonymous.Texture2DArray.FirstArraySlice = i as u32;
        dsv_desc.Anonymous.Texture2DArray.ArraySize = 1;
        let mut dsv = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateDepthStencilView(&tex, Some(&dsv_desc), Some(&mut dsv))?;
        }
        dsvs.push(dsv.unwrap());
    }
    let dsvs: [ID3D11DepthStencilView; CASCADES] = dsvs
        .try_into()
        .map_err(|_| anyhow!("unexpected directional shadow cascade DSV count"))?;

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2DArray.MostDetailedMip = 0;
    srv_desc.Anonymous.Texture2DArray.MipLevels = 1;
    srv_desc.Anonymous.Texture2DArray.FirstArraySlice = 0;
    srv_desc.Anonymous.Texture2DArray.ArraySize = CASCADES as u32;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }

    Ok((dsvs, srv.unwrap()))
}

pub(super) fn create_shadow_cmp_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
        AddressU: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressV: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressW: D3D11_TEXTURE_ADDRESS_BORDER,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_LESS_EQUAL,
        BorderColor: [1.0, 1.0, 1.0, 1.0],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut s = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut s))?;
    }
    Ok(s.unwrap())
}

pub(super) fn create_black_cube_array_srv(
    device: &ID3D11Device,
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 6,
        Format: DXGI_FORMAT_R8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
    };
    let zero_texel = [0u32; 1];
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: zero_texel.as_ptr().cast(),
        SysMemPitch: 1,
        SysMemSlicePitch: 0,
    }; 6];
    let mut cube: Option<ID3D11Texture2D> = None;
    // SAFETY: The six subresource descriptors each point to a live zero texel for a 1x1 R8 face.
    unsafe {
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut cube))?;
    }
    let cube = cube.unwrap();

    let mut arr_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    arr_desc.Anonymous.TextureCubeArray.MipLevels = 1;
    arr_desc.Anonymous.TextureCubeArray.NumCubes = 1;
    let mut arr_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&arr_desc), Some(&mut arr_srv))?;
    }

    let mut cube_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE,
        ..Default::default()
    };
    cube_desc.Anonymous.TextureCube.MipLevels = 1;
    let mut cube_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&cube_desc), Some(&mut cube_srv))?;
    }
    Ok((arr_srv.unwrap(), cube_srv.unwrap()))
}

pub(super) fn create_rt_target(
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
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateRenderTargetView(&t, None, Some(&mut rtv))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, rtv.unwrap(), srv.unwrap()))
    }
}

/// Create a `R24G8_TYPELESS` shader-resource texture + `R24_UNORM_X8_TYPELESS` SRV for copied depth.
fn create_depth_srv_copy(
    device: &ID3D11Device,
    desc: &D3D11_TEXTURE2D_DESC,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        srv_desc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&t, Some(&srv_desc), Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

pub(super) fn create_frame_targets(
    device: &ID3D11Device,
    swap_chain: Option<&IDXGISwapChain>,
    width: u32,
    height: u32,
) -> Result<FrameTargets> {
    let (g0_t, g0_r, g0_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (g1_t, g1_r, g1_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (g2_t, g2_r, g2_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (g3_t, g3_r, g3_s) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (g4_t, g4_r, g4_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;

    let depth_desc = D3D11_TEXTURE2D_DESC {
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
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut depth_tex = None;
    let mut depth_dsv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&depth_desc, None, Some(&mut depth_tex))?;
        let d_tex = depth_tex.unwrap();
        let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        dsv_desc.Anonymous.Texture2D.MipSlice = 0;
        device.CreateDepthStencilView(&d_tex, Some(&dsv_desc), Some(&mut depth_dsv))?;
        depth_tex = Some(d_tex);
    }

    let depth_copy_desc = D3D11_TEXTURE2D_DESC {
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..depth_desc
    };
    let (depth_copy_tex, depth_copy_srv) = create_depth_srv_copy(device, &depth_copy_desc)?;
    let (depth_prev_tex, depth_prev_srv) = create_depth_srv_copy(device, &depth_copy_desc)?;

    let (_, view_pos_rtv, view_pos_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, shadow_mask_rtv, shadow_mask_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;
    let (_, light_diff_rtv, light_diff_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, light_spec_rtv, light_spec_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (hdr_tex, hdr_rtv, hdr_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    let hdr_copy_desc = D3D11_TEXTURE2D_DESC {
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
    let mut hdr_copy_tex = None;
    let mut hdr_copy_srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&hdr_copy_desc, None, Some(&mut hdr_copy_tex))?;
        let hc_tex = hdr_copy_tex.unwrap();
        let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        srv_desc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&hc_tex, Some(&srv_desc), Some(&mut hdr_copy_srv))?;
        hdr_copy_tex = Some(hc_tex);
    }

    let (present_tex, present_rtv) = if let Some(sc) = swap_chain {
        // SAFETY: Buffer zero is requested from the live swap chain and the returned texture is retained while its view is created.
        unsafe {
            let back: ID3D11Texture2D = sc.GetBuffer(0)?;
            let mut rtv = None;
            device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            (None, rtv.unwrap())
        }
    } else {
        let (pt, pr, _) = create_rt_target(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        (Some(pt), pr)
    };

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging_readback = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging_readback))?;
    }

    Ok(FrameTargets {
        width,
        height,
        gbuf_tex: [g0_t, g1_t, g2_t, g3_t, g4_t],
        gbuf_rtv: [g0_r, g1_r, g2_r, g3_r, g4_r],
        gbuf_srv: [g0_s, g1_s, g2_s, g3_s, g4_s],
        depth_tex: depth_tex.unwrap(),
        depth_dsv: depth_dsv.unwrap(),
        depth_copy_tex,
        depth_copy_srv,
        depth_prev_tex,
        depth_prev_srv,
        view_pos_rtv,
        view_pos_srv,
        shadow_mask_rtv,
        shadow_mask_srv,
        light_diff_rtv,
        light_diff_srv,
        light_spec_rtv,
        light_spec_srv,
        hdr_tex,
        hdr_rtv,
        hdr_srv,
        hdr_copy_tex: hdr_copy_tex.unwrap(),
        hdr_copy_srv: hdr_copy_srv.unwrap(),
        present_tex,
        present_rtv,
        staging_readback: staging_readback.unwrap(),
    })
}

pub(super) fn create_simple_sampler(
    device: &ID3D11Device,
    filter: D3D11_FILTER,
    addr: D3D11_TEXTURE_ADDRESS_MODE,
    max_lod: f32,
) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: addr,
        AddressV: addr,
        AddressW: addr,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: max_lod,
    };
    let mut s = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut s))?;
    }
    Ok(s.unwrap())
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: keep the rasterizer descriptor parameters explicit until pipeline state extraction"
)]
pub(super) fn create_rasterizer_state(
    device: &ID3D11Device,
    fill: D3D11_FILL_MODE,
    cull: D3D11_CULL_MODE,
    front_ccw: bool,
    scissor: bool,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_bias: f32,
) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: fill,
        CullMode: cull,
        FrontCounterClockwise: front_ccw.into(),
        DepthBias: depth_bias,
        DepthBiasClamp: depth_bias_clamp,
        SlopeScaledDepthBias: slope_bias,
        DepthClipEnable: true.into(),
        ScissorEnable: scissor.into(),
        MultisampleEnable: false.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut r = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateRasterizerState(&desc, Some(&mut r))?;
    }
    Ok(r.unwrap())
}

fn create_rt0_blend_state(
    device: &ID3D11Device,
    blend_enable: bool,
    src_blend: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
    dest_blend: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
    src_blend_alpha: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
    dest_blend_alpha: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: blend_enable.into(),
        SrcBlend: src_blend,
        DestBlend: dest_blend,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: src_blend_alpha,
        DestBlendAlpha: dest_blend_alpha,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut b = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut b))?;
    }
    Ok(b.unwrap())
}

pub(super) fn create_blend_state(
    device: &ID3D11Device,
    additive: bool,
) -> Result<ID3D11BlendState> {
    let dest = if additive {
        D3D11_BLEND_ONE
    } else {
        D3D11_BLEND_ZERO
    };
    create_rt0_blend_state(
        device,
        additive,
        D3D11_BLEND_ONE,
        dest,
        D3D11_BLEND_ONE,
        dest,
    )
}

pub(super) fn create_alpha_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_rt0_blend_state(
        device,
        true,
        D3D11_BLEND_SRC_ALPHA,
        D3D11_BLEND_INV_SRC_ALPHA,
        D3D11_BLEND_ONE,
        D3D11_BLEND_INV_SRC_ALPHA,
    )
}

/// Alpha blend for HDR composite (`hdr_rtv`) before Glare: preserves/attenuates the `.a` glare mask
/// (`SrcBlendAlpha = ZERO`, `DestBlendAlpha = INV_SRC_ALPHA`) instead of writing opacity into `.a`.
pub(super) fn create_alpha_blend_state_hdr(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_rt0_blend_state(
        device,
        true,
        D3D11_BLEND_SRC_ALPHA,
        D3D11_BLEND_INV_SRC_ALPHA,
        D3D11_BLEND_ZERO,
        D3D11_BLEND_INV_SRC_ALPHA,
    )
}

/// Additive blend for HDR composite (`hdr_rtv`) before Glare: leaves the `.a` glare mask untouched
/// (`SrcBlendAlpha = ZERO`, `DestBlendAlpha = ONE`).
pub(super) fn create_additive_blend_state_hdr(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_rt0_blend_state(
        device,
        true,
        D3D11_BLEND_ONE,
        D3D11_BLEND_ONE,
        D3D11_BLEND_ZERO,
        D3D11_BLEND_ONE,
    )
}

pub(super) fn create_depth_read_only_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    create_reverse_depth_ds(device, D3D11_DEPTH_WRITE_MASK_ZERO)
}

pub(super) fn create_reverse_depth_ds(
    device: &ID3D11Device,
    write_mask: windows::Win32::Graphics::Direct3D11::D3D11_DEPTH_WRITE_MASK,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: write_mask,
        DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_gbuffer_equal_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_EQUAL,
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_local_light_depth_ds(
    device: &ID3D11Device,
    func: D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: func,
        StencilEnable: true.into(),
        StencilReadMask: 0xB8,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_gbuffer_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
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
    Ok(ds.unwrap())
}

pub(super) fn create_disabled_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_shadow_depth_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_dir_light_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_LESS_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_LESS,
        StencilEnable: true.into(),
        StencilReadMask: 0xB9,
        StencilWriteMask: 1,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) fn create_local_light_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: true.into(),
        StencilReadMask: 0xB8,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

/// Retail `bg_composite` Pass 1 (`0x1402946F4`): `ReadMask = 0x90`, `NOT_EQUAL` Ref `0x00`
/// (BG `0x10` + Terrain `0x80`), `WriteMask = 0xF0`, `StencilPassOp = ZERO` to clear upper nibble.
pub(super) fn create_composite_bg_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_ZERO,
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: true.into(),
        StencilReadMask: 0x90,
        StencilWriteMask: 0xF0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

/// Retail `bg_composite` Pass 2 (`0x140294766`): `ReadMask = 0xF0`, `EQUAL` Ref `0x20`
/// (Character/Model `0x20`), `WriteMask = 0xF0`, `StencilPassOp = ZERO`.
pub(super) fn create_composite_chara_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_ZERO,
        StencilFunc: D3D11_COMPARISON_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: true.into(),
        StencilReadMask: 0xF0,
        StencilWriteMask: 0xF0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

pub(super) struct Bank1Targets {
    pub gbuf_rtv: [ID3D11RenderTargetView; 4],
    pub gbuf_srv: [ID3D11ShaderResourceView; 4],
    pub depth_tex: ID3D11Texture2D,
    pub depth_dsv: ID3D11DepthStencilView,
    pub depth_copy_tex: ID3D11Texture2D,
    pub depth_copy_srv: ID3D11ShaderResourceView,
    pub light_diff_rtv: ID3D11RenderTargetView,
    pub light_diff_srv: ID3D11ShaderResourceView,
    pub light_spec_rtv: ID3D11RenderTargetView,
    pub light_spec_srv: ID3D11ShaderResourceView,
}

pub(super) fn create_bank1_targets(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<Bank1Targets> {
    let (_, g0_r, g0_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g1_r, g1_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g2_r, g2_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g4_r, g4_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;

    let depth_desc = D3D11_TEXTURE2D_DESC {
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
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut depth_tex = None;
    let mut depth_dsv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&depth_desc, None, Some(&mut depth_tex))?;
        let d_tex = depth_tex.unwrap();
        let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        dsv_desc.Anonymous.Texture2D.MipSlice = 0;
        device.CreateDepthStencilView(&d_tex, Some(&dsv_desc), Some(&mut depth_dsv))?;
        depth_tex = Some(d_tex);
    }

    let depth_copy_desc = D3D11_TEXTURE2D_DESC {
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..depth_desc
    };
    let (depth_copy_tex, depth_copy_srv) = create_depth_srv_copy(device, &depth_copy_desc)?;

    let (_, light_diff_rtv, light_diff_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, light_spec_rtv, light_spec_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    Ok(Bank1Targets {
        gbuf_rtv: [g0_r, g1_r, g2_r, g4_r],
        gbuf_srv: [g0_s, g1_s, g2_s, g4_s],
        depth_tex: depth_tex.unwrap(),
        depth_dsv: depth_dsv.unwrap(),
        depth_copy_tex,
        depth_copy_srv,
        light_diff_rtv,
        light_diff_srv,
        light_spec_rtv,
        light_spec_srv,
    })
}

pub(super) fn create_ssr_merge_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_ZERO,
    };
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_SRC_COLOR,
        DestBlend: D3D11_BLEND_ONE,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ZERO,
        DestBlendAlpha: D3D11_BLEND_ONE,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: 0x7,
    };
    let mut bs = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut bs))?;
    }
    bs.ok_or_else(|| anyhow!("CreateBlendState (SSR merge) returned null"))
}

pub(super) fn create_water_surface_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
        StencilEnable: true.into(),
        StencilReadMask: 0xFF,
        StencilWriteMask: 0x40,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}
