use std::fs::File;
use std::io::BufReader;
use std::mem::size_of;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use bytemuck::{Pod, Zeroable};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::renderer::shaders::compile_hlsl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RefOverlayMode {
    #[default]
    Off,
    OnionSkin,
    Swipe,
    Diff,
    RefOnly,
}

impl RefOverlayMode {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::OnionSkin => 1,
            Self::Swipe => 2,
            Self::Diff => 3,
            Self::RefOnly => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::OnionSkin => "반투명",
            Self::Swipe => "스와이프",
            Self::Diff => "차분",
            Self::RefOnly => "원본",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RefOverlayCb {
    mode: u32,
    width: f32,
    height: f32,
    opacity: f32,
    split_x: f32,
    diff_gain: f32,
    _pad: [f32; 2],
}

pub fn load_png_rgba8(path: &Path) -> Result<(u32, u32, Vec<u8>)> {
    let file = File::open(path).with_context(|| format!("PNG 열기 실패: {}", path.display()))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .with_context(|| format!("PNG 헤더 읽기 실패: {}", path.display()))?;
    let mut raw = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut raw)
        .with_context(|| format!("PNG 프레임 디코드 실패: {}", path.display()))?;

    let w = info.width;
    let h = info.height;
    let px_count = (w as usize)
        .checked_mul(h as usize)
        .ok_or_else(|| anyhow!("PNG 크기 오버플로우: {w}x{h}"))?;
    if w == 0 || h == 0 {
        bail!("빈 PNG 이미지입니다: {w}x{h}");
    }

    let data = &raw[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            if data.len() < px_count * 4 {
                bail!("RGBA PNG 데이터 길이 부족");
            }
            data[..px_count * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if data.len() < px_count * 3 {
                bail!("RGB PNG 데이터 길이 부족");
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for rgb in data[..px_count * 3].chunks_exact(3) {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if data.len() < px_count {
                bail!("Grayscale PNG 데이터 길이 부족");
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for &g in &data[..px_count] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if data.len() < px_count * 2 {
                bail!("GrayscaleAlpha PNG 데이터 길이 부족");
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for ga in data[..px_count * 2].chunks_exact(2) {
                out.extend_from_slice(&[ga[0], ga[0], ga[0], ga[1]]);
            }
            out
        }
        other => bail!("지원하지 않는 PNG 색상 형식: {other:?}"),
    };

    Ok((w, h, rgba))
}

pub struct RefOverlayPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    sampler_linear: ID3D11SamplerState,
    rs_cull_none: ID3D11RasterizerState,
    ds_disabled: ID3D11DepthStencilState,
    bs_opaque: ID3D11BlendState,
    live_copy: Option<(u32, u32, ID3D11Texture2D, ID3D11ShaderResourceView)>,
    ref_tex: Option<(u32, u32, ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

impl RefOverlayPass {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(REF_OVERLAY_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(REF_OVERLAY_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        // SAFETY: The compiled shader slices and the two output slots stay valid for device creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let vs = vs.ok_or_else(|| anyhow!("CreateVertexShader (RefOverlay) returned null"))?;
        let ps = ps.ok_or_else(|| anyhow!("CreatePixelShader (RefOverlay) returned null"))?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<RefOverlayCb>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb = None;
        // SAFETY: The descriptor describes a constant buffer with no initial data and cb is a live output slot.
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;
        }
        let cb = cb.ok_or_else(|| anyhow!("CreateBuffer (RefOverlayCb) returned null"))?;

        let samp_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler_linear = None;
        // SAFETY: samp_desc and the sampler output live through the device call.
        unsafe {
            device.CreateSamplerState(&samp_desc, Some(&mut sampler_linear))?;
        }

        let rs_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: true.into(),
            DepthClipEnable: false.into(),
            ScissorEnable: false.into(),
            ..Default::default()
        };
        let mut rs_cull_none = None;
        // SAFETY: rs_desc and the rasterizer output live through the device call.
        unsafe {
            device.CreateRasterizerState(&rs_desc, Some(&mut rs_cull_none))?;
        }

        let ds_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: false.into(),
            ..Default::default()
        };
        let mut ds_disabled = None;
        // SAFETY: ds_desc and the depth state output live through the device call.
        unsafe {
            device.CreateDepthStencilState(&ds_desc, Some(&mut ds_disabled))?;
        }

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: false.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ZERO,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut bs_opaque = None;
        // SAFETY: blend_desc and the blend state output live through the device call.
        unsafe {
            device.CreateBlendState(&blend_desc, Some(&mut bs_opaque))?;
        }

        Ok(Self {
            vs,
            ps,
            cb,
            sampler_linear: sampler_linear.unwrap(),
            rs_cull_none: rs_cull_none.unwrap(),
            ds_disabled: ds_disabled.unwrap(),
            bs_opaque: bs_opaque.unwrap(),
            live_copy: None,
            ref_tex: None,
        })
    }

    pub fn has_ref(&self) -> bool {
        self.ref_tex.is_some()
    }

    pub fn ref_dimensions(&self) -> Option<(u32, u32)> {
        self.ref_tex.as_ref().map(|(w, h, _, _)| (*w, *h))
    }

    pub fn clear_ref(&mut self) {
        self.ref_tex = None;
    }

    pub fn set_ref_rgba8(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<()> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| anyhow!("Reference texture dimensions overflow"))?;
        if rgba.len() != expected {
            bail!(
                "Reference texture RGBA length mismatch: got {}, expected {expected}",
                rgba.len()
            );
        }

        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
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
            pSysMem: rgba.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        let mut srv = None;
        // SAFETY: The validated RGBA slice covers every row addressed by init and remains alive until the upload returns.
        unsafe {
            device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
            let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (ref PNG) returned null"))?;
            device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
            self.ref_tex = Some((width, height, t, srv.unwrap()));
        }
        Ok(())
    }

    fn ensure_live_copy(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<&(u32, u32, ID3D11Texture2D, ID3D11ShaderResourceView)> {
        let needs_alloc = match &self.live_copy {
            Some((w, h, _, _)) => *w != width || *h != height,
            None => true,
        };
        if needs_alloc {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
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
            // SAFETY: This texture has no initial data and its shader view uses the newly created texture.
            unsafe {
                device.CreateTexture2D(&desc, None, Some(&mut tex))?;
                let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (live copy) returned null"))?;
                device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
                self.live_copy = Some((width, height, t, srv.unwrap()));
            }
        }
        Ok(self.live_copy.as_ref().unwrap())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: preserve the comparison draw interface until its frame settings are grouped"
    )]
    pub fn draw(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        mode: RefOverlayMode,
        opacity: f32,
        split_x: f32,
        diff_gain: f32,
    ) -> Result<()> {
        if mode == RefOverlayMode::Off {
            return Ok(());
        }
        let Some((_, _, _, ref_srv)) = self.ref_tex.as_ref().cloned() else {
            return Ok(());
        };
        let width = width.max(1);
        let height = height.max(1);

        let live_srv = {
            let (_, _, live_tex, live_srv) = self.ensure_live_copy(device, width, height)?;
            // SAFETY: The borrowed RTV remains alive while retrieving its backing resource.
            let back_res = unsafe { rtv.GetResource()? };
            // SAFETY: The live copy matches the back buffer's dimensions and format; the source is unbound before copying.
            unsafe {
                ctx.OMSetRenderTargets(None, None);
                ctx.CopyResource(live_tex, &back_res);
            }
            live_srv.clone()
        };

        let cb_val = RefOverlayCb {
            mode: mode.as_u32(),
            width: width as f32,
            height: height as f32,
            opacity: opacity.clamp(0.0, 1.0),
            split_x: split_x.clamp(0.0, 1.0),
            diff_gain: diff_gain.clamp(1.0, 16.0),
            _pad: [0.0; 2],
        };

        // SAFETY: The write-discard buffer was sized for RefOverlayCb; the copy finishes before Unmap and the draw uses live COM handles.
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            std::ptr::copy_nonoverlapping(
                bytemuck::bytes_of(&cb_val).as_ptr(),
                mapped.pData.cast::<u8>(),
                size_of::<RefOverlayCb>(),
            );
            ctx.Unmap(&self.cb, 0);

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let stride = 0u32;
            let offset = 0u32;
            ctx.RSSetViewports(Some(&[vp]));
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.RSSetState(&self.rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetVertexBuffers(0, 1, Some(&None), Some(&stride), Some(&offset));
            ctx.IASetIndexBuffer(
                None,
                windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN,
                0,
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler_linear.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(live_srv), Some(ref_srv)]));
            ctx.Draw(3, 0);

            let empty_srvs: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        Ok(())
    }
}

const REF_OVERLAY_HLSL: &str = r#"
cbuffer RefOverlayCb : register(b0) {
    uint   g_Mode;
    float  g_Width;
    float  g_Height;
    float  g_Opacity;
    float  g_SplitX;
    float  g_DiffGain;
    float2 g_Pad;
};

Texture2D<float4> tLive : register(t0);
Texture2D<float4> tRef  : register(t1);
SamplerState      sLin  : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

float4 PSMain(VSOut i) : SV_Target0 {
    float3 live = tLive.SampleLevel(sLin, i.uv, 0).rgb;
    float3 refc = tRef.SampleLevel(sLin, i.uv, 0).rgb;
    if (g_Mode == 1u) {
        return float4(lerp(live, refc, g_Opacity), 1.0);
    }
    if (g_Mode == 2u) {
        if (abs(i.uv.x - g_SplitX) * g_Width < 1.0) {
            return float4(1.0, 1.0, 1.0, 1.0);
        }
        return float4((i.uv.x < g_SplitX) ? live : refc, 1.0);
    }
    if (g_Mode == 3u) {
        return float4(saturate(abs(live - refc) * g_DiffGain), 1.0);
    }
    if (g_Mode == 4u) {
        return float4(refc, 1.0);
    }
    return float4(live, 1.0);
}
"#;
