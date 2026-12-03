use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURECUBE,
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
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_BC1_UNORM, DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;

use super::cubemap::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
use super::decode::{
    Decoded2dLayout, Decoded2dTex, decode_2d_tex, decode_3d_tex, decode_b4g4r4a4_cubemap,
    decode_detail_array,
};

pub(super) const DETAIL_NORMAL_PATH: &str = "bgcommon/nature/detail/texture/detail_n_array.tex";
pub(super) const DETAIL_COLOR_PATH: &str = "bgcommon/nature/detail/texture/detail_d_array.tex";

pub(in crate::gpu_cache) fn create_2d_tex_from_bytes(
    device: &ID3D11Device,
    tex_path: &str,
    bytes: &[u8],
) -> Result<Decoded2dTex> {
    let (dxgi_fmt, width, height, fmt, mips, gpu_bytes) = match decode_2d_tex(tex_path, bytes)? {
        Decoded2dLayout::Ready {
            dxgi_fmt,
            width,
            height,
            fmt,
            mips,
            gpu_bytes,
        } => (dxgi_fmt, width, height, fmt, mips, gpu_bytes),
        Decoded2dLayout::UnsupportedFormat(raw) => return Ok(Decoded2dTex::UnsupportedFormat(raw)),
        Decoded2dLayout::EmptyMip0 => return Ok(Decoded2dTex::EmptyMip0),
    };

    let subresources: Vec<D3D11_SUBRESOURCE_DATA> = mips
        .iter()
        .map(|m| D3D11_SUBRESOURCE_DATA {
            pSysMem: m.payload.as_slice().as_ptr().cast(),
            SysMemPitch: m.row_pitch,
            SysMemSlicePitch: 0,
        })
        .collect();

    let srv = create_2d_srv(device, dxgi_fmt, width, height, &subresources)
        .with_context(|| format!("Uploading TEX {tex_path} ({fmt:?})"))?;
    Ok(Decoded2dTex::Created { srv, gpu_bytes })
}

/// RenderManager registers these shared detail arrays for BG shaders at 0x1402787d9.
/// TEX groups layers by mip, while D3D11 groups mips by layer.
fn create_detail_array_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let parsed = decode_detail_array(path, bytes)?;
    let init: Vec<D3D11_SUBRESOURCE_DATA> = parsed
        .subresources
        .iter()
        .map(|&(data, row_pitch)| D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: row_pitch,
            SysMemSlicePitch: 0,
        })
        .collect();

    let desc = D3D11_TEXTURE2D_DESC {
        Width: parsed.width,
        Height: parsed.height,
        MipLevels: parsed.mip_count,
        ArraySize: parsed.layer_count,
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
pub(super) fn load_detail_array(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets.read_uncached(path)?;
    create_detail_array_from_bytes(device, path, &bytes)
}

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
    pub blue_noise_64: ID3D11ShaderResourceView,
    pub blue_noise_seq: [ID3D11ShaderResourceView; 16],
}

impl SystemTextures {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut super::super::GpuCache,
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
    let parsed = decode_3d_tex(path, bytes)?;
    let desc = D3D11_TEXTURE3D_DESC {
        Width: parsed.width,
        Height: parsed.height,
        Depth: parsed.depth,
        MipLevels: 1,
        Format: parsed.dxgi_fmt,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: parsed.payload.as_ptr().cast(),
        SysMemPitch: parsed.row_pitch,
        SysMemSlicePitch: parsed.slice_pitch,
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
    let unpacked = decode_b4g4r4a4_cubemap(path, bytes)?;
    let subresources: [D3D11_SUBRESOURCE_DATA; 6] =
        std::array::from_fn(|face| D3D11_SUBRESOURCE_DATA {
            pSysMem: unpacked.faces[face].as_ptr().cast(),
            SysMemPitch: unpacked.width * 4,
            SysMemSlicePitch: 0,
        });
    let desc = D3D11_TEXTURE2D_DESC {
        Width: unpacked.width,
        Height: unpacked.height,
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
    max_anisotropy: u32,
) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_ANISOTROPIC,
        AddressU: decode_address_mode(u_mode),
        AddressV: decode_address_mode(v_mode),
        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
        MipLODBias: -0.25,
        MaxAnisotropy: max_anisotropy.clamp(1, 16),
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
