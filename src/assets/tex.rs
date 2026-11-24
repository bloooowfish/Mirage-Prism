use anyhow::{Result, bail};
use physis::tex::{Texture, TextureAttribute, TextureFormat};
use physis::{Platform, ReadableFile};

use crate::assets::{read_u16, read_u32};

/// Zero-copy FFXIV `.tex` header + payload view.
pub struct RawTex<'a> {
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

pub struct RawTexSlice {
    pub start: usize,
    pub end: usize,
    pub width: u16,
    pub height: u16,
}

impl<'a> RawTex<'a> {
    const HEADER_SIZE: usize = 80;

    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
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

    pub fn format(&self) -> Option<TextureFormat> {
        Some(match self.format_raw {
            0x1130 => TextureFormat::L8_UNORM,
            0x1131 => TextureFormat::A8_UNORM,
            0x1132 => TextureFormat::R8_UNORM,
            0x1440 => TextureFormat::B4G4R4A4_UNORM,
            0x1441 => TextureFormat::B5G5R5A1_UNORM,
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

    pub fn layers(&self) -> u8 {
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

    pub fn slice0(&self, level: u8) -> Option<RawTexSlice> {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedRgba8 {
    pub width: u32,
    pub height: u32,
    pub premul_rgba: Vec<u8>,
}

fn premul_channel(c: u8, a: u8) -> u8 {
    ((u16::from(c) * u16::from(a) + 127) / 255) as u8
}

fn premul_pixel(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    [
        premul_channel(r, a),
        premul_channel(g, a),
        premul_channel(b, a),
        a,
    ]
}

fn rgb565_to_rgb8(c: u16) -> [u8; 3] {
    let r5 = ((c >> 11) & 0x1F) as u8;
    let g6 = ((c >> 5) & 0x3F) as u8;
    let b5 = (c & 0x1F) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

fn bc1_palette(c0: u16, c1: u16, allow_transparent: bool) -> [[u8; 4]; 4] {
    let [r0, g0, b0] = rgb565_to_rgb8(c0);
    let [r1, g1, b1] = rgb565_to_rgb8(c1);
    let p0 = [r0, g0, b0, 255];
    let p1 = [r1, g1, b1, 255];
    if !allow_transparent || c0 > c1 {
        let p2 = [
            ((2 * u16::from(r0) + u16::from(r1) + 1) / 3) as u8,
            ((2 * u16::from(g0) + u16::from(g1) + 1) / 3) as u8,
            ((2 * u16::from(b0) + u16::from(b1) + 1) / 3) as u8,
            255,
        ];
        let p3 = [
            ((u16::from(r0) + 2 * u16::from(r1) + 1) / 3) as u8,
            ((u16::from(g0) + 2 * u16::from(g1) + 1) / 3) as u8,
            ((u16::from(b0) + 2 * u16::from(b1) + 1) / 3) as u8,
            255,
        ];
        [p0, p1, p2, p3]
    } else {
        let p2 = [
            ((u16::from(r0) + u16::from(r1)) / 2) as u8,
            ((u16::from(g0) + u16::from(g1)) / 2) as u8,
            ((u16::from(b0) + u16::from(b1)) / 2) as u8,
            255,
        ];
        [p0, p1, p2, [0, 0, 0, 0]]
    }
}

fn decode_bc1_premul(src: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    let bx_cnt = w.div_ceil(4);
    let by_cnt = h.div_ceil(4);
    if src.len() < bx_cnt * by_cnt * 8 {
        bail!("BC1 payload too short");
    }
    let mut out = vec![0u8; w * h * 4];
    for by in 0..by_cnt {
        for bx in 0..bx_cnt {
            let block = &src[(by * bx_cnt + bx) * 8..][..8];
            let c0 = u16::from_le_bytes([block[0], block[1]]);
            let c1 = u16::from_le_bytes([block[2], block[3]]);
            let lut = bc1_palette(c0, c1, true);
            let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= h {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= w {
                        continue;
                    }
                    let idx = ((bits >> (2 * (py * 4 + px))) & 0x3) as usize;
                    let off = (y * w + x) * 4;
                    out[off..off + 4].copy_from_slice(&lut[idx]);
                }
            }
        }
    }
    Ok(out)
}

fn bc3_alpha_lut(a0: u8, a1: u8) -> [u8; 8] {
    let mut lut = [0u8; 8];
    lut[0] = a0;
    lut[1] = a1;
    if a0 > a1 {
        for k in 1..=6u16 {
            lut[(k + 1) as usize] = (((7 - k) * u16::from(a0) + k * u16::from(a1) + 3) / 7) as u8;
        }
    } else {
        for k in 1..=4u16 {
            lut[(k + 1) as usize] = (((5 - k) * u16::from(a0) + k * u16::from(a1) + 2) / 5) as u8;
        }
        lut[6] = 0;
        lut[7] = 255;
    }
    lut
}

fn decode_bc3_premul(src: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    let bx_cnt = w.div_ceil(4);
    let by_cnt = h.div_ceil(4);
    if src.len() < bx_cnt * by_cnt * 16 {
        bail!("BC3 payload too short");
    }
    let mut out = vec![0u8; w * h * 4];
    for by in 0..by_cnt {
        for bx in 0..bx_cnt {
            let block = &src[(by * bx_cnt + bx) * 16..][..16];
            let alpha_lut = bc3_alpha_lut(block[0], block[1]);
            let alpha_bits = u64::from_le_bytes([
                block[2], block[3], block[4], block[5], block[6], block[7], 0, 0,
            ]);
            let c0 = u16::from_le_bytes([block[8], block[9]]);
            let c1 = u16::from_le_bytes([block[10], block[11]]);
            let color_lut = bc1_palette(c0, c1, false);
            let color_bits = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= h {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= w {
                        continue;
                    }
                    let slot = py * 4 + px;
                    let a = alpha_lut[((alpha_bits >> (3 * slot)) & 0x7) as usize];
                    let c = color_lut[((color_bits >> (2 * slot)) & 0x3) as usize];
                    let off = (y * w + x) * 4;
                    out[off..off + 4].copy_from_slice(&premul_pixel(c[0], c[1], c[2], a));
                }
            }
        }
    }
    Ok(out)
}

fn decode_via_physis_premul(bytes: &[u8]) -> Result<Vec<u8>> {
    let tex = Texture::from_existing(Platform::Win32, bytes)
        .map_err(|err| anyhow::anyhow!("physis TEX parse failed: {err}"))?;
    let mut decoded = tex
        .decode(0, 0)
        .ok_or_else(|| anyhow::anyhow!("physis TEX decode failed for {:?}", tex.format))?;
    for px in decoded.data.chunks_exact_mut(4) {
        let premul = premul_pixel(px[0], px[1], px[2], px[3]);
        px.copy_from_slice(&premul);
    }
    Ok(decoded.data)
}

fn decode_uncompressed_premul(
    fmt: TextureFormat,
    src: &[u8],
    pixel_count: usize,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(pixel_count * 4);
    match fmt {
        TextureFormat::B8G8R8A8_UNORM => {
            if src.len() < pixel_count * 4 {
                bail!("BGRA8 payload too short");
            }
            for px in src[..pixel_count * 4].chunks_exact(4) {
                out.extend_from_slice(&premul_pixel(px[2], px[1], px[0], px[3]));
            }
        }
        TextureFormat::B8G8R8X8_UNORM => {
            if src.len() < pixel_count * 4 {
                bail!("BGRX8 payload too short");
            }
            for px in src[..pixel_count * 4].chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        TextureFormat::B4G4R4A4_UNORM => {
            if src.len() < pixel_count * 2 {
                bail!("BGRA4444 payload too short");
            }
            for chunk in src[..pixel_count * 2].chunks_exact(2) {
                let packed = u16::from_le_bytes([chunk[0], chunk[1]]);
                let b = ((packed & 0xF) * 17) as u8;
                let g = (((packed >> 4) & 0xF) * 17) as u8;
                let r = (((packed >> 8) & 0xF) * 17) as u8;
                let a = (((packed >> 12) & 0xF) * 17) as u8;
                out.extend_from_slice(&premul_pixel(r, g, b, a));
            }
        }
        TextureFormat::B5G5R5A1_UNORM => {
            if src.len() < pixel_count * 2 {
                bail!("BGRA5551 payload too short");
            }
            for chunk in src[..pixel_count * 2].chunks_exact(2) {
                let packed = u16::from_le_bytes([chunk[0], chunk[1]]);
                let b5 = (packed & 0x1F) as u8;
                let g5 = ((packed >> 5) & 0x1F) as u8;
                let r5 = ((packed >> 10) & 0x1F) as u8;
                let a = if (packed >> 15) != 0 { 255 } else { 0 };
                let r = (r5 << 3) | (r5 >> 2);
                let g = (g5 << 3) | (g5 >> 2);
                let b = (b5 << 3) | (b5 >> 2);
                out.extend_from_slice(&premul_pixel(r, g, b, a));
            }
        }
        TextureFormat::L8_UNORM | TextureFormat::R8_UNORM => {
            if src.len() < pixel_count {
                bail!("L8/R8 payload too short");
            }
            for &v in &src[..pixel_count] {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        TextureFormat::A8_UNORM => {
            if src.len() < pixel_count {
                bail!("A8 payload too short");
            }
            for &a in &src[..pixel_count] {
                out.extend_from_slice(&[a, a, a, a]);
            }
        }
        _ => bail!("Unsupported uncompressed UI TEX format {fmt:?}"),
    }
    Ok(out)
}

/// Decodes mip 0 of a `.tex` payload into premultiplied `RGBA8` ready for `egui` / D3D11 upload.
pub fn decode_tex_mip0_premul_rgba8(bytes: &[u8]) -> Result<DecodedRgba8> {
    let tex = RawTex::parse(bytes)?;
    let fmt = tex
        .format()
        .ok_or_else(|| anyhow::anyhow!("Unsupported TEX format 0x{:X}", tex.format_raw))?;
    let slice = tex
        .slice0(0)
        .ok_or_else(|| anyhow::anyhow!("TEX missing mip 0 slice"))?;
    let src = tex
        .data
        .get(slice.start..slice.end)
        .ok_or_else(|| anyhow::anyhow!("TEX mip 0 slice out of bounds"))?;
    let w = usize::from(slice.width);
    let h = usize::from(slice.height);

    let premul_rgba = match fmt {
        TextureFormat::BC1_UNORM => decode_bc1_premul(src, w, h)?,
        TextureFormat::BC3_UNORM => decode_bc3_premul(src, w, h)?,
        TextureFormat::BC5_UNORM | TextureFormat::BC7_UNORM => decode_via_physis_premul(bytes)?,
        other => decode_uncompressed_premul(other, src, w * h)?,
    };

    Ok(DecodedRgba8 {
        width: u32::from(slice.width),
        height: u32::from(slice.height),
        premul_rgba,
    })
}

/// Bilinear/area box downscale for fitting large `Picture`/`HousingRenovation` artwork into `80x80` slots.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "wired into egui catalog preview/thumbnail uploader in M3"
    )
)]
pub fn downscale_box_premul(src: &DecodedRgba8, dst_w: u32, dst_h: u32) -> DecodedRgba8 {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    for dy in 0..dst_h {
        let y0 = (dy * src.height / dst_h).min(src.height.saturating_sub(1));
        let y1 = (((dy + 1) * src.height).div_ceil(dst_h)).clamp(y0 + 1, src.height);
        for dx in 0..dst_w {
            let x0 = (dx * src.width / dst_w).min(src.width.saturating_sub(1));
            let x1 = (((dx + 1) * src.width).div_ceil(dst_w)).clamp(x0 + 1, src.width);
            let mut acc = [0u32; 4];
            let mut count = 0u32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let off = ((sy * src.width + sx) * 4) as usize;
                    for (c, sum) in acc.iter_mut().enumerate() {
                        *sum += u32::from(src.premul_rgba[off + c]);
                    }
                    count += 1;
                }
            }
            let dst_off = ((dy * dst_w + dx) * 4) as usize;
            let count = count.max(1);
            for c in 0..4 {
                out[dst_off + c] = ((acc[c] + count / 2) / count) as u8;
            }
        }
    }
    DecodedRgba8 {
        width: dst_w,
        height: dst_h,
        premul_rgba: out,
    }
}
