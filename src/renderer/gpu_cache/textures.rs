use std::ffi::c_void;

use anyhow::{Context, Result, anyhow, bail};
use physis::tex::{TextureAttribute, TextureFormat};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURECUBE,
    D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BUFFER_DESC,
    D3D11_COMPARISON_NEVER, D3D11_FILTER_ANISOTROPIC, D3D11_RESOURCE_MISC_TEXTURECUBE,
    D3D11_SAMPLER_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE3D_DESC,
    D3D11_UAV_DIMENSION_TEXTURE2DARRAY, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11Texture3D,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_BC1_UNORM,
    DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC4_UNORM, DXGI_FORMAT_BC5_UNORM,
    DXGI_FORMAT_BC6H_SF16, DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

use super::EnvSlicePlan;
use crate::assets::shcd::ShcdProgram;
use crate::assets::{GameAssets, read_u16, read_u32};
use crate::renderer::d3d_helpers::{
    create_black_cube_array_srv, create_dynamic_cb, update_dynamic_buffer,
};

/// Zero-copy FFXIV `.tex` header + payload view (replaces `physis::tex::Texture`'s byte-by-byte
/// `until_eof` copy while preserving identical header/mip/slice semantics).
pub(super) struct RawTex<'a> {
    pub attribute: TextureAttribute,
    pub format_raw: u32,
    pub width: u16,
    pub height: u16,
    pub depth: u16,
    pub mip_levels: u8,
    array_size: u8,
    offset_to_surface: [u32; 13],
    pub data: &'a [u8],
}

pub(super) struct RawTexSlice {
    pub start: usize,
    pub end: usize,
    pub width: u16,
    pub height: u16,
}

impl<'a> RawTex<'a> {
    const HEADER_SIZE: usize = 80;

    pub(super) fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < Self::HEADER_SIZE {
            bail!("TEX file too small ({} bytes)", bytes.len());
        }
        let attribute = TextureAttribute::from_bits_retain(read_u32(bytes, 0)?);
        let format_raw = read_u32(bytes, 4)?;
        let width = read_u16(bytes, 8)?;
        let height = read_u16(bytes, 10)?;
        let depth = read_u16(bytes, 12)?;
        let mip_levels = bytes[14] & 0x7F;
        let array_size = bytes[15];
        let mut offset_to_surface = [0u32; 13];
        for (i, slot) in offset_to_surface.iter_mut().enumerate() {
            *slot = read_u32(bytes, 28 + i * 4)?;
        }
        Ok(Self {
            attribute,
            format_raw,
            width,
            height,
            depth,
            mip_levels,
            array_size,
            offset_to_surface,
            data: &bytes[Self::HEADER_SIZE..],
        })
    }

    pub(super) fn format(&self) -> Option<TextureFormat> {
        Some(match self.format_raw {
            0x1130 => TextureFormat::L8_UNORM,
            0x1131 => TextureFormat::A8_UNORM,
            0x1132 => TextureFormat::R8_UNORM,
            0x1440 => TextureFormat::B4G4R4A4_UNORM,
            0x1450 => TextureFormat::B8G8R8A8_UNORM,
            0x1451 => TextureFormat::B8G8R8X8_UNORM,
            0x2460 => TextureFormat::R16G16B16A16_FLOAT,
            0x3420 => TextureFormat::BC1_UNORM,
            0x3430 => TextureFormat::BC2_UNORM,
            0x3431 => TextureFormat::BC3_UNORM,
            0x6120 => TextureFormat::BC4_UNORM,
            0x6230 => TextureFormat::BC5_UNORM,
            0x6330 => TextureFormat::BC6H_SF16,
            0x6432 => TextureFormat::BC7_UNORM,
            _ => return None,
        })
    }

    pub(super) fn layers(&self) -> u8 {
        if self
            .attribute
            .contains(TextureAttribute::TEXTURE_TYPE2_D_ARRAY)
        {
            return self.array_size;
        }
        if self.attribute.contains(TextureAttribute::TEXTURE_TYPE_CUBE) {
            return 6;
        }
        1
    }

    pub(super) fn slice0(&self, level: u8) -> Option<RawTexSlice> {
        if level >= self.mip_levels || self.layers() == 0 {
            return None;
        }
        let offset = |lvl: u8| -> Option<usize> {
            (*self.offset_to_surface.get(usize::from(lvl))? as usize).checked_sub(Self::HEADER_SIZE)
        };
        let start = offset(level)?;
        let end = match offset(level + 1) {
            Some(end) if level + 1 < self.mip_levels && end > start => end,
            _ => self.data.len(),
        };
        let shift = u32::from(level).min(u16::BITS - 1);
        Some(RawTexSlice {
            start,
            end: end.min(self.data.len()),
            width: (self.width >> shift).max(1),
            height: (self.height >> shift).max(1),
        })
    }
}

pub(super) enum Decoded2dTex {
    Created {
        srv: ID3D11ShaderResourceView,
        gpu_bytes: usize,
    },
    UnsupportedFormat(u32),
    EmptyMip0,
}

pub(super) fn create_2d_tex_from_bytes(
    device: &ID3D11Device,
    tex_path: &str,
    bytes: &[u8],
) -> Result<Decoded2dTex> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing TEX {tex_path}"))?;
    let Some(fmt) = tex.format() else {
        return Ok(Decoded2dTex::UnsupportedFormat(tex.format_raw));
    };
    let is_a8 = fmt == TextureFormat::A8_UNORM;
    let (dxgi_fmt, bc_block_bytes, pixel_bytes) = match fmt {
        TextureFormat::BC1_UNORM => (DXGI_FORMAT_BC1_UNORM, Some(8u32), 0u32),
        TextureFormat::BC2_UNORM => (DXGI_FORMAT_BC2_UNORM, Some(16), 0),
        TextureFormat::BC3_UNORM => (DXGI_FORMAT_BC3_UNORM, Some(16), 0),
        TextureFormat::BC4_UNORM => (DXGI_FORMAT_BC4_UNORM, Some(8), 0),
        TextureFormat::BC5_UNORM => (DXGI_FORMAT_BC5_UNORM, Some(16), 0),
        TextureFormat::BC7_UNORM => (DXGI_FORMAT_BC7_UNORM, Some(16), 0),
        TextureFormat::B8G8R8A8_UNORM | TextureFormat::A8_UNORM => {
            (DXGI_FORMAT_B8G8R8A8_UNORM, None, 4)
        }
        TextureFormat::B8G8R8X8_UNORM => (DXGI_FORMAT_B8G8R8X8_UNORM, None, 4),
        TextureFormat::R8_UNORM | TextureFormat::L8_UNORM => (DXGI_FORMAT_R8_UNORM, None, 1),
        TextureFormat::R16G16B16A16_FLOAT => (DXGI_FORMAT_R16G16B16A16_FLOAT, None, 8),
        _ => return Ok(Decoded2dTex::UnsupportedFormat(tex.format_raw)),
    };

    let mut expanded_mips: Vec<Vec<u8>> = Vec::with_capacity(if is_a8 {
        usize::from(tex.mip_levels)
    } else {
        0
    });
    let mut subresources = Vec::with_capacity(usize::from(tex.mip_levels));
    let mut tex_gpu_bytes = 0usize;
    for mip in 0..tex.mip_levels {
        let Some(slice) = tex.slice0(mip) else {
            break;
        };
        let w = u32::from(slice.width).max(1);
        let h = u32::from(slice.height).max(1);
        if is_a8 {
            let src_len = (w * h) as usize;
            let Some(src) = tex.data.get(slice.start..slice.start + src_len) else {
                break;
            };
            let mut bgra = Vec::with_capacity(src_len * 4);
            for &a in src {
                bgra.extend_from_slice(&[a, a, a, a]);
            }
            tex_gpu_bytes += bgra.len();
            let ptr = bgra.as_ptr().cast::<c_void>();
            expanded_mips.push(bgra);
            subresources.push(D3D11_SUBRESOURCE_DATA {
                pSysMem: ptr,
                SysMemPitch: w * 4,
                SysMemSlicePitch: 0,
            });
            continue;
        }
        let (row_pitch, expected_len) = if let Some(blk) = bc_block_bytes {
            let rp = w.div_ceil(4) * blk;
            let rows = h.div_ceil(4);
            (rp, (rp * rows) as usize)
        } else {
            let rp = w * pixel_bytes;
            (rp, (rp * h) as usize)
        };
        if tex
            .data
            .get(slice.start..slice.start + expected_len)
            .is_none()
        {
            break;
        }
        tex_gpu_bytes += expected_len;
        subresources.push(D3D11_SUBRESOURCE_DATA {
            // SAFETY: The range check above covers the entire mip starting at slice.start in this texture allocation.
            pSysMem: unsafe { tex.data.as_ptr().add(slice.start).cast::<c_void>() },
            SysMemPitch: row_pitch,
            SysMemSlicePitch: 0,
        });
    }

    if subresources.is_empty() {
        return Ok(Decoded2dTex::EmptyMip0);
    }

    let srv = create_2d_srv(
        device,
        dxgi_fmt,
        u32::from(tex.width).max(1),
        u32::from(tex.height).max(1),
        &subresources,
    )
    .with_context(|| format!("Uploading TEX {tex_path} ({fmt:?})"))?;
    Ok(Decoded2dTex::Created {
        srv,
        gpu_bytes: tex_gpu_bytes,
    })
}

fn create_cubemap_views_from_bytes(
    device: &ID3D11Device,
    tex_path: &str,
    bytes: &[u8],
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing cubemap TEX {tex_path}"))?;
    if tex.layers() != 6 {
        bail!(
            "Expected 6-layer cubemap in {tex_path}, got {}",
            tex.layers()
        );
    }

    let (dxgi_fmt, bc_block_bytes, pixel_bytes) = match tex.format() {
        Some(TextureFormat::BC7_UNORM) => (DXGI_FORMAT_BC7_UNORM, Some(16u32), 0u32),
        Some(TextureFormat::BC1_UNORM) => (DXGI_FORMAT_BC1_UNORM, Some(8), 0),
        Some(TextureFormat::BC2_UNORM) => (DXGI_FORMAT_BC2_UNORM, Some(16), 0),
        Some(TextureFormat::BC3_UNORM) => (DXGI_FORMAT_BC3_UNORM, Some(16), 0),
        Some(TextureFormat::BC6H_SF16) => (DXGI_FORMAT_BC6H_SF16, Some(16), 0),
        Some(TextureFormat::B8G8R8A8_UNORM) => (DXGI_FORMAT_B8G8R8A8_UNORM, None, 4),
        Some(TextureFormat::R16G16B16A16_FLOAT) => (DXGI_FORMAT_R16G16B16A16_FLOAT, None, 8),
        _ => bail!(
            "Unsupported cubemap TEX format 0x{:X} in {tex_path}",
            tex.format_raw
        ),
    };

    struct MipMeta {
        start: usize,
        row_pitch: u32,
        face_bytes: usize,
    }

    let mut mips = Vec::with_capacity(usize::from(tex.mip_levels));
    for mip in 0..tex.mip_levels {
        let Some(slice) = tex.slice0(mip) else {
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
                // SAFETY: Only mips with all six faces within tex.data were retained, and face is in 0..6.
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
    // SAFETY: The array contains one checked byte range per face and mip; tex.data outlives CreateTexture2D.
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
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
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
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&cube_desc), Some(&mut cube_srv))?;
    }

    Ok((
        array_srv
            .ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap array) returned null"))?,
        cube_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap) returned null"))?,
    ))
}

pub fn load_cubemap_array_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    tex_path: &str,
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    let bytes = assets
        .read_uncached(tex_path)
        .with_context(|| format!("Reading cubemap TEX {tex_path}"))?;
    create_cubemap_views_from_bytes(device, tex_path, &bytes)
}

/// Builds a multi-probe `TextureCubeArray` + primary `TextureCube` via retail `CopyEnvLocation.shcd`.
pub fn load_multi_cubemap_array_srv(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    paths: &[String],
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    let loaded: Vec<Option<CubeViews>> = if paths.len() <= 1 {
        paths
            .iter()
            .map(|path| match load_cubemap_array_srv(device, assets, path) {
                Ok(views) => Some(views),
                Err(err) => {
                    eprintln!("[renderer] warning: skipping cubemap {path}: {err:#}");
                    None
                }
            })
            .collect()
    } else {
        let fast = assets.fast_sqpack();
        let results: Vec<Result<CubeViews>> = std::thread::scope(|s| {
            let handles: Vec<_> = paths
                .iter()
                .map(|path| {
                    let fast_ref = &fast;
                    s.spawn(move || -> Result<CubeViews> {
                        let mut pool = fast_ref.new_reader_pool();
                        let norm = crate::assets::normalize_path(path);
                        let bytes = fast_ref
                            .read_with_pool(&norm, &mut pool)
                            .with_context(|| format!("Reading cubemap TEX {path}"))?;
                        create_cubemap_views_from_bytes(device, path, &bytes)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(anyhow!("cubemap worker panicked")))
                })
                .collect()
        });
        paths
            .iter()
            .zip(results)
            .map(|(path, res)| match res {
                Ok(views) => Some(views),
                Err(err) => {
                    eprintln!("[renderer] warning: skipping cubemap {path}: {err:#}");
                    None
                }
            })
            .collect()
    };
    assemble_cube_views(device, ctx, assets, linear_clamp, loaded)
}

type CubeViews = (ID3D11ShaderResourceView, ID3D11ShaderResourceView);

fn assemble_cube_views(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    loaded: Vec<Option<CubeViews>>,
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    let first_index = loaded.iter().position(Option::is_some);
    let plan = EnvSlicePlan::from_loaded(loaded.iter().map(Option::is_some));
    let path_count = loaded.len();
    let mut valid = loaded.into_iter().flatten();
    let Some((primary_array, primary_cube)) = valid.next() else {
        let (array, cube) = create_black_cube_array_srv(device)?;
        return Ok((array, cube, plan));
    };
    let mut cubes = vec![primary_cube.clone()];
    cubes.extend(valid.map(|(_, cube)| cube));
    if cubes.len() == 1 {
        return Ok((primary_array, primary_cube, plan));
    }
    match pack_cube_array(device, ctx, assets, linear_clamp, &cubes) {
        Ok(array) => Ok((array, primary_cube, plan)),
        Err(err) => {
            eprintln!("[renderer] warning: cubemap array unavailable, using primary map: {err:#}");
            let primary_plan =
                EnvSlicePlan::from_loaded((0..path_count).map(|i| Some(i) == first_index));
            Ok((primary_array, primary_cube, primary_plan))
        }
    }
}

#[cfg(test)]
#[path = "reflection_tests.rs"]
mod reflection_tests;

fn pack_cube_array(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    cube_srvs: &[ID3D11ShaderResourceView],
) -> Result<ID3D11ShaderResourceView> {
    let shcd_bytes = assets
        .read_bytes("shader/sm5/compute/CopyEnvLocation.shcd")
        .context("Missing shader/sm5/compute/CopyEnvLocation.shcd")?;
    let prog = ShcdProgram::parse("shader/sm5/compute/CopyEnvLocation.shcd", &shcd_bytes)?;
    let mut cs: Option<ID3D11ComputeShader> = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device.CreateComputeShader(&prog.bytecode, None, Some(&mut cs))?;
    }
    let cs = cs.ok_or_else(|| anyhow!("CreateComputeShader (CopyEnvLocation) returned null"))?;

    const CUBE_SIZE: u32 = 128;
    const MIP_LEVELS: u32 = 8;
    let cube_count = cube_srvs.len() as u32;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: CUBE_SIZE,
        Height: CUBE_SIZE,
        MipLevels: MIP_LEVELS,
        ArraySize: 6 * cube_count,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
    };
    let mut array_tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut array_tex))?;
    }
    let array_tex = array_tex.ok_or_else(|| anyhow!("CreateTexture2D (multi cube array) null"))?;
    let cb_param = create_dynamic_cb(device, 16)?;

    let empty_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
    let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
    for mip in 0..MIP_LEVELS {
        let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2DARRAY,
            ..Default::default()
        };
        uav_desc.Anonymous.Texture2DArray.MipSlice = mip;
        uav_desc.Anonymous.Texture2DArray.FirstArraySlice = 0;
        uav_desc.Anonymous.Texture2DArray.ArraySize = 6 * cube_count;
        let mut uav = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateUnorderedAccessView(&array_tex, Some(&uav_desc), Some(&mut uav))?;
        }
        let uav = uav.ok_or_else(|| anyhow!("CreateUnorderedAccessView (CopyEnvLocation) null"))?;
        // SAFETY: The single UAV argument matches the explicit view count of one and lives for the binding call.
        unsafe {
            ctx.CSSetUnorderedAccessViews(2, 1, Some(&Some(uav)), None);
        }
        for (ci, src_cube) in cube_srvs.iter().enumerate() {
            let params: [u32; 4] = [(ci as u32) * 6, 0, 6, mip];
            update_dynamic_buffer(ctx, &cb_param, bytemuck::cast_slice(&params))?;
            // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
            unsafe {
                ctx.CSSetShader(&cs, None);
                ctx.CSSetConstantBuffers(0, Some(&[Some(cb_param.clone())]));
                ctx.CSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.CSSetShaderResources(0, Some(&[Some(src_cube.clone())]));
                ctx.Dispatch(6, 1, 1);
                ctx.CSSetShaderResources(0, Some(&empty_srv));
            }
        }
        // SAFETY: The single UAV argument matches the explicit view count of one and lives for the binding call.
        unsafe {
            ctx.CSSetUnorderedAccessViews(2, 1, Some(empty_uav.as_ptr()), None);
        }
    }
    // SAFETY: The context accepts a null shader to release the prior compute-stage binding.
    unsafe {
        ctx.CSSetShader(None, None);
    }

    let mut arr_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    arr_srv_desc.Anonymous.TextureCubeArray.MipLevels = MIP_LEVELS;
    arr_srv_desc.Anonymous.TextureCubeArray.NumCubes = cube_count;
    let mut array_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&array_tex, Some(&arr_srv_desc), Some(&mut array_srv))?;
    }

    array_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (multi cube array) null"))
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

pub const BLUE_NOISE_PATHS: [&str; 16] = [
    "common/graphics/texture/-bn_64_00.tex",
    "common/graphics/texture/-bn_64_01.tex",
    "common/graphics/texture/-bn_64_02.tex",
    "common/graphics/texture/-bn_64_03.tex",
    "common/graphics/texture/-bn_64_04.tex",
    "common/graphics/texture/-bn_64_05.tex",
    "common/graphics/texture/-bn_64_06.tex",
    "common/graphics/texture/-bn_64_07.tex",
    "common/graphics/texture/-bn_64_08.tex",
    "common/graphics/texture/-bn_64_09.tex",
    "common/graphics/texture/-bn_64_10.tex",
    "common/graphics/texture/-bn_64_11.tex",
    "common/graphics/texture/-bn_64_12.tex",
    "common/graphics/texture/-bn_64_13.tex",
    "common/graphics/texture/-bn_64_14.tex",
    "common/graphics/texture/-bn_64_15.tex",
];

/// RenderManager registers these shared detail arrays for BG shaders at 0x1402787d9.
/// TEX groups layers by mip, while D3D11 groups mips by layer.
fn create_detail_array_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing detail texture {path}"))?;
    if tex.format() != Some(TextureFormat::BC1_UNORM)
        || !tex
            .attribute
            .contains(TextureAttribute::TEXTURE_TYPE2_D_ARRAY)
        || tex.layers() < 2
        || tex.mip_levels == 0
    {
        bail!("Expected a BC1 texture array with mip levels in {path}");
    }

    let mip_count = usize::from(tex.mip_levels);
    let layer_count = usize::from(tex.layers());
    let mut init = vec![D3D11_SUBRESOURCE_DATA::default(); mip_count * layer_count];
    for mip in 0..tex.mip_levels {
        let slice = tex
            .slice0(mip)
            .with_context(|| format!("Missing mip {mip} in {path}"))?;
        let row_pitch = u32::from(slice.width).div_ceil(4) * 8;
        let layer_size = (row_pitch * u32::from(slice.height).div_ceil(4)) as usize;
        let mip_data = tex
            .data
            .get(slice.start..slice.end)
            .and_then(|data| data.get(..layer_size * layer_count))
            .with_context(|| format!("Truncated mip {mip} in {path}"))?;
        for (layer, data) in mip_data.chunks_exact(layer_size).enumerate() {
            init[layer * mip_count + usize::from(mip)] = D3D11_SUBRESOURCE_DATA {
                pSysMem: data.as_ptr().cast(),
                SysMemPitch: row_pitch,
                SysMemSlicePitch: 0,
            };
        }
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: u32::from(tex.width),
        Height: u32::from(tex.height),
        MipLevels: u32::from(tex.mip_levels),
        ArraySize: u32::from(tex.layers()),
        Format: DXGI_FORMAT_BC1_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut srv) = (None, None);
    // SAFETY: Every mip and layer references a complete byte range in the live TEX data.
    // D3D11 infers a Texture2DArray view of the whole immutable array from its descriptor.
    unsafe {
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut texture))?;
        device.CreateShaderResourceView(
            &texture.context("Missing detail texture")?,
            None,
            Some(&mut srv),
        )?;
    }
    srv.context("Missing detail texture array view")
}

#[cfg(test)]
fn load_detail_array(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets.read_uncached(path)?;
    create_detail_array_from_bytes(device, path, &bytes)
}

#[cfg(test)]
#[path = "detail_arrays_tests.rs"]
mod detail_arrays_tests;

const DETAIL_NORMAL_PATH: &str = "bgcommon/nature/detail/texture/detail_n_array.tex";
const DETAIL_COLOR_PATH: &str = "bgcommon/nature/detail/texture/detail_d_array.tex";

pub struct SystemTextures {
    pub detail_normal: ID3D11ShaderResourceView,
    pub detail_color: ID3D11ShaderResourceView,
    pub caustics_3d: ID3D11ShaderResourceView,
    pub caustics02: ID3D11ShaderResourceView,
    pub fresnel: ID3D11ShaderResourceView,
    pub distortion: ID3D11ShaderResourceView,
    pub noise: ID3D11ShaderResourceView,
    pub omni_shadow_index_cube: ID3D11ShaderResourceView,
    pub sss_kernel: ID3D11ShaderResourceView,
    pub dither: ID3D11ShaderResourceView,
    #[expect(
        dead_code,
        reason = "remediation: the legacy single-noise view aliases the first entry in the frame sequence"
    )]
    pub blue_noise_64: ID3D11ShaderResourceView,
    pub blue_noise_seq: [ID3D11ShaderResourceView; 16],
}

impl SystemTextures {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut super::GpuCache,
    ) -> Result<Self> {
        // Prefetch all 2D system + blue-noise textures in parallel, while concurrently building
        // the 4 special-dimension system textures (2 detail arrays, 1 3D caustics, 1 B4G4R4A4 cube).
        let fast = assets.fast_sqpack();
        let (detail_normal, detail_color, caustics_3d, omni_shadow_index_cube) =
            std::thread::scope(|s| -> Result<_> {
                let f = &fast;
                let t_dn = s.spawn(move || -> Result<ID3D11ShaderResourceView> {
                    let mut pool = f.new_reader_pool();
                    let bytes = f.read_with_pool(DETAIL_NORMAL_PATH, &mut pool)?;
                    create_detail_array_from_bytes(device, DETAIL_NORMAL_PATH, &bytes)
                });
                let t_dc = s.spawn(move || -> Result<ID3D11ShaderResourceView> {
                    let mut pool = f.new_reader_pool();
                    let bytes = f.read_with_pool(DETAIL_COLOR_PATH, &mut pool)?;
                    create_detail_array_from_bytes(device, DETAIL_COLOR_PATH, &bytes)
                });
                let t_c3d = s.spawn(move || -> Result<ID3D11ShaderResourceView> {
                    let mut pool = f.new_reader_pool();
                    let bytes = f
                        .read_with_pool(SYSTEM_TEXTURE_PATHS[0], &mut pool)
                        .with_context(|| {
                            format!("Reading 3D texture {}", SYSTEM_TEXTURE_PATHS[0])
                        })?;
                    create_3d_tex_from_bytes(device, SYSTEM_TEXTURE_PATHS[0], &bytes)
                });
                let t_omni = s.spawn(move || -> Result<ID3D11ShaderResourceView> {
                    let mut pool = f.new_reader_pool();
                    let bytes = f
                        .read_with_pool(SYSTEM_TEXTURE_PATHS[5], &mut pool)
                        .with_context(|| {
                            format!("Reading cubemap texture {}", SYSTEM_TEXTURE_PATHS[5])
                        })?;
                    create_b4g4r4a4_cubemap_from_bytes(device, SYSTEM_TEXTURE_PATHS[5], &bytes)
                });

                let mut tex_2d_paths = Vec::with_capacity(22);
                tex_2d_paths.extend(BLUE_NOISE_PATHS.iter().map(|&p| p.to_string()));
                for idx in [1usize, 2, 3, 4, 6, 7] {
                    tex_2d_paths.push(SYSTEM_TEXTURE_PATHS[idx].to_string());
                }
                gpu.prefetch_textures(device, assets, &tex_2d_paths)?;

                let join = |h: std::thread::ScopedJoinHandle<
                    '_,
                    Result<ID3D11ShaderResourceView>,
                >|
                 -> Result<ID3D11ShaderResourceView> {
                    h.join()
                        .map_err(|_| anyhow!("system texture worker panicked"))?
                };
                Ok((join(t_dn)?, join(t_dc)?, join(t_c3d)?, join(t_omni)?))
            })?;

        let mut bn_vec = Vec::with_capacity(16);
        for path in BLUE_NOISE_PATHS {
            bn_vec.push(gpu.get_or_load_texture(device, assets, path)?);
        }
        let blue_noise_seq: [ID3D11ShaderResourceView; 16] = bn_vec
            .try_into()
            .map_err(|_| anyhow!("Failed collecting 16 blue noise SRVs"))?;
        let blue_noise_64 = blue_noise_seq[0].clone();
        Ok(Self {
            detail_normal,
            detail_color,
            caustics_3d,
            caustics02: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[1])?,
            fresnel: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[2])?,
            distortion: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[3])?,
            noise: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[4])?,
            omni_shadow_index_cube,
            sss_kernel: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[6])?,
            dither: gpu.get_or_load_texture(device, assets, SYSTEM_TEXTURE_PATHS[7])?,
            blue_noise_64,
            blue_noise_seq,
        })
    }

    pub fn blue_noise_for_frame(&self, frame_index: u32) -> &ID3D11ShaderResourceView {
        &self.blue_noise_seq[(frame_index as usize) & 15]
    }
}

fn create_3d_tex_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Failed to parse 3D texture {path}"))?;
    let w = tex.width as u32;
    let h = tex.height as u32;
    let d = tex.depth.max(1) as u32;
    let slice0 = tex
        .slice0(0)
        .ok_or_else(|| anyhow!("Missing mip 0 in 3D texture {path}"))?;
    let (dxgi, bpp) = match tex.format() {
        Some(TextureFormat::L8_UNORM | TextureFormat::A8_UNORM) => (DXGI_FORMAT_R8_UNORM, 1usize),
        Some(TextureFormat::B8G8R8A8_UNORM) => (DXGI_FORMAT_B8G8R8A8_UNORM, 4usize),
        _ => bail!(
            "Unsupported 3D texture format 0x{:X} in {path}",
            tex.format_raw
        ),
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
    // SAFETY: The checked payload holds depth slices of slice_pitch bytes and stays live for creation.
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut t3d))?;
    }
    let t3d = t3d.ok_or_else(|| anyhow!("CreateTexture3D returned null for {path}"))?;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&t3d, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView failed for {path}"))
}

fn create_b4g4r4a4_cubemap_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Failed to parse cubemap {path}"))?;
    if tex.format() != Some(TextureFormat::B4G4R4A4_UNORM) {
        bail!(
            "Expected B4G4R4A4_UNORM in {path}, got 0x{:X}",
            tex.format_raw
        );
    }
    let w = tex.width as usize;
    let h = tex.height as usize;
    let slice0 = tex
        .slice0(0)
        .ok_or_else(|| anyhow!("Missing mip 0 in cubemap {path}"))?;
    let face_src_bytes = w * h * 2;
    if slice0.start + face_src_bytes * 6 > tex.data.len() {
        bail!("Truncated 6-face cubemap payload in {path}");
    }

    // Little-endian u16 B4G4R4A4: bits [0..4]=B, [4..8]=G, [8..12]=R, [12..16]=A
    let mut unpacked = vec![vec![0u8; w * h * 4]; 6];
    for (face, dst) in unpacked.iter_mut().enumerate() {
        let src = &tex.data
            [slice0.start + face * face_src_bytes..slice0.start + (face + 1) * face_src_bytes];
        for (px, chunk) in src.chunks_exact(2).enumerate() {
            let v = u16::from_le_bytes([chunk[0], chunk[1]]);
            let o = px * 4;
            dst[o] = ((v & 0xF) * 17) as u8;
            dst[o + 1] = (((v >> 4) & 0xF) * 17) as u8;
            dst[o + 2] = (((v >> 8) & 0xF) * 17) as u8;
            dst[o + 3] = (((v >> 12) & 0xF) * 17) as u8;
        }
    }

    let subresources: [D3D11_SUBRESOURCE_DATA; 6] =
        std::array::from_fn(|face| D3D11_SUBRESOURCE_DATA {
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
    // SAFETY: All six subresources point into live unpacked RGBA vectors sized to a full face.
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
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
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
    // SAFETY: ByteWidth describes the initialized bytes borrowed by the subresource for this call.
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
    // SAFETY: Callers keep each mip allocation alive and provide one descriptor per complete mip.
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
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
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
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut samp))?;
    }
    samp.ok_or_else(|| anyhow!("CreateSamplerState returned null"))
}
