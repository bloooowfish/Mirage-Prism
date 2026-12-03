use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use half::f16;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11Device,
    ID3D11InputLayout, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_SINT, DXGI_SAMPLE_DESC,
};
use windows::core::{PCSTR, s};

use super::loader::LoadedApricotPackage;
use super::scene_keys::{APRICOT_KEY_COLOR1_EN, APRICOT_PASS_0, APRICOT_VAL_COLOR1_ON};
use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::compile_hlsl;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ApricotPowderVertex {
    pub local_pos: [f32; 3], // [cx * sx, cy * sy, depth_offset]
    pub rot_xyz: [f32; 3],
    pub world_center: [f32; 3],
    pub uv: [f32; 2],
    pub color_int4: [i32; 4], // round(color_sqrt * 1000.0)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ApricotShapeVertex {
    pub pos_depth: [f32; 4],    // [wx, wy, wz, depth_offset]
    pub color_int4: [i32; 4],   // round(color_sqrt * 1000.0)
    pub uv0_uv1_int4: [i32; 4], // round([u0, v0, u1, v1] * 1000.0)
    pub uv2_uv3_int4: [i32; 4], // round([u2, v2, u3, v3] * 1000.0)
    pub dist_param: [f32; 4],   // [dist_power, dist_power, 1.0, 0.0]
}

const MODEL_STUB_VS_HLSL: &str = r#"
struct In {
    float4 p : POSITION;
    float4 n : NORMAL;
    float4 t : TANGENT;
    float4 c : COLOR;
    float4 u0 : TEXCOORD0;
    float4 u1 : TEXCOORD1;
};
float4 VSMain(In i) : SV_Position { return i.p + i.n * 0.0 + i.t * 0.0 + i.c * 0.0 + i.u0 * 0.0 + i.u1 * 0.0; }
"#;

const POWDER_STUB_VS_HLSL: &str = r#"
struct In {
    float3 p : POSITION;
    float3 u0 : TEXCOORD0;
    float3 u1 : TEXCOORD1;
    float2 u2 : TEXCOORD2;
    int4 u3 : TEXCOORD3;
};
float4 VSMain(In i) : SV_Position { return float4(i.p + i.u0 * 0.0 + i.u1 * 0.0, 1.0) + float4(i.u2, 0.0, 0.0) * 0.0 + (float4)i.u3 * 0.0; }
"#;

const SHAPE_STUB_VS_HLSL: &str = r#"
struct In {
    float4 p : POSITION;
    int4 u0 : TEXCOORD0;
    int4 u1 : TEXCOORD1;
    int4 u2 : TEXCOORD2;
    float4 u3 : TEXCOORD3;
};
float4 VSMain(In i) : SV_Position { return i.p + (float4)i.u0 * 0.0 + (float4)i.u1 * 0.0 + (float4)i.u2 * 0.0 + i.u3 * 0.0; }
"#;

const DECAL_STUB_VS_HLSL: &str = r#"
float4 VSMain(float4 p : POSITION) : SV_Position { return p; }
"#;

const fn vertex_elem(
    semantic: PCSTR,
    index: u32,
    format: DXGI_FORMAT,
    offset: u32,
) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC {
        SemanticName: semantic,
        SemanticIndex: index,
        Format: format,
        InputSlot: 0,
        AlignedByteOffset: offset,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    }
}

pub(super) fn build_model_layout(
    device: &ID3D11Device,
    model_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = model_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(1)
            .or_else(|| pkg.pkg.vertex_shaders.bytecode(0))
            .ok_or_else(|| anyhow!("apricot_model missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(MODEL_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            vertex_elem(s!("POSITION"), 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0),
            vertex_elem(s!("NORMAL"), 0, DXGI_FORMAT_R8G8B8A8_UNORM, 8),
            vertex_elem(s!("TANGENT"), 0, DXGI_FORMAT_R8G8B8A8_UNORM, 12),
            vertex_elem(s!("COLOR"), 0, DXGI_FORMAT_R8G8B8A8_UNORM, 16),
            vertex_elem(s!("TEXCOORD"), 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 20),
            vertex_elem(s!("TEXCOORD"), 1, DXGI_FORMAT_R16G16B16A16_FLOAT, 28),
        ],
    )
}

pub(super) fn build_powder_layout(
    device: &ID3D11Device,
    powder_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = powder_pkg {
        let pass = pkg
            .pkg
            .select_pass_weighted(
                &[(APRICOT_KEY_COLOR1_EN, APRICOT_VAL_COLOR1_ON)],
                &[APRICOT_KEY_COLOR1_EN],
                APRICOT_PASS_0,
            )
            .ok_or_else(|| anyhow!("apricot_powder missing Color1 pass"))?;
        pkg.pkg
            .vertex_shaders
            .bytecode(pass.vs_index as usize)
            .ok_or_else(|| anyhow!("apricot_powder missing Color1 VS bytecode"))?
    } else {
        stub_bc = compile_hlsl(POWDER_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            vertex_elem(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0),
            vertex_elem(s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 12),
            vertex_elem(s!("TEXCOORD"), 1, DXGI_FORMAT_R32G32B32_FLOAT, 24),
            vertex_elem(s!("TEXCOORD"), 2, DXGI_FORMAT_R32G32_FLOAT, 36),
            vertex_elem(s!("TEXCOORD"), 3, DXGI_FORMAT_R32G32B32A32_SINT, 44),
        ],
    )
}

pub(super) fn build_shape_layout(
    device: &ID3D11Device,
    shape_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = shape_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(4)
            .or_else(|| pkg.pkg.vertex_shaders.bytecode(0))
            .ok_or_else(|| anyhow!("apricot_shape missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(SHAPE_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            vertex_elem(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0),
            vertex_elem(s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32B32A32_SINT, 16),
            vertex_elem(s!("TEXCOORD"), 1, DXGI_FORMAT_R32G32B32A32_SINT, 32),
            vertex_elem(s!("TEXCOORD"), 2, DXGI_FORMAT_R32G32B32A32_SINT, 48),
            vertex_elem(s!("TEXCOORD"), 3, DXGI_FORMAT_R32G32B32A32_FLOAT, 64),
        ],
    )
}

pub(super) fn build_decal_layout(
    device: &ID3D11Device,
    decal_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = decal_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(0)
            .ok_or_else(|| anyhow!("apricot_decal missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(DECAL_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[vertex_elem(
            s!("POSITION"),
            0,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            0,
        )],
    )
}

fn create_input_layout(
    device: &ID3D11Device,
    vs_bc: &[u8],
    elems: &[D3D11_INPUT_ELEMENT_DESC],
) -> Result<ID3D11InputLayout> {
    let mut out = None;
    // SAFETY: The input layout descriptors use static semantic names and the shader bytecode is borrowed for this call.
    unsafe {
        device.CreateInputLayout(elems, vs_bc, Some(&mut out))?;
    }
    out.ok_or_else(|| anyhow!("CreateInputLayout returned null for Apricot shader"))
}

pub(super) fn create_dynamic_vb(device: &ID3D11Device, byte_width: usize) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut out = None;
    // SAFETY: The dynamic vertex buffer requires no initial data and the COM output slot is live.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut out))?;
    }
    out.ok_or_else(|| anyhow!("CreateBuffer (dynamic Apricot VB) returned null"))
}

pub(super) fn create_decal_geometry(device: &ID3D11Device) -> Result<(ID3D11Buffer, ID3D11Buffer)> {
    let decal_verts: [[f32; 4]; 8] = [
        [-0.5, -0.5, -0.5, 1.0],
        [0.5, -0.5, -0.5, 1.0],
        [0.5, 0.5, -0.5, 1.0],
        [-0.5, 0.5, -0.5, 1.0],
        [-0.5, -0.5, 0.5, 1.0],
        [0.5, -0.5, 0.5, 1.0],
        [0.5, 0.5, 0.5, 1.0],
        [-0.5, 0.5, 0.5, 1.0],
    ];
    let decal_indices: [u16; 36] = [
        0, 2, 1, 0, 3, 2, // -Z
        4, 5, 6, 4, 6, 7, // +Z
        0, 7, 3, 0, 4, 7, // -X
        1, 2, 6, 1, 6, 5, // +X
        0, 1, 5, 0, 5, 4, // -Y
        3, 6, 2, 3, 7, 6, // +Y
    ];
    let decal_vb = create_immutable_buffer(
        device,
        cast_slice(&decal_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let decal_ib = create_immutable_buffer(
        device,
        cast_slice(&decal_indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    Ok((decal_vb, decal_ib))
}

pub(super) fn create_identity_dof_lut(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let pixel: [u16; 4] = [
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(1.0).to_bits(),
    ];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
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
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: std::mem::size_of_val(&pixel) as u32,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The 1x1 immutable texture reads one RGBA16F pixel and the SRV describes that texture.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (dof_lut) returned null"))?;
        let mut sdesc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        sdesc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&t, Some(&sdesc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (dof_lut) returned null"))
}
