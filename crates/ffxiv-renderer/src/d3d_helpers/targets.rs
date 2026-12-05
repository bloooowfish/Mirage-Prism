use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
    D3D11_SRV_DIMENSION_TEXTURECUBE, D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_CPU_ACCESS_READ, D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DSV_DIMENSION_TEXTURE2D,
    D3D11_DSV_DIMENSION_TEXTURE2DARRAY, D3D11_DSV_READ_ONLY_DEPTH, D3D11_RESOURCE_MISC_TEXTURECUBE,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, ID3D11DepthStencilView,
    ID3D11Device, ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D32_FLOAT,
    DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R24_UNORM_X8_TYPELESS, DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_R32_FLOAT,
    DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;

pub(crate) struct FrameTargets {
    pub width: u32,
    pub height: u32,
    pub _gbuf_tex: [ID3D11Texture2D; 5],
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
    /// CPU-readable copy of the present target, created by the first screenshot readback.
    pub staging_readback: std::cell::OnceCell<ID3D11Texture2D>,
}

/// Water (Bank 1) G-buffer and lighting surfaces; cloning only adds COM references.
#[derive(Clone)]
pub(crate) struct Bank1Targets {
    pub gbuf_rtv: [ID3D11RenderTargetView; 4],
    pub gbuf_srv: [ID3D11ShaderResourceView; 4],
    pub depth_tex: ID3D11Texture2D,
    pub depth_dsv: ID3D11DepthStencilView,
    /// Read-only-depth view of `depth_tex` (stencil stays writable), bound while `depth_srv`
    /// samples the same texture after the water G-buffer subpass.
    pub depth_ro_dsv: ID3D11DepthStencilView,
    /// Depth plane of `depth_tex` (`R24_UNORM_X8_TYPELESS`); no separate sampling copy is kept.
    pub depth_srv: ID3D11ShaderResourceView,
    pub light_diff_rtv: ID3D11RenderTargetView,
    pub light_diff_srv: ID3D11ShaderResourceView,
    pub light_spec_rtv: ID3D11RenderTargetView,
    pub light_spec_srv: ID3D11ShaderResourceView,
}

pub(crate) fn create_shadow_depth_target(
    device: &ID3D11Device,
    size: u32,
) -> Result<(
    [ID3D11DepthStencilView; crate::renderer::types::DIR_SHADOW_CASCADE_COUNT],
    ID3D11ShaderResourceView,
)> {
    const CASCADES: usize = crate::renderer::types::DIR_SHADOW_CASCADE_COUNT;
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

pub(crate) fn create_black_cube_array_srv(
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

pub fn create_rt_target(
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

fn depth_texture_desc(width: u32, height: u32, bind_flags: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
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
        BindFlags: bind_flags,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

fn create_depth_dsv(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11DepthStencilView)> {
    let depth_desc = depth_texture_desc(width, height, D3D11_BIND_DEPTH_STENCIL.0 as u32);
    let mut depth_tex = None;
    let mut depth_dsv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before the DSV is created.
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
        Ok((d_tex, depth_dsv.unwrap()))
    }
}

/// Create a `R24G8_TYPELESS` shader-resource texture + `R24_UNORM_X8_TYPELESS` SRV for copied depth.
fn create_depth_srv_copy(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = depth_texture_desc(width, height, D3D11_BIND_SHADER_RESOURCE.0 as u32);
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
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

/// Depth texture usable both as a depth target and as a shader input.
struct SampledDepth {
    tex: ID3D11Texture2D,
    dsv: ID3D11DepthStencilView,
    ro_dsv: ID3D11DepthStencilView,
    srv: ID3D11ShaderResourceView,
}

/// Create a `R24G8_TYPELESS` depth texture with a writable DSV, a read-only-depth DSV
/// (`D3D11_DSV_READ_ONLY_DEPTH`) and a depth-plane SRV. Binding the read-only DSV together with
/// the SRV is legal, which removes the full-texture copy a sampled depth otherwise needs.
fn create_sampled_depth(device: &ID3D11Device, width: u32, height: u32) -> Result<SampledDepth> {
    let desc = depth_texture_desc(
        width,
        height,
        (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
    );
    let mut tex = None;
    let mut dsv = None;
    let mut ro_dsv = None;
    let mut srv = None;
    // SAFETY: The device borrows the local descriptors and initializes each output slot; every
    // view targets the texture created first, whose typeless format admits both view formats.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D returned no depth texture"))?;
        let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        dsv_desc.Anonymous.Texture2D.MipSlice = 0;
        device.CreateDepthStencilView(&t, Some(&dsv_desc), Some(&mut dsv))?;
        dsv_desc.Flags = D3D11_DSV_READ_ONLY_DEPTH.0 as u32;
        device.CreateDepthStencilView(&t, Some(&dsv_desc), Some(&mut ro_dsv))?;
        let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        srv_desc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&t, Some(&srv_desc), Some(&mut srv))?;
        Ok(SampledDepth {
            tex: t,
            dsv: dsv.ok_or_else(|| anyhow!("CreateDepthStencilView returned no view"))?,
            ro_dsv: ro_dsv.ok_or_else(|| anyhow!("CreateDepthStencilView returned no view"))?,
            srv: srv.ok_or_else(|| anyhow!("CreateShaderResourceView returned no view"))?,
        })
    }
}

pub(crate) fn create_frame_targets(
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

    let (depth_tex, depth_dsv) = create_depth_dsv(device, width, height)?;
    let (depth_copy_tex, depth_copy_srv) = create_depth_srv_copy(device, width, height)?;
    let (depth_prev_tex, depth_prev_srv) = create_depth_srv_copy(device, width, height)?;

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

    Ok(FrameTargets {
        width,
        height,
        _gbuf_tex: [g0_t, g1_t, g2_t, g3_t, g4_t],
        gbuf_rtv: [g0_r, g1_r, g2_r, g3_r, g4_r],
        gbuf_srv: [g0_s, g1_s, g2_s, g3_s, g4_s],
        depth_tex,
        depth_dsv,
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
        staging_readback: std::cell::OnceCell::new(),
    })
}

/// Creates the RGBA8 staging texture used to read back a `width`×`height` present target.
pub(crate) fn create_staging_readback(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<ID3D11Texture2D> {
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
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before returning.
    unsafe {
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging_readback))?;
    }

    staging_readback.ok_or_else(|| anyhow!("CreateTexture2D returned no staging texture"))
}

pub(crate) fn create_bank1_targets(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<Bank1Targets> {
    let (_, g0_r, g0_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g1_r, g1_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g2_r, g2_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let (_, g4_r, g4_s) = create_rt_target(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;

    let depth = create_sampled_depth(device, width, height)?;

    let (_, light_diff_rtv, light_diff_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, light_spec_rtv, light_spec_srv) =
        create_rt_target(device, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    Ok(Bank1Targets {
        gbuf_rtv: [g0_r, g1_r, g2_r, g4_r],
        gbuf_srv: [g0_s, g1_s, g2_s, g4_s],
        depth_tex: depth.tex,
        depth_dsv: depth.dsv,
        depth_ro_dsv: depth.ro_dsv,
        depth_srv: depth.srv,
        light_diff_rtv,
        light_diff_srv,
        light_spec_rtv,
        light_spec_srv,
    })
}
