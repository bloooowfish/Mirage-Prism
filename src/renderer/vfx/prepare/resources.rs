use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::compile_hlsl;
use crate::renderer::vfx::shader::{
    MAX_QUAD_VERTS, MAX_VFX_DRAWS, VFX_HLSL, VfxDrawData, VfxFrameCb, VfxVertex,
};
use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use std::mem::size_of;
use windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_BUFFER;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND,
    D3D11_BLEND_DESC, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_INV_SRC_COLOR,
    D3D11_BLEND_ONE, D3D11_BLEND_OP, D3D11_BLEND_OP_ADD, D3D11_BLEND_OP_REV_SUBTRACT,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_CPU_ACCESS_WRITE,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_USAGE_DYNAMIC, ID3D11BlendState, ID3D11Buffer,
    ID3D11Device, ID3D11InputLayout, ID3D11PixelShader, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_UNKNOWN,
};
use windows::core::s;

pub(super) struct Programs {
    pub(super) vs: ID3D11VertexShader,
    pub(super) ps: ID3D11PixelShader,
    pub(super) layout: ID3D11InputLayout,
}
impl Programs {
    pub(super) fn create(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(VFX_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(VFX_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        // SAFETY: The compiled shader bytecode and writable COM output slots live through creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let vs = vs.ok_or_else(|| anyhow!("Failed creating VFX VS"))?;
        let ps = ps.ok_or_else(|| anyhow!("Failed creating VFX PS"))?;

        let layout_desc = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("NORMAL"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 24,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 32,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("COLOR"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 40,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 2,
                Format: DXGI_FORMAT_R32_UINT,
                InputSlot: 1,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            },
        ];
        let mut layout = None;
        // SAFETY: The static semantic strings, layout array and vertex bytecode live through input layout creation.
        unsafe {
            device.CreateInputLayout(&layout_desc, &vs_bc, Some(&mut layout))?;
        }
        let layout = layout.ok_or_else(|| anyhow!("Failed creating VFX InputLayout"))?;
        Ok(Self { vs, ps, layout })
    }
}
pub(super) struct Buffers {
    pub(super) dynamic_vb: ID3D11Buffer,
    pub(super) draw_id_vb: ID3D11Buffer,
    pub(super) cb_frame: ID3D11Buffer,
    pub(super) draw_buf: ID3D11Buffer,
    pub(super) draw_srv: ID3D11ShaderResourceView,
}
impl Buffers {
    pub(super) fn create(device: &ID3D11Device) -> Result<Self> {
        let vb_desc = D3D11_BUFFER_DESC {
            ByteWidth: (MAX_QUAD_VERTS * size_of::<VfxVertex>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut dynamic_vb = None;
        // SAFETY: The descriptor requests an uninitialized dynamic vertex buffer and the COM output slot is live.
        unsafe {
            device.CreateBuffer(&vb_desc, None, Some(&mut dynamic_vb))?;
        }
        let dynamic_vb = dynamic_vb.ok_or_else(|| anyhow!("Failed creating VFX dynamic VB"))?;

        let draw_ids: Vec<u32> = (0..MAX_VFX_DRAWS as u32).collect();
        let draw_id_vb = create_immutable_buffer(
            device,
            cast_slice(&draw_ids),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<VfxFrameCb>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_frame = None;
        // SAFETY: The aligned constant buffer descriptor and writable COM output slot live through creation.
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_frame))?;
        }
        let cb_frame = cb_frame.ok_or_else(|| anyhow!("Failed creating VFX frame CB"))?;

        let draw_buf_desc = D3D11_BUFFER_DESC {
            ByteWidth: (MAX_VFX_DRAWS * size_of::<VfxDrawData>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<VfxDrawData>() as u32,
        };
        let mut draw_buf = None;
        let mut draw_srv = None;
        // SAFETY: The SRV selects the buffer union member and its element count matches the structured buffer allocation.
        unsafe {
            device.CreateBuffer(&draw_buf_desc, None, Some(&mut draw_buf))?;
            let db = draw_buf.unwrap();
            let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                ..Default::default()
            };
            srv_desc.Anonymous.Buffer.Anonymous2.NumElements = MAX_VFX_DRAWS as u32;
            device.CreateShaderResourceView(&db, Some(&srv_desc), Some(&mut draw_srv))?;
            draw_buf = Some(db);
        }
        Ok(Self {
            dynamic_vb,
            draw_id_vb,
            cb_frame,
            draw_buf: draw_buf.unwrap(),
            draw_srv: draw_srv.unwrap(),
        })
    }
}
pub(super) struct BlendStates {
    pub(super) bs_vfx_additive: ID3D11BlendState,
    pub(super) bs_vfx_screen: ID3D11BlendState,
    pub(super) bs_vfx_subtract: ID3D11BlendState,
    pub(super) bs_vfx_multiply: ID3D11BlendState,
    pub(super) bs_vfx_alpha_pre9: ID3D11BlendState,
    pub(super) bs_native_additive: ID3D11BlendState,
    pub(super) bs_native_subtract: ID3D11BlendState,
    pub(super) bs_gbuffer_decal: ID3D11BlendState,
}
impl BlendStates {
    pub(super) fn create(device: &ID3D11Device) -> Result<Self> {
        let make_blend = |src_rgb: D3D11_BLEND,
                          dst_rgb: D3D11_BLEND,
                          op_rgb: D3D11_BLEND_OP,
                          src_a: D3D11_BLEND,
                          dst_a: D3D11_BLEND|
         -> Result<ID3D11BlendState> {
            let mut desc = D3D11_BLEND_DESC {
                IndependentBlendEnable: true.into(),
                ..Default::default()
            };
            desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: src_rgb,
                DestBlend: dst_rgb,
                BlendOp: op_rgb,
                SrcBlendAlpha: src_a,
                DestBlendAlpha: dst_a,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            desc.RenderTarget[1] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut state = None;
            // SAFETY: The blend descriptor is initialized and the writable COM output slot lives through the call.
            unsafe {
                device.CreateBlendState(&desc, Some(&mut state))?;
            }
            Ok(state.unwrap())
        };
        let bs_vfx_additive = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_screen = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_COLOR,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_subtract = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_REV_SUBTRACT,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_multiply = make_blend(
            D3D11_BLEND_DEST_COLOR,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_alpha_pre9 = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_INV_SRC_ALPHA,
        )?;
        let bs_native_additive = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_native_subtract = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_REV_SUBTRACT,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_gbuffer_decal = {
            let mut desc = D3D11_BLEND_DESC {
                IndependentBlendEnable: true.into(),
                ..Default::default()
            };
            // Target 0 (GBuf0 albedo): untouched
            desc.RenderTarget[0].RenderTargetWriteMask = 0;
            // Target 1 (GBuf1 normal.rg + gloss.b + flags.a): multiply Blue channel only
            desc.RenderTarget[1] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ZERO,
                DestBlend: D3D11_BLEND_SRC_COLOR,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_BLUE.0 as u8,
            };
            // Target 2 (GBuf2 material.rgb + shading_mode.a): alpha blend RGB, preserve GB2.a!
            desc.RenderTarget[2] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut state = None;
            // SAFETY: All render target blend entries and the writable output slot are initialized.
            unsafe {
                device.CreateBlendState(&desc, Some(&mut state))?;
            }
            state.unwrap()
        };
        Ok(Self {
            bs_vfx_additive,
            bs_vfx_screen,
            bs_vfx_subtract,
            bs_vfx_multiply,
            bs_vfx_alpha_pre9,
            bs_native_additive,
            bs_native_subtract,
            bs_gbuffer_decal,
        })
    }
}
