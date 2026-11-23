use std::collections::HashMap;
use std::mem::size_of;

use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable};
use egui::{ImageData, Key, TextureId};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BOX, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::core::s;

use crate::renderer::shaders::compile_hlsl;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct UiVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct UiScreenCb {
    screen_size: [f32; 2],
    pad: [f32; 2],
}

pub(super) struct UiD3dBackend {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb_screen: ID3D11Buffer,
    vb: ID3D11Buffer,
    vb_cap: usize,
    ib: ID3D11Buffer,
    ib_cap: usize,
    textures: HashMap<TextureId, (ID3D11Texture2D, ID3D11ShaderResourceView)>,
    bs_premul_alpha: ID3D11BlendState,
    rs_scissor: ID3D11RasterizerState,
    ds_disabled: ID3D11DepthStencilState,
    sampler_linear: ID3D11SamplerState,
    scratch_verts: Vec<UiVertex>,
}

impl UiD3dBackend {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(EGUI_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(EGUI_HLSL, "PSMain", "ps_5_0")?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: The compiled shader slices and the shader outputs remain valid for both calls.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let vs = vs.ok_or_else(|| anyhow!("Failed creating egui VS"))?;
        let ps = ps.ok_or_else(|| anyhow!("Failed creating egui PS"))?;

        let layout_desc = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("COLOR"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout = None;
        // SAFETY: The layout uses static semantic strings; the descriptor slice and vertex bytecode outlive the call.
        unsafe {
            device.CreateInputLayout(&layout_desc, &vs_bc, Some(&mut layout))?;
        }
        let layout = layout.ok_or_else(|| anyhow!("Failed creating egui InputLayout"))?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<UiScreenCb>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_screen = None;
        // SAFETY: The descriptor and constant-buffer output are live, with no initial data to read.
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_screen))?;
        }
        let cb_screen = cb_screen.unwrap();

        let vb_cap = 8192usize;
        let ib_cap = 16384usize;
        let vb = create_dyn_buffer(
            device,
            vb_cap * size_of::<UiVertex>(),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
        )?;
        let ib = create_dyn_buffer(
            device,
            ib_cap * size_of::<u32>(),
            D3D11_BIND_INDEX_BUFFER.0 as u32,
        )?;

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut bs_premul_alpha = None;
        // SAFETY: The blend descriptor and its output are available for the duration of the device call.
        unsafe {
            device.CreateBlendState(&blend_desc, Some(&mut bs_premul_alpha))?;
        }

        let rs_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: true.into(),
            DepthClipEnable: false.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };
        let mut rs_scissor = None;
        // SAFETY: The rasterizer descriptor and output are available for the duration of the device call.
        unsafe {
            device.CreateRasterizerState(&rs_desc, Some(&mut rs_scissor))?;
        }

        let ds_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: false.into(),
            ..Default::default()
        };
        let mut ds_disabled = None;
        // SAFETY: The depth-stencil descriptor and output are available for the duration of the device call.
        unsafe {
            device.CreateDepthStencilState(&ds_desc, Some(&mut ds_disabled))?;
        }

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
        // SAFETY: The sampler descriptor and output are available for the duration of the device call.
        unsafe {
            device.CreateSamplerState(&samp_desc, Some(&mut sampler_linear))?;
        }

        Ok(Self {
            vs,
            ps,
            layout,
            cb_screen,
            vb,
            vb_cap,
            ib,
            ib_cap,
            textures: HashMap::new(),
            bs_premul_alpha: bs_premul_alpha.unwrap(),
            rs_scissor: rs_scissor.unwrap(),
            ds_disabled: ds_disabled.unwrap(),
            sampler_linear: sampler_linear.unwrap(),
            scratch_verts: Vec::with_capacity(4096),
        })
    }

    pub(super) fn apply_texture_delta(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        id: TextureId,
        delta: &egui::epaint::ImageDelta,
    ) -> Result<()> {
        let ([w, h], rgba) = image_data_to_rgba(&delta.image);
        if w == 0 || h == 0 {
            return Ok(());
        }

        if let Some([px, py]) = delta.pos
            && let Some((tex, _)) = self.textures.get(&id)
        {
            let box_region = D3D11_BOX {
                left: px as u32,
                top: py as u32,
                front: 0,
                right: (px + w) as u32,
                bottom: (py + h) as u32,
                back: 1,
            };
            // SAFETY: rgba holds w*h RGBA pixels for the egui atlas update and stays alive during UpdateSubresource.
            unsafe {
                ctx.UpdateSubresource(
                    tex,
                    0,
                    Some(&box_region),
                    rgba.as_ptr().cast(),
                    (w * 4) as u32,
                    0,
                );
            }
            return Ok(());
        }

        let desc = D3D11_TEXTURE2D_DESC {
            Width: w as u32,
            Height: h as u32,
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
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: rgba.as_ptr().cast(),
            SysMemPitch: (w * 4) as u32,
            SysMemSlicePitch: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        // SAFETY: rgba contains each initial row of the w-by-h texture and stays alive through creation.
        unsafe {
            device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
            let t = tex.unwrap();
            device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
            self.textures.insert(id, (t, srv.unwrap()));
        }
        Ok(())
    }

    pub(super) fn free_texture(&mut self, id: &TextureId) {
        self.textures.remove(id);
    }

    /// Returns whether there is mesh geometry to upload for this frame.
    fn prepare_mesh_buffers(
        &mut self,
        ctx: &ID3D11DeviceContext,
        primitives: &[egui::ClippedPrimitive],
    ) -> Result<bool> {
        let mut total_verts = 0usize;
        let mut total_indices = 0usize;
        for clipped in primitives {
            if let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive {
                total_verts += mesh.vertices.len();
                total_indices += mesh.indices.len();
            }
        }
        if total_verts == 0 || total_indices == 0 {
            return Ok(false);
        }

        // SAFETY: The borrowed COM context stays alive while acquiring its device reference.
        let device = unsafe { ctx.GetDevice()? };
        if total_verts > self.vb_cap {
            self.vb_cap = (total_verts * 2).max(8192);
            self.vb = create_dyn_buffer(
                &device,
                self.vb_cap * size_of::<UiVertex>(),
                D3D11_BIND_VERTEX_BUFFER.0 as u32,
            )?;
        }
        if total_indices > self.ib_cap {
            self.ib_cap = (total_indices * 2).max(16384);
            self.ib = create_dyn_buffer(
                &device,
                self.ib_cap * size_of::<u32>(),
                D3D11_BIND_INDEX_BUFFER.0 as u32,
            )?;
        }
        Ok(true)
    }

    pub(super) fn draw_primitives(
        &mut self,
        ctx: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        primitives: &[egui::ClippedPrimitive],
    ) -> Result<()> {
        if !self.prepare_mesh_buffers(ctx, primitives)? {
            return Ok(());
        }

        let cb_val = UiScreenCb {
            screen_size: [width.max(1) as f32, height.max(1) as f32],
            pad: [0.0; 2],
        };

        // SAFETY: The mapped buffers cover the pre-counted vertices, indices and screen constants; all CPU copies precede the corresponding Unmap.
        unsafe {
            let mut mapped_cb = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(
                &self.cb_screen,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped_cb),
            )?;
            std::ptr::copy_nonoverlapping(
                bytemuck::bytes_of(&cb_val).as_ptr(),
                mapped_cb.pData.cast::<u8>(),
                size_of::<UiScreenCb>(),
            );
            ctx.Unmap(&self.cb_screen, 0);

            let mut mapped_vb = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(
                &self.vb,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped_vb),
            )?;
            let vb_dst = mapped_vb.pData.cast::<UiVertex>();

            let mut mapped_ib = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(
                &self.ib,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped_ib),
            )?;
            let ib_dst = mapped_ib.pData.cast::<u32>();

            let mut v_off = 0usize;
            let mut i_off = 0usize;
            for clipped in primitives {
                if let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive {
                    self.scratch_verts.clear();
                    for v in &mesh.vertices {
                        self.scratch_verts.push(UiVertex {
                            pos: [v.pos.x, v.pos.y],
                            uv: [v.uv.x, v.uv.y],
                            color: v.color.to_array(),
                        });
                    }
                    std::ptr::copy_nonoverlapping(
                        self.scratch_verts.as_ptr(),
                        vb_dst.add(v_off),
                        self.scratch_verts.len(),
                    );
                    std::ptr::copy_nonoverlapping(
                        mesh.indices.as_ptr(),
                        ib_dst.add(i_off),
                        mesh.indices.len(),
                    );
                    v_off += mesh.vertices.len();
                    i_off += mesh.indices.len();
                }
            }
            ctx.Unmap(&self.vb, 0);
            ctx.Unmap(&self.ib, 0);

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let stride = size_of::<UiVertex>() as u32;
            let offset = 0u32;
            ctx.RSSetViewports(Some(&[vp]));
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_premul_alpha, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.RSSetState(&self.rs_scissor);
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetIndexBuffer(&self.ib, DXGI_FORMAT_R32_UINT, 0);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_screen.clone())]));
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler_linear.clone())]));

            let mut v_cursor = 0i32;
            let mut i_cursor = 0u32;
            for clipped in primitives {
                let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else {
                    continue;
                };
                let left = (clipped.clip_rect.min.x.floor() as i32).clamp(0, width as i32);
                let top = (clipped.clip_rect.min.y.floor() as i32).clamp(0, height as i32);
                let right = (clipped.clip_rect.max.x.ceil() as i32).clamp(0, width as i32);
                let bottom = (clipped.clip_rect.max.y.ceil() as i32).clamp(0, height as i32);
                if right > left
                    && bottom > top
                    && let Some((_, srv)) = self.textures.get(&mesh.texture_id)
                {
                    ctx.RSSetScissorRects(Some(&[RECT {
                        left,
                        top,
                        right,
                        bottom,
                    }]));
                    ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    ctx.DrawIndexed(mesh.indices.len() as u32, i_cursor, v_cursor);
                }
                v_cursor += mesh.vertices.len() as i32;
                i_cursor += mesh.indices.len() as u32;
            }
            let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            ctx.PSSetShaderResources(0, Some(&empty_srv));
        }

        Ok(())
    }
}

fn image_data_to_rgba(img: &ImageData) -> ([usize; 2], Vec<u8>) {
    match img {
        ImageData::Color(c) => {
            let mut out = Vec::with_capacity(c.pixels.len() * 4);
            for px in &c.pixels {
                out.extend_from_slice(&px.to_array());
            }
            (c.size, out)
        }
        ImageData::Font(f) => {
            let mut out = Vec::with_capacity(f.pixels.len() * 4);
            for px in f.srgba_pixels(None) {
                out.extend_from_slice(&px.to_array());
            }
            (f.size, out)
        }
    }
}

fn create_dyn_buffer(
    device: &ID3D11Device,
    byte_width: usize,
    bind_flags: u32,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width.max(16) as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind_flags,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf = None;
    // SAFETY: The buffer descriptor and output remain live and no initial data is supplied.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("Failed creating egui dynamic buffer"))
}

pub(super) fn vk_to_egui_key(vk: u16) -> Option<Key> {
    match vk as i32 {
        0x08 => Some(Key::Backspace),
        0x09 => Some(Key::Tab),
        0x0D => Some(Key::Enter),
        0x1B => Some(Key::Escape),
        0x20 => Some(Key::Space),
        0x23 => Some(Key::End),
        0x24 => Some(Key::Home),
        0x25 => Some(Key::ArrowLeft),
        0x26 => Some(Key::ArrowUp),
        0x27 => Some(Key::ArrowRight),
        0x28 => Some(Key::ArrowDown),
        0x2E => Some(Key::Delete),
        0x30 | 0x60 => Some(Key::Num0),
        0x31 | 0x61 => Some(Key::Num1),
        0x32 | 0x62 => Some(Key::Num2),
        0x33 | 0x63 => Some(Key::Num3),
        0x34 | 0x64 => Some(Key::Num4),
        0x35 | 0x65 => Some(Key::Num5),
        0x36 | 0x66 => Some(Key::Num6),
        0x37 | 0x67 => Some(Key::Num7),
        0x38 | 0x68 => Some(Key::Num8),
        0x39 | 0x69 => Some(Key::Num9),
        0x41 => Some(Key::A),
        0x43 => Some(Key::C),
        0x56 => Some(Key::V),
        0x58 => Some(Key::X),
        _ => None,
    }
}

const EGUI_HLSL: &str = r#"
cbuffer UiScreen : register(b0) {
    float2 g_ScreenSize;
    float2 g_Pad;
};

struct VSIn {
    float2 pos   : POSITION;
    float2 uv    : TEXCOORD0;
    float4 color : COLOR0;
};

struct VSOut {
    float4 pos   : SV_Position;
    float2 uv    : TEXCOORD0;
    float4 color : COLOR0;
};

VSOut VSMain(VSIn i) {
    VSOut o;
    float2 ndc = (i.pos / g_ScreenSize) * float2(2.0, -2.0) + float2(-1.0, 1.0);
    o.pos = float4(ndc, 0.0, 1.0);
    o.uv = i.uv;
    o.color = i.color;
    return o;
}

Texture2D<float4> tAtlas : register(t0);
SamplerState      sLin   : register(s0);

float4 PSMain(VSOut i) : SV_Target0 {
    return tAtlas.Sample(sLin, i.uv) * i.color;
}
"#;
