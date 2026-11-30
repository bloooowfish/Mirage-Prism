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
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_INSTANCE_DATA, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_USAGE_DYNAMIC,
    ID3D11Buffer, ID3D11Device, ID3D11InputLayout, ID3D11PixelShader, ID3D11ShaderResourceView,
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
        let (vs_bc, ps_bc) = std::thread::scope(|s| -> Result<_> {
            let t_vs = s.spawn(|| compile_hlsl(VFX_HLSL, "VSMain", "vs_5_0"));
            let ps_bc = compile_hlsl(VFX_HLSL, "PSMain", "ps_5_0")?;
            let vs_bc = t_vs
                .join()
                .map_err(|_| anyhow!("VFX HLSL compile worker panicked"))??;
            Ok((vs_bc, ps_bc))
        })?;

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
