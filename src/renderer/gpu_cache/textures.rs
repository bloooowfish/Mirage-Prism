use std::ffi::c_void;

use anyhow::{Context, Result, anyhow, bail};
use physis::Platform;
use physis::ReadableFile;
use physis::tex::{Texture, TextureFormat};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURE3D,
    D3D11_SRV_DIMENSION_TEXTURECUBE, D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER,
    D3D11_FILTER_ANISOTROPIC, D3D11_RESOURCE_MISC_TEXTURECUBE, D3D11_SAMPLER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE, D3D11_TEXTURE_ADDRESS_WRAP,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE3D_DESC, D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11Device,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11Texture3D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC2_UNORM,
    DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC6H_SF16, DXGI_FORMAT_BC7_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;

pub fn load_cubemap_array_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    tex_path: &str,
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    let bytes = assets
        .read_bytes(tex_path)
        .with_context(|| format!("Reading cubemap TEX {tex_path}"))?;
    let tex = Texture::from_existing(Platform::Win32, &bytes)
        .map_err(|e| anyhow!("Parsing cubemap TEX {tex_path}: {e:?}"))?;
    if tex.layers() != 6 {
        bail!("Expected 6-layer cubemap in {tex_path}, got {}", tex.layers());
    }

    let (dxgi_fmt, bc_block_bytes, pixel_bytes) = match tex.format {
        TextureFormat::BC7_UNORM => (DXGI_FORMAT_BC7_UNORM, Some(16u32), 0u32),
        TextureFormat::BC1_UNORM => (DXGI_FORMAT_BC1_UNORM, Some(8), 0),
        TextureFormat::BC2_UNORM => (DXGI_FORMAT_BC2_UNORM, Some(16), 0),
        TextureFormat::BC3_UNORM => (DXGI_FORMAT_BC3_UNORM, Some(16), 0),
        TextureFormat::BC6H_SF16 => (DXGI_FORMAT_BC6H_SF16, Some(16), 0),
        TextureFormat::B8G8R8A8_UNORM => (DXGI_FORMAT_B8G8R8A8_UNORM, None, 4),
        TextureFormat::R16G16B16A16_FLOAT => (DXGI_FORMAT_R16G16B16A16_FLOAT, None, 8),
        other => bail!("Unsupported cubemap TEX format {other:?} in {tex_path}"),
    };

    struct MipMeta {
        start: usize,
        row_pitch: u32,
        face_bytes: usize,
    }

    let mut mips = Vec::with_capacity(usize::from(tex.mip_levels));
    for mip in 0..tex.mip_levels {
        let Some(slice) = tex.slice(mip, 0) else {
            break;
        };
        let w = u32::from(slice.width).max(1);
        let h = u32::from(slice.height).max(1);
        let (row_pitch, face_bytes) = if let Some(blk) = bc_block_bytes {
            let rp = w.div_ceil(4) * blk;
            let rows = h.div_ceil(4);
            (rp, (rp * rows) as usize)
        } else {
            let rp = w * pixel_bytes;
            (rp, (rp * h) as usize)
        };
        if slice.start + face_bytes * 6 > tex.data.len() {
            break;
        }
        mips.push(MipMeta {
            start: slice.start,
            row_pitch,
            face_bytes,
        });
    }

    if mips.is_empty() {
        bail!("Cubemap {tex_path} has no complete mip levels");
    }

    let valid_mips = mips.len();
    let mut subresources = vec![D3D11_SUBRESOURCE_DATA::default(); 6 * valid_mips];
    for (mip_idx, meta) in mips.iter().enumerate() {
        for face in 0..6usize {
            let offset = meta.start + face * meta.face_bytes;
            // D3D11 subresource order for Texture2DArray/TextureCube: D3D11CalcSubresource(mip, face, mipLevels)
            subresources[face * valid_mips + mip_idx] = D3D11_SUBRESOURCE_DATA {
                pSysMem: unsafe { tex.data.as_ptr().add(offset).cast::<c_void>() },
                SysMemPitch: meta.row_pitch,
                SysMemSlicePitch: 0,
            };
        }
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: u32::from(tex.width).max(1),
        Height: u32::from(tex.height).max(1),
        MipLevels: valid_mips as u32,
        ArraySize: 6,
        Format: dxgi_fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
    };
    let mut cube: Option<ID3D11Texture2D> = None;
    unsafe {
        device.CreateTexture2D(&desc, Some(subresources.as_ptr()), Some(&mut cube))?;
    }
    let cube = cube.ok_or_else(|| anyhow!("CreateTexture2D (cubemap) returned null"))?;

    let mut array_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: dxgi_fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    array_desc.Anonymous.TextureCubeArray.MipLevels = valid_mips as u32;
    array_desc.Anonymous.TextureCubeArray.NumCubes = 1;
    let mut array_srv = None;
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&array_desc), Some(&mut array_srv))?;
    }

    let mut cube_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: dxgi_fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE,
        ..Default::default()
    };
    cube_desc.Anonymous.TextureCube.MipLevels = valid_mips as u32;
    let mut cube_srv = None;
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&cube_desc), Some(&mut cube_srv))?;
    }

    Ok((
        array_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap array) returned null"))?,
        cube_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap) returned null"))?,
    ))
}

/// Generates a seamless 32x32x32 3D caustics interference volume (`water.shpk` `g_SamplerCaustics`).
pub fn create_water_caustics_3d_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    const N: usize = 32;
    let mut data = vec![0u8; N * N * N * 4];
    for z in 0..N {
        let w = (z as f32 / N as f32) * std::f32::consts::TAU;
        for y in 0..N {
            let v = (y as f32 / N as f32) * std::f32::consts::TAU;
            for x in 0..N {
                let u = (x as f32 / N as f32) * std::f32::consts::TAU;
                let p1 = (u + v * 0.5 + w).sin();
                let p2 = (v - u * 0.5 + w * 2.0).sin();
                let p3 = ((u + v) + (u - v).cos() + w).sin();
                let cell = 1.0 - (0.38 * p1 + 0.34 * p2 + 0.28 * p3).abs();
                let c = (0.15 + 0.85 * cell.clamp(0.0, 1.0).powi(3)).clamp(0.0, 1.0);
                let val = (c * 255.0).round() as u8;
                let idx = (z * N * N + y * N + x) * 4;
                data[idx] = val;
                data[idx + 1] = val;
                data[idx + 2] = val;
                data[idx + 3] = val;
            }
        }
    }
    let desc = D3D11_TEXTURE3D_DESC {
        Width: N as u32,
        Height: N as u32,
        Depth: N as u32,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: (N * 4) as u32,
        SysMemSlicePitch: (N * N * 4) as u32,
    };
    let mut tex: Option<ID3D11Texture3D> = None;
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut tex))?;
    }
    let tex = tex.ok_or_else(|| anyhow!("CreateTexture3D (water caustics) returned null"))?;
    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE3D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture3D.MipLevels = 1;
    let mut srv = None;
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (water caustics 3D) returned null"))
}

/// Generates a 128x1 Schlick Fresnel LUT (`water.shpk` `g_SamplerFresnel`).
pub fn create_water_fresnel_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    const N: usize = 128;
    let mut data = vec![0u8; N * 4];
    for x in 0..N {
        let ndotv = (x as f32 + 0.5) / N as f32;
        let fresnel = (0.02 + 0.98 * (1.0 - ndotv).clamp(0.0, 1.0).powi(5)).clamp(0.0, 1.0);
        let b = (fresnel * 255.0).round() as u8;
        let idx = x * 4;
        data[idx] = b;
        data[idx + 1] = b;
        data[idx + 2] = b;
        data[idx + 3] = b;
    }
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: (N * 4) as u32,
        SysMemSlicePitch: 0,
    }];
    create_2d_srv(device, DXGI_FORMAT_R8G8B8A8_UNORM, N as u32, 1, &init)
}

/// Generates a seamless 64x64 wave distortion/noise texture (`water.shpk` `g_SamplerDistortion` / `g_SamplerNoise`).
pub fn create_water_noise_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    const N: usize = 64;
    let mut data = vec![0u8; N * N * 4];
    for y in 0..N {
        let v = (y as f32 / N as f32) * std::f32::consts::TAU;
        for x in 0..N {
            let u = (x as f32 / N as f32) * std::f32::consts::TAU;
            let dx = 0.5
                + 0.22 * (u * 2.0 + v).sin()
                + 0.16 * (u - v * 3.0).cos()
                + 0.10 * (u * 5.0 + v * 2.0).sin();
            let dy = 0.5
                + 0.22 * (v * 2.0 - u).sin()
                + 0.16 * (u * 3.0 + v).cos()
                + 0.10 * (u * 2.0 - v * 5.0).cos();
            let n = (0.5
                + 0.25 * (u * 3.0 + v * 2.0).sin() * (u * 2.0 - v * 3.0).cos()
                + 0.20 * (u * 7.0 + v * 5.0).sin())
            .clamp(0.0, 1.0);
            let idx = (y * N + x) * 4;
            data[idx] = (dx.clamp(0.0, 1.0) * 255.0).round() as u8;
            data[idx + 1] = (dy.clamp(0.0, 1.0) * 255.0).round() as u8;
            data[idx + 2] = (n * 255.0).round() as u8;
            data[idx + 3] = (n * 255.0).round() as u8;
        }
    }
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: (N * 4) as u32,
        SysMemSlicePitch: 0,
    }];
    create_2d_srv(
        device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        N as u32,
        N as u32,
        &init,
    )
}

pub fn create_immutable_buffer(
    device: &ID3D11Device,
    data: &[u8],
    bind_flags: u32,
    misc_flags: u32,
    structure_stride: u32,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: data.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind_flags,
        CPUAccessFlags: 0,
        MiscFlags: misc_flags,
        StructureByteStride: structure_stride,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buf = None;
    unsafe {
        device.CreateBuffer(&desc, Some(&init), Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer returned null"))
}

pub fn create_2d_srv(
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    subresources: &[D3D11_SUBRESOURCE_DATA],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: subresources.len() as u32,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    unsafe {
        device.CreateTexture2D(&desc, Some(subresources.as_ptr()), Some(&mut tex))?;
    }
    let tex = tex.ok_or_else(|| anyhow!("CreateTexture2D returned null"))?;

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = subresources.len() as u32;
    let mut srv = None;
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView returned null"))
}

pub fn create_1x1_bgra_srv(
    device: &ID3D11Device,
    bgra: [u8; 4],
) -> Result<ID3D11ShaderResourceView> {
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: 4,
        SysMemSlicePitch: 0,
    }];
    create_2d_srv(device, DXGI_FORMAT_B8G8R8A8_UNORM, 1, 1, &init)
}

fn decode_address_mode(bits: u8) -> D3D11_TEXTURE_ADDRESS_MODE {
    match bits & 0x3 {
        1 => D3D11_TEXTURE_ADDRESS_MIRROR,
        2 => D3D11_TEXTURE_ADDRESS_CLAMP,
        _ => D3D11_TEXTURE_ADDRESS_WRAP,
    }
}

pub fn create_aniso_sampler(
    device: &ID3D11Device,
    u_mode: u8,
    v_mode: u8,
) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_ANISOTROPIC,
        AddressU: decode_address_mode(u_mode),
        AddressV: decode_address_mode(v_mode),
        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
        MipLODBias: -0.25,
        MaxAnisotropy: 16,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut samp = None;
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut samp))?;
    }
    samp.ok_or_else(|| anyhow!("CreateSamplerState returned null"))
}
