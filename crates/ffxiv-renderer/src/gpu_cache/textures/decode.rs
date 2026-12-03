use anyhow::{Context, Result, anyhow, bail};
use physis::tex::{TextureAttribute, TextureFormat};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_BC1_UNORM,
    DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC4_UNORM, DXGI_FORMAT_BC5_UNORM,
    DXGI_FORMAT_BC6H_SF16, DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use crate::assets::tex::RawTex;

pub(in crate::gpu_cache) enum Decoded2dTex {
    Created {
        srv: ID3D11ShaderResourceView,
        gpu_bytes: usize,
    },
    UnsupportedFormat(u32),
    EmptyMip0,
}

pub(super) enum MipPayload<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
}

impl MipPayload<'_> {
    pub(super) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(v) => v,
        }
    }
}

pub(super) struct Parsed2dMip<'a> {
    pub payload: MipPayload<'a>,
    pub row_pitch: u32,
}

pub(super) enum Decoded2dLayout<'a> {
    Ready {
        dxgi_fmt: DXGI_FORMAT,
        width: u32,
        height: u32,
        fmt: TextureFormat,
        mips: Vec<Parsed2dMip<'a>>,
        gpu_bytes: usize,
    },
    UnsupportedFormat(u32),
    EmptyMip0,
}

pub(super) fn decode_2d_tex<'a>(tex_path: &str, bytes: &'a [u8]) -> Result<Decoded2dLayout<'a>> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing TEX {tex_path}"))?;
    let Some(fmt) = tex.format() else {
        return Ok(Decoded2dLayout::UnsupportedFormat(tex.format_raw));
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
        _ => return Ok(Decoded2dLayout::UnsupportedFormat(tex.format_raw)),
    };

    let mut mips = Vec::with_capacity(usize::from(tex.mip_levels));
    let mut gpu_bytes = 0usize;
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
            gpu_bytes += bgra.len();
            mips.push(Parsed2dMip {
                payload: MipPayload::Owned(bgra),
                row_pitch: w * 4,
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
        let Some(data) = tex.data.get(slice.start..slice.start + expected_len) else {
            break;
        };
        gpu_bytes += expected_len;
        mips.push(Parsed2dMip {
            payload: MipPayload::Borrowed(data),
            row_pitch,
        });
    }

    if mips.is_empty() {
        return Ok(Decoded2dLayout::EmptyMip0);
    }

    Ok(Decoded2dLayout::Ready {
        dxgi_fmt,
        width: u32::from(tex.width).max(1),
        height: u32::from(tex.height).max(1),
        fmt,
        mips,
        gpu_bytes,
    })
}

pub(super) struct ParsedCubeLayout<'a> {
    pub dxgi_fmt: DXGI_FORMAT,
    pub width: u32,
    pub height: u32,
    pub valid_mips: usize,
    pub faces: Vec<(&'a [u8], u32)>,
}

pub(super) fn decode_cubemap_tex<'a>(
    tex_path: &str,
    bytes: &'a [u8],
) -> Result<ParsedCubeLayout<'a>> {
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
    let mut faces = vec![(&[][..], 0u32); 6 * valid_mips];
    for (mip_idx, meta) in mips.iter().enumerate() {
        for face in 0..6usize {
            let offset = meta.start + face * meta.face_bytes;
            // D3D11 subresource order for Texture2DArray/TextureCube: D3D11CalcSubresource(mip, face, mipLevels)
            faces[face * valid_mips + mip_idx] =
                (&tex.data[offset..offset + meta.face_bytes], meta.row_pitch);
        }
    }

    Ok(ParsedCubeLayout {
        dxgi_fmt,
        width: u32::from(tex.width).max(1),
        height: u32::from(tex.height).max(1),
        valid_mips,
        faces,
    })
}

pub(super) struct ParsedDetailArray<'a> {
    pub width: u32,
    pub height: u32,
    pub mip_count: u32,
    pub layer_count: u32,
    pub subresources: Vec<(&'a [u8], u32)>,
}

/// TEX groups layers by mip, while D3D11 groups mips by layer.
pub(super) fn decode_detail_array<'a>(
    path: &str,
    bytes: &'a [u8],
) -> Result<ParsedDetailArray<'a>> {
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
    let mut subresources = vec![(&[][..], 0u32); mip_count * layer_count];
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
            subresources[layer * mip_count + usize::from(mip)] = (data, row_pitch);
        }
    }

    Ok(ParsedDetailArray {
        width: u32::from(tex.width),
        height: u32::from(tex.height),
        mip_count: u32::from(tex.mip_levels),
        layer_count: u32::from(tex.layers()),
        subresources,
    })
}

pub(super) struct Parsed3dTex<'a> {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub dxgi_fmt: DXGI_FORMAT,
    pub row_pitch: u32,
    pub slice_pitch: u32,
    pub payload: &'a [u8],
}

pub(super) fn decode_3d_tex<'a>(path: &str, bytes: &'a [u8]) -> Result<Parsed3dTex<'a>> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Failed to parse 3D texture {path}"))?;
    let w = tex.width as u32;
    let h = tex.height as u32;
    let d = tex.depth.max(1) as u32;
    let slice0 = tex
        .slice0(0)
        .ok_or_else(|| anyhow!("Missing mip 0 in 3D texture {path}"))?;
    let (dxgi_fmt, bpp) = match tex.format() {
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

    Ok(Parsed3dTex {
        width: w,
        height: h,
        depth: d,
        dxgi_fmt,
        row_pitch: row_pitch as u32,
        slice_pitch: slice_pitch as u32,
        payload,
    })
}

pub(super) struct UnpackedCubeFaces {
    pub width: u32,
    pub height: u32,
    pub faces: Vec<Vec<u8>>,
}

pub(super) fn decode_b4g4r4a4_cubemap(path: &str, bytes: &[u8]) -> Result<UnpackedCubeFaces> {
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

    Ok(UnpackedCubeFaces {
        width: w as u32,
        height: h as u32,
        faces: unpacked,
    })
}
