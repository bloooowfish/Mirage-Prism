use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND,
    D3D11_BLEND_DESC, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC,
    D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE3D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11Texture3D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_SAMPLE_DESC,
};

use crate::assets::env::{ColorFilterKey, FogKey};
use crate::assets::shcd::ShcdProgram;
use crate::assets::{FastSqPack, GameAssets, SqPackReaderPool};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::shaders::compile_hlsl;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct BlurStepParam {
    pub step: [f32; 2],
    pub pad: [f32; 2],
}

pub(super) struct ColorFilterDarkBlendCb {
    pub main_matrix: [[f32; 4]; 3],
    pub dark_matrix: [[f32; 4]; 3],
    pub lut_param: [f32; 4],
    pub dark_param: [f32; 4],
}

/// Retail `EnvColorFilterParameters::IsActive` (`0x140086D50`).
pub fn is_color_filter_active(cf: &ColorFilterKey) -> bool {
    const EPS: f32 = 1e-4;
    cf.hue.abs() > EPS
        || cf.saturation.abs() > EPS
        || cf.brightness.abs() > EPS
        || cf.contrast.abs() > EPS
        || cf.strength.abs() > EPS
        || cf.sepia.abs() > EPS
        || cf.grayscale.abs() > EPS
        || cf.negative.abs() > EPS
        || cf.black_point.abs() > EPS
        || (cf.white_point - 1.0).abs() > EPS
        || cf.curve_mid.abs() > EPS
        || cf.curve_s.abs() > EPS
        || cf.dark_saturation.abs() > EPS
        || cf.dark_threshold.abs() > EPS
        || cf.dark_tint_strength.abs() > EPS
}

type Affine4x3 = [[f32; 3]; 4];

fn affine_identity() -> Affine4x3 {
    [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    ]
}

fn mul_affine4x3(a: Affine4x3, b: Affine4x3) -> Affine4x3 {
    let mut out = [[0.0f32; 3]; 4];
    for r in 0..4 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    for c in 0..3 {
        out[3][c] += b[3][c];
    }
    out
}

fn transpose_affine_to_cb(m: Affine4x3) -> [[f32; 4]; 3] {
    [
        [m[0][0], m[1][0], m[2][0], m[3][0]],
        [m[0][1], m[1][1], m[2][1], m[3][1]],
        [m[0][2], m[1][2], m[2][2], m[3][2]],
    ]
}

fn matrix_hue(hue_deg: f32) -> Affine4x3 {
    let t = hue_deg.to_radians();
    let (s, c) = t.sin_cos();
    let rt3_s = 3.0f32.sqrt() * s;
    let d = (1.0 + 2.0 * c) / 3.0;
    let p = (1.0 - c + rt3_s) / 3.0;
    let m = (1.0 - c - rt3_s) / 3.0;
    [[d, p, m], [m, d, p], [p, m, d], [0.0, 0.0, 0.0]]
}

fn matrix_sat(x: f32) -> Affine4x3 {
    let k = if x > 0.0 {
        1.0 - 1.0 / (1.001 - x.min(1.0))
    } else {
        -x
    };
    let d = 1.0 - 0.666_666_6 * k;
    let o = 0.333_333_34 * k;
    [[d, o, o], [o, d, o], [o, o, d], [0.0, 0.0, 0.0]]
}

fn matrix_bri(b: f32) -> Affine4x3 {
    let d = 1.0 - b.abs();
    let t = if b > 0.0 { b } else { 0.0 };
    [[d, 0.0, 0.0], [0.0, d, 0.0], [0.0, 0.0, d], [t, t, t]]
}

fn matrix_con(c: f32) -> Affine4x3 {
    let s = if c > 0.0 {
        1.0 / (1.0 - c).max(0.001)
    } else {
        1.0 + c
    };
    let t = -0.5 * s + 0.5;
    [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s], [t, t, t]]
}

fn matrix_tint(rgb: [f32; 3], w: f32) -> Affine4x3 {
    let inv = 1.0 - w;
    [
        [inv + w * rgb[0], w * rgb[1], w * rgb[2]],
        [w * rgb[0], inv + w * rgb[1], w * rgb[2]],
        [w * rgb[0], w * rgb[1], inv + w * rgb[2]],
        [0.0, 0.0, 0.0],
    ]
}

fn matrix_sepia(w: f32) -> Affine4x3 {
    const W3C_SEPIA: [[f32; 3]; 3] = [
        [0.393, 0.349, 0.272],
        [0.769, 0.686, 0.534],
        [0.189, 0.168, 0.131],
    ];
    let mut out = affine_identity();
    for r in 0..3 {
        for c in 0..3 {
            let id = if r == c { 1.0 } else { 0.0 };
            out[r][c] = id * (1.0 - w) + W3C_SEPIA[r][c] * w;
        }
    }
    out
}

fn matrix_mono(w: f32) -> Affine4x3 {
    const LUMA: [f32; 3] = [0.29891, 0.58661, 0.11448];
    let inv = 1.0 - w;
    let mut out = affine_identity();
    for (r, row) in out.iter_mut().take(3).enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            let id = if r == c { inv } else { 0.0 };
            *cell = id + w * LUMA[r];
        }
    }
    out
}

fn matrix_invert(w: f32) -> Affine4x3 {
    let d = 1.0 - 2.0 * w;
    [[d, 0.0, 0.0], [0.0, d, 0.0], [0.0, 0.0, d], [w, w, w]]
}

/// Retail `EnvColorFilterParameters::BuildMatrix` (`0x1400669A0`):
/// `((((((M_hue * M_sat) * M_bri) * M_con) * M_tint) * M_sepia) * M_mono) * M_invert`.
pub fn build_color_filter_matrix(cf: &ColorFilterKey) -> [[f32; 4]; 3] {
    let mut m = mul_affine4x3(matrix_hue(cf.hue), matrix_sat(cf.saturation));
    m = mul_affine4x3(m, matrix_bri(cf.brightness));
    m = mul_affine4x3(m, matrix_con(cf.contrast));
    m = mul_affine4x3(m, matrix_tint(cf.tint_rgb, cf.strength));
    m = mul_affine4x3(m, matrix_sepia(cf.sepia));
    m = mul_affine4x3(m, matrix_mono(cf.grayscale));
    m = mul_affine4x3(m, matrix_invert(cf.negative));
    transpose_affine_to_cb(m)
}

/// Retail `DarkMatrix` (`0x140066C20` / `0x1400773CA`):
/// `M_sat(dark_saturation) * M_tint(dark_tint_rgb, dark_tint_strength)`.
pub fn build_dark_filter_matrix(cf: &ColorFilterKey) -> [[f32; 4]; 3] {
    let m = mul_affine4x3(
        matrix_sat(cf.dark_saturation),
        matrix_tint(cf.dark_tint_rgb, cf.dark_tint_strength),
    );
    transpose_affine_to_cb(m)
}

/// Retail `PostEffectColorFilterDarkBlend::UpdateLut` (`0x14036D010`):
/// builds 256×1 `A8_UNORM` 4-step tone curve from `(p0=bp, p1=wp, p2=curve_mid, p3=curve_s)`.
pub fn generate_color_filter_lut(p0_in: f32, p1_in: f32, p2: f32, p3: f32) -> [u8; 256] {
    let (p0, p1) = if p1_in - p0_in < 0.01 {
        let mid = 0.5 * (p0_in + p1_in);
        (mid - 0.005, mid + 0.005)
    } else {
        (p0_in, p1_in)
    };
    let slope = 0.5 / (p1 - p0).max(0.01) + 0.5;
    let mut out = [0u8; 256];
    for (i, byte) in out.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        let x = if t < p0 {
            0.5 * t
        } else if t > p1 {
            0.5 * t + 0.5
        } else {
            (t - p0) * slope + 0.5 * p0
        };
        let dx = x - 0.5;
        let y = (x + p2 * ((0.5 - dx * dx).max(0.0).sqrt() - 0.5)).clamp(0.0, 1.0);
        let u = 2.0 * y - 1.0;
        let du = u.abs() - 0.5;
        let z = (y + p3 * u.signum() * ((0.5 - du * du).max(0.0).sqrt() - 0.5)).clamp(0.0, 1.0);
        *byte = (z * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
    out
}

pub(super) fn build_color_filter_dark_cb(cf: &ColorFilterKey) -> ColorFilterDarkBlendCb {
    ColorFilterDarkBlendCb {
        main_matrix: build_color_filter_matrix(cf),
        dark_matrix: build_dark_filter_matrix(cf),
        lut_param: [255.0 / 256.0, 0.5 / 256.0, 1.0, 0.0],
        dark_param: [cf.dark_threshold, cf.dark_range, cf.dark_tint_strength, 0.0],
    }
}

pub(super) fn create_dynamic_a8_lut_ring(
    device: &ID3D11Device,
) -> Result<[(ID3D11Texture2D, ID3D11ShaderResourceView); 3]> {
    let mut ring = Vec::with_capacity(3);
    let init_lut = generate_color_filter_lut(0.0, 1.0, 0.0, 0.0);
    for _ in 0..3 {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 256,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: init_lut.as_ptr().cast(),
            SysMemPitch: 256,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        let mut srv = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
            let t = tex.unwrap();
            device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
            ring.push((t, srv.unwrap()));
        }
    }
    ring.try_into().map_err(|_| anyhow!("LUT ring init failed"))
}

pub(super) fn update_a8_lut(
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    lut: &[u8; 256],
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The mapped 256x1 A8 destination fits the entire 256-byte LUT and is distinct from its source.
    unsafe {
        ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(lut.as_ptr(), mapped.pData.cast::<u8>(), 256);
        ctx.Unmap(tex, 0);
    }
    Ok(())
}

pub(super) fn create_1x1x1_r8_3d_srv(
    device: &ID3D11Device,
    val: u8,
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE3D_DESC {
        Width: 1,
        Height: 1,
        Depth: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let pixel = [val];
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: 1,
        SysMemSlicePitch: 1,
    };
    let mut tex: Option<ID3D11Texture3D> = None;
    let mut srv = None;
    // SAFETY: The single R8 texel stays live until the 1x1x1 volume has been initialized.
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView 3D failed"))
}

pub fn create_identity_3d_lut_16(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let mut data = Vec::with_capacity(16 * 16 * 16 * 4);
    for z in 0..16usize {
        let b = ((z * 255 + 7) / 15) as u8;
        for y in 0..16usize {
            let g = ((y * 255 + 7) / 15) as u8;
            for x in 0..16usize {
                let r = ((x * 255 + 7) / 15) as u8;
                data.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }
    upload_rgba8_3d_lut(device, 16, 16, 16, &data)
}

pub const OUTPUT_LUT_PATHS: [&str; 3] = [
    "common/graphics/texture/-output_lut_d.tex",
    "common/graphics/texture/-output_lut_p.tex",
    "common/graphics/texture/-output_lut_t.tex",
];

/// Parses a FFXIV 3D colorblindness LUT `.tex` (`R8G8B8X8` / `0x1451`, 16×16×16) into RGBA8 bytes.
pub fn parse_output_lut_3d_bgrx(bytes: &[u8]) -> Result<(u32, u32, u32, Vec<u8>)> {
    if bytes.len() < 80 {
        anyhow::bail!("3D LUT .tex too small: {} bytes", bytes.len());
    }
    let fmt = u32::from_le_bytes(bytes[4..8].try_into()?);
    if fmt != 0x1451 && fmt != 0x1450 {
        anyhow::bail!("Unexpected 3D LUT .tex format: 0x{fmt:X}");
    }
    let w = u32::from(u16::from_le_bytes(bytes[8..10].try_into()?));
    let h = u32::from(u16::from_le_bytes(bytes[10..12].try_into()?));
    let d = u32::from(u16::from_le_bytes(bytes[12..14].try_into()?)).max(1);
    let data_off = u32::from_le_bytes(bytes[28..32].try_into()?) as usize;
    let byte_len = (w as usize) * (h as usize) * (d as usize) * 4;
    let payload = bytes.get(data_off..data_off + byte_len).ok_or_else(|| {
        anyhow!("3D LUT .tex payload truncated (off={data_off}, need={byte_len})")
    })?;
    let mut rgba = Vec::with_capacity(byte_len);
    for px in payload.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Ok((w, h, d, rgba))
}

pub fn load_output_lut_3d_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ShaderResourceView> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading 3D LUT {path}"))?;
    let (w, h, d, rgba) = parse_output_lut_3d_bgrx(&bytes)?;
    upload_rgba8_3d_lut(device, w, h, d, &rgba)
}

fn upload_rgba8_3d_lut(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    d: u32,
    rgba: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE3D_DESC {
        Width: w,
        Height: h,
        Depth: d,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: rgba.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: w * h * 4,
    };
    let mut tex: Option<ID3D11Texture3D> = None;
    let mut srv = None;
    // SAFETY: Both LUT producers provide width * height * depth RGBA texels and retain that storage through creation.
    unsafe {
        device.CreateTexture3D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture3D (LUT) returned null"))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView 3D LUT failed"))
}

pub(super) fn create_dynamic_fog_lut(
    device: &ID3D11Device,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 256,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    let zero = [0u16; 256 * 4];
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: zero.as_ptr().cast(),
        SysMemPitch: 256 * 8,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

pub(super) fn update_fog_lut(
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    fog: &FogKey,
    max_dist: f32,
) -> Result<()> {
    let mut rows = [[0u16; 4]; 256];
    let max_d = max_dist.max(10.0);
    let fade_range = fog.fog_fade_distance.max(1.0);
    for (i, cell) in rows.iter_mut().enumerate() {
        let u = i as f32 / 255.0;
        let dist = u * max_d;
        let t = ((dist - fog.fog_start_distance) / fade_range).clamp(0.0, 1.0);
        let alpha = (t * fog.fog_intensity_0).clamp(0.0, 1.0);
        let sky_blend = (alpha * fog.fog_blend).clamp(0.0, 1.0);
        *cell = [
            half::f16::from_f32(alpha).to_bits(),
            half::f16::from_f32(sky_blend).to_bits(),
            0,
            half::f16::from_f32(1.0).to_bits(),
        ];
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The mapped 256x1 RGBA16F texture holds 256 eight-byte texels, the size copied from rows.
    unsafe {
        ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(
            rows.as_ptr().cast::<u8>(),
            mapped.pData.cast::<u8>(),
            256 * 8,
        );
        ctx.Unmap(tex, 0);
    }
    Ok(())
}

/// Retail `GlareSource.shcd` `cGlareParam` (`96B`): `prevProjToView`, `prevWeight`, `prevRangeScale`,
/// `uvToPrevUvRange`, `invPrevUvRange`, and `currentUvPixelRange`.
pub fn pack_glare_source_param(
    prev_proj_inv: Mat4,
    prev_weight: f32,
    prev_range_scale: f32,
    w: f32,
    h: f32,
) -> [u8; 96] {
    let mut rows = [[0.0f32; 4]; 6];
    write_mat4_rows(&mut rows, 0, prev_proj_inv, 4);
    rows[4] = [prev_weight, prev_range_scale.max(0.01), 1.0, 1.0];
    rows[5] = [1.0, 1.0, 1.0 - 0.5 / w.max(1.0), 1.0 - 0.5 / h.max(1.0)];
    let mut out = [0u8; 96];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Retail `Vignetting.shcd` `cVignettingParam` (`32B`): radial NDC distance scale + vignette RGB.
pub fn pack_vignetting_param(_w: f32, _h: f32, strength: f32) -> [[f32; 4]; 2] {
    [
        [1.0, 1.0, 0.55, 0.55 * strength.clamp(0.0, 2.0)],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Retail `ChromaticAberration.shcd` `g_ChromaticAberrationParameter` (`48B`) +
/// `g_ChromaticAberrationColors` (`96B`): radial RGB UV dispersion matrices (R outward, G identity, B inward).
pub fn pack_chromatic_aberration_params(strength: f32) -> ([u8; 48], [u8; 96]) {
    let s = strength.clamp(0.0, 1.0);
    let cb0_rows: [[f32; 4]; 3] = [
        [0.0, 0.0, 1.6, 0.0],
        [0.25, 0.25, 1.0, 1.0],
        [0.5, 0.5, 2.0, s],
    ];
    let shift = 0.008 * s;
    let cb1_rows: [[f32; 4]; 6] = [
        [1.0 + shift, 0.0, 0.0, 0.0],
        [0.0, 1.0 + shift, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [1.0 - shift, 0.0, 0.0, 0.0],
        [0.0, 1.0 - shift, 0.0, 0.0],
    ];
    let mut cb0 = [0u8; 48];
    cb0.copy_from_slice(cast_slice(&cb0_rows));
    let mut cb1 = [0u8; 96];
    cb1.copy_from_slice(cast_slice(&cb1_rows));
    (cb0, cb1)
}

/// Retail `ViewDepth.shcd` `cViewDepthFactor` (`16B`):
/// `d = 1.0 / (z * y + x)`, where `y = (far - near) / (near * far)` and `x = 1.0 / far`.
/// `w` is the sky distance threshold (`min(far, 6502.5) * 0.999`).
pub fn pack_view_depth_factor(cam_near: f32, cam_far: f32) -> [f32; 4] {
    let near = cam_near.max(0.01);
    let far = cam_far.max(near + 1.0);
    [
        1.0 / far,
        (far - near) / (near * far),
        0.0,
        far.min(6502.5) * 0.999,
    ]
}

/// Retail 1-frame-delayed `hdrScale` EMA (`0x140365BB0`):
/// `avgLumEma = 0.9 * prev + 0.1 * curLum`, `hdrScale = clamp(sqrt(avgLumEma) * 0.7, 0.1, 2.0)`,
/// `max_lum = 1.0 / max(0.1, hdrScale)`. Returns `(avg_lum_ema, hdr_scale, max_lum)`.
pub fn step_hdr_scale_ema(prev_ema: Option<f32>, cur_adapted_lum: f32) -> (f32, f32, f32) {
    let sample = cur_adapted_lum.clamp(0.01, 16.0);
    let ema = match prev_ema {
        Some(prev) => 0.9 * prev + 0.1 * sample,
        None => sample,
    };
    let hdr_scale = (ema.max(0.0).sqrt() * 0.7).clamp(0.1, 2.0);
    let max_lum = 1.0 / hdr_scale.max(0.1);
    (ema, hdr_scale, max_lum)
}

pub(super) struct LumTarget {
    pub size: u32,
    pub tex: ID3D11Texture2D,
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
}

impl LumTarget {
    pub(super) fn new(device: &ID3D11Device, size: u32) -> Result<Self> {
        // 0x140365100 selects R32F (0x2150) for the final 1x1 meter and RGBA16F
        // (0x2460) for its larger intermediates. Both 1x1 AdaptLum targets are R32F
        // at 0x140365BF4. The Bloom/ToneMap LUT keeps its own independent format.
        let format = if size == 1 {
            DXGI_FORMAT_R32_FLOAT
        } else {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        };
        let (tex, rtv, srv) = create_rt(device, size, size, format)?;
        Ok(Self {
            size,
            tex,
            rtv,
            srv,
        })
    }
}

pub(super) fn create_1x1_rgba32f_srv(
    device: &ID3D11Device,
    val: [f32; 4],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: val.as_ptr().cast(),
        SysMemPitch: 16,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The four local f32 channels initialize the entire single RGBA32F texel.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (1x1 RGBA32F) null"))?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (1x1 RGBA32F) null"))
}

pub(super) fn create_1x1_r32f_staging(device: &ID3D11Device) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    tex.ok_or_else(|| anyhow!("CreateTexture2D (1x1 staging) null"))
}

pub(super) fn load_shcd_vs_fast(
    device: &ID3D11Device,
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
) -> Result<(ID3D11VertexShader, Vec<u8>)> {
    let bytes = fast
        .read_with_pool(path, pool)
        .with_context(|| format!("Reading ShCd VS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut vs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateVertexShader(&prog.bytecode, None, Some(&mut vs))
            .with_context(|| format!("CreateVertexShader failed for {path}"))?;
    }
    let vs = vs.ok_or_else(|| anyhow!("CreateVertexShader returned null for {path}"))?;
    Ok((vs, prog.bytecode))
}

pub(super) fn load_shcd_ps_fast(
    device: &ID3D11Device,
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = fast
        .read_with_pool(path, pool)
        .with_context(|| format!("Reading ShCd PS {path}"))?;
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

/// Retail 7.58 post-tonemap targets (`0x1402D5150`, `0x14035C260`):
/// `post_a` (`RTM+104`), `post_b` (`RTM+600`), and temporal history (`RTM+1680`)
/// use `R16G16B16A16_FLOAT` (`9312`) so `ToneMapping.shcd` highlights > 1.0 survive
/// filtering/AA; final pre-`ToneAdjust` `post_ldr` (`RTM+880`) uses `R8G8B8A8_UNORM` (`5200`).
pub(crate) const POST_HDR_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
pub(crate) const POST_LDR_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

pub(super) struct PostTargets {
    pub width: u32,
    pub height: u32,
    pub half_dims: (u32, u32),
    pub bloom_dims: [(u32, u32); 3],
    pub post_a_rtv: ID3D11RenderTargetView,
    pub post_a_srv: ID3D11ShaderResourceView,
    pub post_b_rtv: ID3D11RenderTargetView,
    pub post_b_srv: ID3D11ShaderResourceView,
    pub post_ldr_rtv: ID3D11RenderTargetView,
    pub post_ldr_srv: ID3D11ShaderResourceView,
    pub taa_rtv: [ID3D11RenderTargetView; 2],
    pub taa_srv: [ID3D11ShaderResourceView; 2],
    pub view_depth_rtv: ID3D11RenderTargetView,
    pub view_depth_srv: ID3D11ShaderResourceView,
    pub glare_src_rtv: [ID3D11RenderTargetView; 2],
    pub glare_src_srv: [ID3D11ShaderResourceView; 2],
    pub glare_up_rtv: ID3D11RenderTargetView,
    pub glare_up_srv: ID3D11ShaderResourceView,
    pub bloom_a_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_a_srv: [ID3D11ShaderResourceView; 3],
    pub bloom_b_rtv: [ID3D11RenderTargetView; 3],
    pub bloom_b_srv: [ID3D11ShaderResourceView; 3],
}

impl PostTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_dims = ((width / 2).max(16), (height / 2).max(16));
        let bloom_dims = [
            ((width / 4).max(16), (height / 4).max(16)),
            ((width / 8).max(8), (height / 8).max(8)),
            ((width / 16).max(4), (height / 16).max(4)),
        ];
        let (_, post_a_rtv, post_a_srv) = create_rt(device, width, height, POST_HDR_FORMAT)?;
        let (_, post_b_rtv, post_b_srv) = create_rt(device, width, height, POST_HDR_FORMAT)?;
        let (_, post_ldr_rtv, post_ldr_srv) = create_rt(device, width, height, POST_LDR_FORMAT)?;
        let (_, taa0_rtv, taa0_srv) = create_rt(device, width, height, POST_HDR_FORMAT)?;
        let (_, taa1_rtv, taa1_srv) = create_rt(device, width, height, POST_HDR_FORMAT)?;
        let (_, view_depth_rtv, view_depth_srv) =
            create_rt(device, half_dims.0, half_dims.1, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (_, glare_src0_rtv, glare_src0_srv) = create_rt(
            device,
            half_dims.0,
            half_dims.1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, glare_src1_rtv, glare_src1_srv) = create_rt(
            device,
            half_dims.0,
            half_dims.1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, glare_up_rtv, glare_up_srv) = create_rt(
            device,
            half_dims.0,
            half_dims.1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba0_r, ba0_s) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb0_r, bb0_s) = create_rt(
            device,
            bloom_dims[0].0,
            bloom_dims[0].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba1_r, ba1_s) = create_rt(
            device,
            bloom_dims[1].0,
            bloom_dims[1].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb1_r, bb1_s) = create_rt(
            device,
            bloom_dims[1].0,
            bloom_dims[1].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, ba2_r, ba2_s) = create_rt(
            device,
            bloom_dims[2].0,
            bloom_dims[2].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        let (_, bb2_r, bb2_s) = create_rt(
            device,
            bloom_dims[2].0,
            bloom_dims[2].1,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        )?;
        Ok(Self {
            width,
            height,
            half_dims,
            bloom_dims,
            post_a_rtv,
            post_a_srv,
            post_b_rtv,
            post_b_srv,
            post_ldr_rtv,
            post_ldr_srv,
            taa_rtv: [taa0_rtv, taa1_rtv],
            taa_srv: [taa0_srv, taa1_srv],
            view_depth_rtv,
            view_depth_srv,
            glare_src_rtv: [glare_src0_rtv, glare_src1_rtv],
            glare_src_srv: [glare_src0_srv, glare_src1_srv],
            glare_up_rtv,
            glare_up_srv,
            bloom_a_rtv: [ba0_r, ba1_r, ba2_r],
            bloom_a_srv: [ba0_s, ba1_s, ba2_s],
            bloom_b_rtv: [bb0_r, bb1_r, bb2_r],
            bloom_b_srv: [bb0_s, bb1_s, bb2_s],
        })
    }
}

pub(super) fn create_dynamic_rgba16f_tex(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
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
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let t = tex.unwrap();
        device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

pub(super) fn load_shcd_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading ShCd PS {path}"))?;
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

pub(super) fn create_vs(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11VertexShader> {
    let bc = compile_hlsl(src, entry, "vs_5_0")?;
    let mut vs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device.CreateVertexShader(&bc, None, Some(&mut vs))?;
    }
    Ok(vs.unwrap())
}

pub(super) fn create_ps(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11PixelShader> {
    let bc = compile_hlsl(src, entry, "ps_5_0")?;
    let mut ps = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device.CreatePixelShader(&bc, None, Some(&mut ps))?;
    }
    Ok(ps.unwrap())
}

pub(super) fn create_rt(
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
    Ok(buf.unwrap())
}

pub(super) fn write_cb(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, data: &[u8]) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The caller packs at most the destination constant buffer size; the successful write mapping is separate from data and is unmapped after copying.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub(super) fn create_blend(
    device: &ID3D11Device,
    enable: bool,
    src_blend: D3D11_BLEND,
    dest_blend: D3D11_BLEND,
    write_mask: u8,
) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        enable,
        src_blend,
        dest_blend,
        D3D11_BLEND_ONE,
        D3D11_BLEND_ZERO,
        write_mask,
    )
}

pub(super) fn create_blend_separate(
    device: &ID3D11Device,
    enable: bool,
    src_blend: D3D11_BLEND,
    dest_blend: D3D11_BLEND,
    src_blend_alpha: D3D11_BLEND,
    dest_blend_alpha: D3D11_BLEND,
    write_mask: u8,
) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: enable.into(),
        SrcBlend: src_blend,
        DestBlend: dest_blend,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: src_blend_alpha,
        DestBlendAlpha: dest_blend_alpha,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: write_mask,
    };
    let mut b = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut b))?;
    }
    Ok(b.unwrap())
}

pub(super) fn create_disabled_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: false.into(),
        ..Default::default()
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}
