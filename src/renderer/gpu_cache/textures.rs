use std::ffi::c_void;

use anyhow::{Context, Result, anyhow, bail};
use physis::Platform;
use physis::ReadableFile;
use physis::tex::{Texture, TextureFormat};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURECUBE,
    D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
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
    DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC6H_SF16, DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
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
pub const SYSTEM_TEXTURE_PATHS: [&str; 9] = [
    "common/graphics/texture/-caustics.tex",
    "common/graphics/texture/-caustics02.tex",
    "common/graphics/texture/-fresnel.tex",
    "common/graphics/texture/-distortion.tex",
    "common/graphics/texture/-noise.tex",
    "common/graphics/texture/-omni_shadow_index_table.tex",
    "common/graphics/texture/-sss_kernel_ssst.tex",
    "common/graphics/texture/-dither.tex",
    "common/graphics/texture/-bn_64_00.tex",
];

pub struct SystemTextures {
    pub caustics_3d: ID3D11ShaderResourceView,
    pub caustics02: ID3D11ShaderResourceView,
    pub fresnel: ID3D11ShaderResourceView,
    pub distortion: ID3D11ShaderResourceView,
    pub noise: ID3D11ShaderResourceView,
    pub omni_shadow_index_cube: ID3D11ShaderResourceView,
    pub sss_kernel: ID3D11ShaderResourceView,
    pub dither: ID3D11ShaderResourceView,
    pub blue_noise_64: ID3D11ShaderResourceView,
}

impl SystemTextures {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut super::GpuCache,
    ) -> Result<Self> {
        Ok(Self {
            caustics_3d: load_3d_tex_srv(device, assets, SYSTEM_TEXTURE_PATHS[0])?,
            caustics02: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[1])?,
            fresnel: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[2])?,
            distortion: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[3])?,
            noise: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[4])?,
            omni_shadow_index_cube: load_b4g4r4a4_cubemap_srv(
                device,
                assets,
                SYSTEM_TEXTURE_PATHS[5],
            )?,
            sss_kernel: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[6])?,
            dither: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[7])?,
            blue_noise_64: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[8])?,
        })
    }
}

pub fn load_3d_tex_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading 3D texture {path}"))?;
    let tex = Texture::from_existing(Platform::Win32, &bytes)
        .map_err(|e| anyhow!("Failed to parse 3D texture {path}: {e:?}"))?;
    let w = tex.width as u32;
    let h = tex.height as u32;
    let d = tex.depth.max(1) as u32;
    let slice0 = tex
        .slice(0, 0)
        .ok_or_else(|| anyhow!("Missing mip 0 in 3D texture {path}"))?;
    let (dxgi, bpp) = match tex.format {
        TextureFormat::L8_UNORM | TextureFormat::A8_UNORM => (DXGI_FORMAT_R8_UNORM, 1usize),
        TextureFormat::B8G8R8A8_UNORM => (DXGI_FORMAT_B8G8R8A8_UNORM, 4usize),
        other => bail!("Unsupported 3D texture format {other:?} in {path}"),
    };
    let row_pitch = w as usize * bpp;
    let slice_pitch = row_pitch * h as usize;
    let expected = slice_pitch * d as usize;
    let payload = tex
        .data
        .get(slice0.start..slice0.start + expected)
        .ok_or_else(|| anyhow!("Truncated 3D texture payload in {path}"))?;

    let desc = D3D11_TEXTURE3D_DESC {
        Width: w,
        Height: h,
        Depth: d,
        MipLevels: 1,
        Format: dxgi,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: payload.as_ptr().cast(),
        SysMemPitch: row_pitch as u32,
        SysMemSlicePitch: slice_pitch as u32,
    };
    let mut t3d: Option<ID3D11Texture3D> = None;
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut t3d))?;
    }
    let t3d = t3d.ok_or_else(|| anyhow!("CreateTexture3D returned null for {path}"))?;
    let mut srv = None;
    unsafe {
        device.CreateShaderResourceView(&t3d, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView failed for {path}"))
}

pub fn load_b4g4r4a4_cubemap_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading cubemap texture {path}"))?;
    let tex = Texture::from_existing(Platform::Win32, &bytes)
        .map_err(|e| anyhow!("Failed to parse cubemap {path}: {e:?}"))?;
    if tex.format != TextureFormat::B4G4R4A4_UNORM {
        bail!(
            "Expected B4G4R4A4_UNORM in {path}, got {:?}",
            tex.format
        );
    }
    let w = tex.width as usize;
    let h = tex.height as usize;
    let slice0 = tex
        .slice(0, 0)
        .ok_or_else(|| anyhow!("Missing mip 0 in cubemap {path}"))?;
    let face_src_bytes = w * h * 2;
    if slice0.start + face_src_bytes * 6 > tex.data.len() {
        bail!("Truncated 6-face cubemap payload in {path}");
    }

    // Little-endian u16 B4G4R4A4: bits [0..4]=B, [4..8]=G, [8..12]=R, [12..16]=A
    let mut unpacked = vec![vec![0u8; w * h * 4]; 6];
    for (face, dst) in unpacked.iter_mut().enumerate() {
        let src = &tex.data[slice0.start + face * face_src_bytes..slice0.start + (face + 1) * face_src_bytes];
        for (px, chunk) in src.chunks_exact(2).enumerate() {
            let v = u16::from_le_bytes([chunk[0], chunk[1]]);
            let o = px * 4;
            dst[o] = ((v & 0xF) * 17) as u8;
            dst[o + 1] = (((v >> 4) & 0xF) * 17) as u8;
            dst[o + 2] = (((v >> 8) & 0xF) * 17) as u8;
            dst[o + 3] = (((v >> 12) & 0xF) * 17) as u8;
        }
    }

    let subresources: [D3D11_SUBRESOURCE_DATA; 6] = std::array::from_fn(|face| D3D11_SUBRESOURCE_DATA {
        pSysMem: unpacked[face].as_ptr().cast(),
        SysMemPitch: (w * 4) as u32,
        SysMemSlicePitch: 0,
    });
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 6,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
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
    let cube = cube.ok_or_else(|| anyhow!("CreateTexture2D failed for {path}"))?;

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE,
        ..Default::default()
    };
    srv_desc.Anonymous.TextureCube.MipLevels = 1;
    let mut srv = None;
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&srv_desc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView failed for {path}"))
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
