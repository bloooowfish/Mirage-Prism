use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, ID3D11Buffer, ID3D11Device, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::core::s;

use crate::assets::GameAssets;
use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::ShadowSoftness;

/// Retail `ShadowSoftness` (`0xA89D89F0`) pixel shader index tables (`[Linear, Quadratic, Cubic]`):
/// - Weak (`0x749F8AB2`): 1-tap `sample_c_lz`
/// - Strong (`0x99153FF0`): 9-tap rotated Poisson-disk PCF
/// - Strongest (`0x74FBE677`): 15-tap rotated Poisson-disk PCF (`linelighting` caps at 9-tap)
pub(crate) const POINT_SHADOW_WEAK_PS_INDICES: [u32; 3] = [247, 254, 261];
pub(crate) const POINT_SHADOW_WEAK_NOAO_PS_INDICES: [u32; 3] = [243, 250, 257];
pub(crate) const POINT_SHADOW_PS_INDICES: [u32; 3] = [266, 271, 276];
pub(crate) const POINT_SHADOW_NOAO_PS_INDICES: [u32; 3] = [263, 268, 273];
pub(crate) const POINT_SHADOW_STRONGEST_PS_INDICES: [u32; 3] = [281, 286, 291];
pub(crate) const POINT_SHADOW_STRONGEST_NOAO_PS_INDICES: [u32; 3] = [278, 283, 288];

pub(crate) const SPOT_SHADOW_WEAK_PS_INDICES: [u32; 3] = [472, 479, 486];
pub(crate) const SPOT_SHADOW_WEAK_NOAO_PS_INDICES: [u32; 3] = [468, 475, 482];
pub(crate) const SPOT_HARD_SHADOW_WEAK_PS_INDICES: [u32; 3] = [451, 458, 465];
pub(crate) const SPOT_HARD_SHADOW_WEAK_NOAO_PS_INDICES: [u32; 3] = [447, 454, 461];
pub(crate) const SPOT_SHADOW_PS_INDICES: [u32; 3] = [548, 553, 558];
pub(crate) const SPOT_SHADOW_NOAO_PS_INDICES: [u32; 3] = [545, 550, 555];
pub(crate) const SPOT_HARD_SHADOW_PS_INDICES: [u32; 3] = [533, 538, 543];
pub(crate) const SPOT_HARD_SHADOW_NOAO_PS_INDICES: [u32; 3] = [530, 535, 540];
pub(crate) const SPOT_SHADOW_STRONGEST_PS_INDICES: [u32; 3] = [608, 613, 618];
pub(crate) const SPOT_SHADOW_STRONGEST_NOAO_PS_INDICES: [u32; 3] = [605, 610, 615];
pub(crate) const SPOT_HARD_SHADOW_STRONGEST_PS_INDICES: [u32; 3] = [593, 598, 603];
pub(crate) const SPOT_HARD_SHADOW_STRONGEST_NOAO_PS_INDICES: [u32; 3] = [590, 595, 600];

pub(crate) const PLANE_SHADOW_WEAK_PS_INDICES: [u32; 3] = [128, 135, 142];
pub(crate) const PLANE_SHADOW_WEAK_NOAO_PS_INDICES: [u32; 3] = [124, 131, 138];
pub(crate) const PLANE_SHADOW_GOBO_WEAK_PS_INDICES: [u32; 3] = [179, 186, 193];
pub(crate) const PLANE_SHADOW_GOBO_WEAK_NOAO_PS_INDICES: [u32; 3] = [175, 182, 189];
pub(crate) const PLANE_SHADOW_PS_INDICES: [u32; 3] = [147, 152, 157];
pub(crate) const PLANE_SHADOW_NOAO_PS_INDICES: [u32; 3] = [144, 149, 154];
pub(crate) const PLANE_SHADOW_GOBO_PS_INDICES: [u32; 3] = [198, 203, 208];
pub(crate) const PLANE_SHADOW_GOBO_NOAO_PS_INDICES: [u32; 3] = [195, 200, 205];
pub(crate) const PLANE_SHADOW_STRONGEST_PS_INDICES: [u32; 3] = [162, 167, 172];
pub(crate) const PLANE_SHADOW_STRONGEST_NOAO_PS_INDICES: [u32; 3] = [159, 164, 169];
pub(crate) const PLANE_SHADOW_GOBO_STRONGEST_PS_INDICES: [u32; 3] = [213, 218, 223];
pub(crate) const PLANE_SHADOW_GOBO_STRONGEST_NOAO_PS_INDICES: [u32; 3] = [210, 215, 220];

pub(crate) const LINE_SHADOW_WEAK_PS_INDICES: [u32; 3] = [102, 109, 116];
pub(crate) const LINE_SHADOW_WEAK_NOAO_PS_INDICES: [u32; 3] = [98, 105, 112];
pub(crate) const LINE_SHADOW_PS_INDICES: [u32; 3] = [121, 126, 131];
pub(crate) const LINE_SHADOW_NOAO_PS_INDICES: [u32; 3] = [118, 123, 128];

pub(crate) struct ShadowSoftnessPs {
    variants: [[ID3D11PixelShader; 3]; 3],
}

impl ShadowSoftnessPs {
    pub fn get(&self, softness: ShadowSoftness, falloff_idx: usize) -> &ID3D11PixelShader {
        &self.variants[softness.index()][falloff_idx.min(2)]
    }
}

pub(super) struct NativePassMeshes {
    pub quad_vb: ID3D11Buffer,
    pub quad_ib: ID3D11Buffer,
    pub sphere_vb: ID3D11Buffer,
    pub sphere_ib: ID3D11Buffer,
    pub sphere_index_count: u32,
    pub cone_vb: ID3D11Buffer,
    pub cone_ib: ID3D11Buffer,
    pub cone_index_count: u32,
    pub box_vb: ID3D11Buffer,
    pub box_ib: ID3D11Buffer,
    pub box_index_count: u32,
    pub comp_vb: ID3D11Buffer,
}

pub(super) struct ViewPosPassShaders {
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub layout: ID3D11InputLayout,
}

pub(super) struct DirLightPassShaders {
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub shadow_masked_ps: ID3D11PixelShader,
    pub fake_spec_ps: [ID3D11PixelShader; 3],
    pub layout: ID3D11InputLayout,
}

pub(super) struct PointLightPassShaders {
    pub vs: ID3D11VertexShader,
    pub vol_vs: ID3D11VertexShader,
    pub vol_layout: ID3D11InputLayout,
    pub ps: [ID3D11PixelShader; 3],
    pub shadow_ps: ShadowSoftnessPs,
    pub shadow_noao_ps: ShadowSoftnessPs,
    pub layout: ID3D11InputLayout,
}

pub(super) struct SpotLightPassShaders {
    pub vs: ID3D11VertexShader,
    pub vol_vs: ID3D11VertexShader,
    pub vol_layout: ID3D11InputLayout,
    pub ps: [ID3D11PixelShader; 3],
    pub shadow_ps: ShadowSoftnessPs,
    pub shadow_noao_ps: ShadowSoftnessPs,
    pub hard_ps: [ID3D11PixelShader; 3],
    pub hard_shadow_ps: ShadowSoftnessPs,
    pub hard_shadow_noao_ps: ShadowSoftnessPs,
    pub layout: ID3D11InputLayout,
}

pub(super) struct PlaneLightPassShaders {
    pub vs: ID3D11VertexShader,
    pub ps: [ID3D11PixelShader; 3],
    pub shadow_ps: ShadowSoftnessPs,
    pub shadow_noao_ps: ShadowSoftnessPs,
    pub gobo_ps: [ID3D11PixelShader; 3],
    pub shadow_gobo_ps: ShadowSoftnessPs,
    pub shadow_gobo_noao_ps: ShadowSoftnessPs,
    pub layout: ID3D11InputLayout,
}

pub(super) struct LineLightPassShaders {
    pub vol_vs: ID3D11VertexShader,
    pub vol_layout: ID3D11InputLayout,
    pub ps: [ID3D11PixelShader; 3],
    pub shadow_ps: ShadowSoftnessPs,
    pub shadow_noao_ps: ShadowSoftnessPs,
}

pub(super) struct CompositePassShaders {
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub layout: ID3D11InputLayout,
}

pub(super) struct NativePasses {
    pub meshes: NativePassMeshes,
    pub viewpos: ViewPosPassShaders,
    pub dir: DirLightPassShaders,
    pub point: PointLightPassShaders,
    pub spot: SpotLightPassShaders,
    pub plane: PlaneLightPassShaders,
    pub line: LineLightPassShaders,
    pub comp: CompositePassShaders,
}

/// Generates a unit sphere (`radius = 1.0`) with outward CCW triangle winding.
pub(crate) fn build_unit_sphere_mesh() -> (Vec<[f32; 3]>, Vec<u16>) {
    const STACKS: usize = 12;
    const SLICES: usize = 16;
    let mut verts = Vec::with_capacity((STACKS + 1) * (SLICES + 1));
    let mut indices = Vec::with_capacity(STACKS * SLICES * 6);

    for st in 0..=STACKS {
        let phi = std::f32::consts::PI * (st as f32 / STACKS as f32);
        let (sp, cp) = phi.sin_cos();
        for sl in 0..=SLICES {
            let theta = std::f32::consts::TAU * (sl as f32 / SLICES as f32);
            let (stheta, ctheta) = theta.sin_cos();
            verts.push([sp * ctheta, cp, sp * stheta]);
        }
    }

    let stride = (SLICES + 1) as u16;
    for st in 0..STACKS as u16 {
        for sl in 0..SLICES as u16 {
            let v00 = st * stride + sl;
            let v01 = v00 + 1;
            let v10 = (st + 1) * stride + sl;
            let v11 = v10 + 1;
            if st != 0 {
                indices.extend_from_slice(&[v00, v01, v11]);
            }
            if st != (STACKS as u16 - 1) {
                indices.extend_from_slice(&[v00, v11, v10]);
            }
        }
    }
    (verts, indices)
}

/// Generates a unit cone (`apex = (0,0,0)`, base disk at `z = +1.0` with `radius = 1.0`)
/// using outward CCW triangle winding.
pub(crate) fn build_unit_cone_mesh() -> (Vec<[f32; 3]>, Vec<u16>) {
    use super::culling::light_volume::CONE_SEGMENTS as SEGMENTS;
    let mut verts = Vec::with_capacity(SEGMENTS + 2);
    verts.push([0.0, 0.0, 0.0]);
    verts.push([0.0, 0.0, 1.0]);
    for i in 0..SEGMENTS {
        let a = std::f32::consts::TAU * (i as f32 / SEGMENTS as f32);
        let (sa, ca) = a.sin_cos();
        verts.push([ca, sa, 1.0]);
    }
    let mut indices = Vec::with_capacity(SEGMENTS * 6);
    for i in 0..SEGMENTS {
        let i0 = 2 + i as u16;
        let i1 = 2 + ((i + 1) % SEGMENTS) as u16;
        indices.extend_from_slice(&[0, i1, i0]);
        indices.extend_from_slice(&[1, i0, i1]);
    }
    (verts, indices)
}

/// Generates a unit cube (`[-0.5, +0.5]^3`) using outward CCW triangle winding.
pub(crate) fn build_unit_box_mesh() -> (Vec<[f32; 3]>, Vec<u16>) {
    let verts = vec![
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let indices = vec![
        0, 3, 2, 0, 2, 1, 4, 5, 6, 4, 6, 7, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5, 0, 1, 5, 0, 5, 4,
        3, 7, 6, 3, 6, 2,
    ];
    (verts, indices)
}

fn create_pos_layout(
    device: &ID3D11Device,
    vs_bc: &[u8],
    format: DXGI_FORMAT,
) -> Result<ID3D11InputLayout> {
    let elem = D3D11_INPUT_ELEMENT_DESC {
        SemanticName: s!("POSITION"),
        SemanticIndex: 0,
        Format: format,
        InputSlot: 0,
        AlignedByteOffset: 0,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    };
    let mut layout = None;
    // SAFETY: `elem` uses a static semantic string and `vs_bc` lives for `CreateInputLayout`.
    unsafe {
        device.CreateInputLayout(&[elem], vs_bc, Some(&mut layout))?;
    }
    Ok(layout.unwrap())
}

fn load_ps3(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
    shpk: &str,
    idx: [u32; 3],
) -> Result<[ID3D11PixelShader; 3]> {
    Ok([
        shaders.get_or_create_ps(device, shpk, idx[0])?,
        shaders.get_or_create_ps(device, shpk, idx[1])?,
        shaders.get_or_create_ps(device, shpk, idx[2])?,
    ])
}

fn load_soft(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
    shpk: &str,
    weak: [u32; 3],
    strong: [u32; 3],
    strongest: [u32; 3],
) -> Result<ShadowSoftnessPs> {
    Ok(ShadowSoftnessPs {
        variants: [
            load_ps3(device, shaders, shpk, weak)?,
            load_ps3(device, shaders, shpk, strong)?,
            load_ps3(device, shaders, shpk, strongest)?,
        ],
    })
}

fn create_mesh_vb_ib(
    device: &ID3D11Device,
    verts: &[[f32; 3]],
    indices: &[u16],
) -> Result<(ID3D11Buffer, ID3D11Buffer, u32)> {
    let vb = create_immutable_buffer(
        device,
        cast_slice(verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let ib = create_immutable_buffer(
        device,
        cast_slice(indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    Ok((vb, ib, indices.len() as u32))
}

fn create_pass_meshes(device: &ID3D11Device) -> Result<NativePassMeshes> {
    let quad_verts: [[f32; 3]; 4] = [
        [-1.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [-1.0, -1.0, 1.0],
        [1.0, -1.0, 1.0],
    ];
    let quad_indices: [u16; 6] = [1, 0, 2, 2, 3, 1];
    let comp_verts: [f32; 12] = [
        -1.0, -1.0, 0.5, 1.0, 3.0, -1.0, 0.5, 1.0, -1.0, 3.0, 0.5, 1.0,
    ];
    let (quad_vb, quad_ib, _) = create_mesh_vb_ib(device, &quad_verts, &quad_indices)?;
    let (sphere_verts, sphere_indices) = build_unit_sphere_mesh();
    let (sphere_vb, sphere_ib, sphere_index_count) =
        create_mesh_vb_ib(device, &sphere_verts, &sphere_indices)?;
    let (cone_verts, cone_indices) = build_unit_cone_mesh();
    let (cone_vb, cone_ib, cone_index_count) =
        create_mesh_vb_ib(device, &cone_verts, &cone_indices)?;
    let (box_verts, box_indices) = build_unit_box_mesh();
    let (box_vb, box_ib, box_index_count) = create_mesh_vb_ib(device, &box_verts, &box_indices)?;
    let comp_vb = create_immutable_buffer(
        device,
        cast_slice(&comp_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    Ok(NativePassMeshes {
        quad_vb,
        quad_ib,
        sphere_vb,
        sphere_ib,
        sphere_index_count,
        cone_vb,
        cone_ib,
        cone_index_count,
        box_vb,
        box_ib,
        box_index_count,
        comp_vb,
    })
}

fn vs_bytecode(shaders: &ShaderCache, shpk_name: &str, vs_index: usize) -> Vec<u8> {
    shaders.get_shpk(shpk_name).unwrap().vertex_shaders[vs_index]
        .bytecode
        .clone()
}

fn load_viewpos_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<ViewPosPassShaders> {
    let shpk = "shader/sm5/shpk/createviewposition.shpk";
    shaders.load_shpk(assets, "createviewposition.shpk")?;
    let vs_bc = vs_bytecode(shaders, "createviewposition.shpk", 0);
    Ok(ViewPosPassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        ps: shaders.get_or_create_ps(device, shpk, 0)?,
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
    })
}

fn load_dir_light_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<DirLightPassShaders> {
    let shpk = "shader/sm5/shpk/directionallighting.shpk";
    shaders.load_shpk(assets, "directionallighting.shpk")?;
    let vs_bc = vs_bytecode(shaders, "directionallighting.shpk", 0);
    Ok(DirLightPassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        ps: shaders.get_or_create_ps(device, shpk, 1)?,
        shadow_masked_ps: shaders.get_or_create_ps(device, shpk, 2)?,
        fake_spec_ps: [
            shaders.get_or_create_ps(device, shpk, 3)?,
            shaders.get_or_create_ps(device, shpk, 6)?,
            shaders.get_or_create_ps(device, shpk, 9)?,
        ],
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
    })
}

fn load_point_light_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<PointLightPassShaders> {
    let shpk = "shader/sm5/shpk/pointlighting.shpk";
    shaders.load_shpk(assets, "pointlighting.shpk")?;
    let vs_bc = vs_bytecode(shaders, "pointlighting.shpk", 0);
    let vol_vs_bc = vs_bytecode(shaders, "pointlighting.shpk", 2);
    Ok(PointLightPassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        vol_vs: shaders.get_or_create_vs(device, shpk, 2)?,
        ps: load_ps3(device, shaders, shpk, [242, 249, 256])?,
        shadow_ps: load_soft(
            device,
            shaders,
            shpk,
            POINT_SHADOW_WEAK_PS_INDICES,
            POINT_SHADOW_PS_INDICES,
            POINT_SHADOW_STRONGEST_PS_INDICES,
        )?,
        shadow_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            POINT_SHADOW_WEAK_NOAO_PS_INDICES,
            POINT_SHADOW_NOAO_PS_INDICES,
            POINT_SHADOW_STRONGEST_NOAO_PS_INDICES,
        )?,
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
        vol_layout: create_pos_layout(device, &vol_vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
    })
}

fn load_spot_light_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<SpotLightPassShaders> {
    let shpk = "shader/sm5/shpk/spotlighting.shpk";
    shaders.load_shpk(assets, "spotlighting.shpk")?;
    let vs_bc = vs_bytecode(shaders, "spotlighting.shpk", 0);
    let vol_vs_bc = vs_bytecode(shaders, "spotlighting.shpk", 2);
    Ok(SpotLightPassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        vol_vs: shaders.get_or_create_vs(device, shpk, 2)?,
        ps: load_ps3(device, shaders, shpk, [467, 474, 481])?,
        shadow_ps: load_soft(
            device,
            shaders,
            shpk,
            SPOT_SHADOW_WEAK_PS_INDICES,
            SPOT_SHADOW_PS_INDICES,
            SPOT_SHADOW_STRONGEST_PS_INDICES,
        )?,
        shadow_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            SPOT_SHADOW_WEAK_NOAO_PS_INDICES,
            SPOT_SHADOW_NOAO_PS_INDICES,
            SPOT_SHADOW_STRONGEST_NOAO_PS_INDICES,
        )?,
        hard_ps: load_ps3(device, shaders, shpk, [446, 453, 460])?,
        hard_shadow_ps: load_soft(
            device,
            shaders,
            shpk,
            SPOT_HARD_SHADOW_WEAK_PS_INDICES,
            SPOT_HARD_SHADOW_PS_INDICES,
            SPOT_HARD_SHADOW_STRONGEST_PS_INDICES,
        )?,
        hard_shadow_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            SPOT_HARD_SHADOW_WEAK_NOAO_PS_INDICES,
            SPOT_HARD_SHADOW_NOAO_PS_INDICES,
            SPOT_HARD_SHADOW_STRONGEST_NOAO_PS_INDICES,
        )?,
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
        vol_layout: create_pos_layout(device, &vol_vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
    })
}

fn load_plane_light_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<PlaneLightPassShaders> {
    let shpk = "shader/sm5/shpk/planelighting.shpk";
    shaders.load_shpk(assets, "planelighting.shpk")?;
    let vs_bc = vs_bytecode(shaders, "planelighting.shpk", 0);
    Ok(PlaneLightPassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        ps: load_ps3(device, shaders, shpk, [123, 130, 137])?,
        shadow_ps: load_soft(
            device,
            shaders,
            shpk,
            PLANE_SHADOW_WEAK_PS_INDICES,
            PLANE_SHADOW_PS_INDICES,
            PLANE_SHADOW_STRONGEST_PS_INDICES,
        )?,
        shadow_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            PLANE_SHADOW_WEAK_NOAO_PS_INDICES,
            PLANE_SHADOW_NOAO_PS_INDICES,
            PLANE_SHADOW_STRONGEST_NOAO_PS_INDICES,
        )?,
        gobo_ps: load_ps3(device, shaders, shpk, [174, 181, 188])?,
        shadow_gobo_ps: load_soft(
            device,
            shaders,
            shpk,
            PLANE_SHADOW_GOBO_WEAK_PS_INDICES,
            PLANE_SHADOW_GOBO_PS_INDICES,
            PLANE_SHADOW_GOBO_STRONGEST_PS_INDICES,
        )?,
        shadow_gobo_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            PLANE_SHADOW_GOBO_WEAK_NOAO_PS_INDICES,
            PLANE_SHADOW_GOBO_NOAO_PS_INDICES,
            PLANE_SHADOW_GOBO_STRONGEST_NOAO_PS_INDICES,
        )?,
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
    })
}

fn load_line_light_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<LineLightPassShaders> {
    let shpk = "shader/sm5/shpk/linelighting.shpk";
    shaders.load_shpk(assets, "linelighting.shpk")?;
    let vol_vs_bc = vs_bytecode(shaders, "linelighting.shpk", 0);
    Ok(LineLightPassShaders {
        vol_vs: shaders.get_or_create_vs(device, shpk, 0)?,
        vol_layout: create_pos_layout(device, &vol_vs_bc, DXGI_FORMAT_R32G32B32_FLOAT)?,
        ps: load_ps3(device, shaders, shpk, [97, 104, 111])?,
        shadow_ps: load_soft(
            device,
            shaders,
            shpk,
            LINE_SHADOW_WEAK_PS_INDICES,
            LINE_SHADOW_PS_INDICES,
            LINE_SHADOW_PS_INDICES,
        )?,
        shadow_noao_ps: load_soft(
            device,
            shaders,
            shpk,
            LINE_SHADOW_WEAK_NOAO_PS_INDICES,
            LINE_SHADOW_NOAO_PS_INDICES,
            LINE_SHADOW_NOAO_PS_INDICES,
        )?,
    })
}

fn load_composite_shaders(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<CompositePassShaders> {
    let shpk = "shader/sm5/shpk/bg_composite.shpk";
    shaders.load_shpk(assets, "bg_composite.shpk")?;
    let vs_bc = vs_bytecode(shaders, "bg_composite.shpk", 0);
    Ok(CompositePassShaders {
        vs: shaders.get_or_create_vs(device, shpk, 0)?,
        ps: shaders.get_or_create_ps(device, shpk, 0)?,
        layout: create_pos_layout(device, &vs_bc, DXGI_FORMAT_R32G32B32A32_FLOAT)?,
    })
}

pub(super) fn create_native_passes(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<NativePasses> {
    preload_native_pass_shaders(device, assets, shaders)?;
    Ok(NativePasses {
        meshes: create_pass_meshes(device)?,
        viewpos: load_viewpos_shaders(device, assets, shaders)?,
        dir: load_dir_light_shaders(device, assets, shaders)?,
        point: load_point_light_shaders(device, assets, shaders)?,
        spot: load_spot_light_shaders(device, assets, shaders)?,
        plane: load_plane_light_shaders(device, assets, shaders)?,
        line: load_line_light_shaders(device, assets, shaders)?,
        comp: load_composite_shaders(device, assets, shaders)?,
    })
}

enum PreloadedNativeShader {
    Vs(String, u32, ID3D11VertexShader),
    Ps(String, u32, ID3D11PixelShader),
}

fn push_native_stage_job(
    shaders: &ShaderCache,
    jobs: &mut Vec<(String, bool, u32, Vec<u8>)>,
    shpk: &str,
    is_vs: bool,
    idx: u32,
) {
    let already_cached = if is_vs {
        shaders.has_vs(shpk, idx)
    } else {
        shaders.has_ps(shpk, idx)
    };
    if already_cached {
        return;
    }
    let Some(pkg) = shaders.get_shpk(shpk) else {
        return;
    };
    let bc = if is_vs {
        pkg.vertex_shaders.bytecode(idx as usize)
    } else {
        pkg.pixel_shaders.bytecode(idx as usize)
    };
    if let Some(bc) = bc {
        jobs.push((shpk.to_string(), is_vs, idx, bc.to_vec()));
    }
}

fn collect_native_stage_jobs(shaders: &ShaderCache) -> Vec<(String, bool, u32, Vec<u8>)> {
    let mut stage_jobs: Vec<(String, bool, u32, Vec<u8>)> = Vec::with_capacity(120);

    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/createviewposition.shpk",
        true,
        0,
    );
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/createviewposition.shpk",
        false,
        0,
    );
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/directionallighting.shpk",
        true,
        0,
    );
    for idx in [1, 2, 3, 6, 9] {
        push_native_stage_job(
            shaders,
            &mut stage_jobs,
            "shader/sm5/shpk/directionallighting.shpk",
            false,
            idx,
        );
    }
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/bg_composite.shpk",
        true,
        0,
    );
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/bg_composite.shpk",
        false,
        0,
    );
    for shpk in [
        "shader/sm5/shpk/pointlighting.shpk",
        "shader/sm5/shpk/spotlighting.shpk",
    ] {
        push_native_stage_job(shaders, &mut stage_jobs, shpk, true, 0);
        push_native_stage_job(shaders, &mut stage_jobs, shpk, true, 2);
    }
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/planelighting.shpk",
        true,
        0,
    );
    push_native_stage_job(
        shaders,
        &mut stage_jobs,
        "shader/sm5/shpk/linelighting.shpk",
        true,
        0,
    );

    for idx in [242, 249, 256]
        .into_iter()
        .chain(POINT_SHADOW_WEAK_PS_INDICES)
        .chain(POINT_SHADOW_PS_INDICES)
        .chain(POINT_SHADOW_STRONGEST_PS_INDICES)
        .chain(POINT_SHADOW_WEAK_NOAO_PS_INDICES)
        .chain(POINT_SHADOW_NOAO_PS_INDICES)
        .chain(POINT_SHADOW_STRONGEST_NOAO_PS_INDICES)
    {
        push_native_stage_job(
            shaders,
            &mut stage_jobs,
            "shader/sm5/shpk/pointlighting.shpk",
            false,
            idx,
        );
    }
    for idx in [467, 474, 481, 446, 453, 460]
        .into_iter()
        .chain(SPOT_SHADOW_WEAK_PS_INDICES)
        .chain(SPOT_SHADOW_PS_INDICES)
        .chain(SPOT_SHADOW_STRONGEST_PS_INDICES)
        .chain(SPOT_SHADOW_WEAK_NOAO_PS_INDICES)
        .chain(SPOT_SHADOW_NOAO_PS_INDICES)
        .chain(SPOT_SHADOW_STRONGEST_NOAO_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_WEAK_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_STRONGEST_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_WEAK_NOAO_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_NOAO_PS_INDICES)
        .chain(SPOT_HARD_SHADOW_STRONGEST_NOAO_PS_INDICES)
    {
        push_native_stage_job(
            shaders,
            &mut stage_jobs,
            "shader/sm5/shpk/spotlighting.shpk",
            false,
            idx,
        );
    }
    for idx in [123, 130, 137, 174, 181, 188]
        .into_iter()
        .chain(PLANE_SHADOW_WEAK_PS_INDICES)
        .chain(PLANE_SHADOW_PS_INDICES)
        .chain(PLANE_SHADOW_STRONGEST_PS_INDICES)
        .chain(PLANE_SHADOW_WEAK_NOAO_PS_INDICES)
        .chain(PLANE_SHADOW_NOAO_PS_INDICES)
        .chain(PLANE_SHADOW_STRONGEST_NOAO_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_WEAK_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_STRONGEST_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_WEAK_NOAO_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_NOAO_PS_INDICES)
        .chain(PLANE_SHADOW_GOBO_STRONGEST_NOAO_PS_INDICES)
    {
        push_native_stage_job(
            shaders,
            &mut stage_jobs,
            "shader/sm5/shpk/planelighting.shpk",
            false,
            idx,
        );
    }
    for idx in [97, 104, 111]
        .into_iter()
        .chain(LINE_SHADOW_WEAK_PS_INDICES)
        .chain(LINE_SHADOW_PS_INDICES)
        .chain(LINE_SHADOW_WEAK_NOAO_PS_INDICES)
        .chain(LINE_SHADOW_NOAO_PS_INDICES)
    {
        push_native_stage_job(
            shaders,
            &mut stage_jobs,
            "shader/sm5/shpk/linelighting.shpk",
            false,
            idx,
        );
    }
    stage_jobs
}

fn preload_native_pass_shaders(
    device: &ID3D11Device,
    assets: &GameAssets,
    shaders: &mut ShaderCache,
) -> Result<()> {
    use crate::assets::shpk::ShpkPackage;
    use crate::assets::{SqPackReaderPool, global_worker_pool};
    use crate::renderer::d3d_helpers::{create_ps_from_bc, create_vs_from_bc};
    use std::sync::Arc;

    const SHPK_PATHS: [&str; 7] = [
        "shader/sm5/shpk/createviewposition.shpk",
        "shader/sm5/shpk/directionallighting.shpk",
        "shader/sm5/shpk/pointlighting.shpk",
        "shader/sm5/shpk/spotlighting.shpk",
        "shader/sm5/shpk/planelighting.shpk",
        "shader/sm5/shpk/linelighting.shpk",
        "shader/sm5/shpk/bg_composite.shpk",
    ];
    let fast = assets.fast_sqpack();
    let mut shpk_jobs: Vec<_> = SHPK_PATHS
        .iter()
        .copied()
        .filter(|p| !shaders.has_shpk(p))
        .map(|p| (fast.locate(p), p))
        .collect();
    shpk_jobs.sort_by(|a, b| {
        let ka = a.0.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        let kb = b.0.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        ka.cmp(&kb)
    });
    if !shpk_jobs.is_empty() {
        let shpk_tasks: Vec<_> = shpk_jobs
            .into_iter()
            .map(|(loc, path)| {
                let fast_ref = Arc::clone(&fast);
                move |pool: &mut SqPackReaderPool| -> Result<(&'static str, ShpkPackage)> {
                    let bytes = match loc {
                        Some(loc) => fast_ref.read_location(&loc, pool)?,
                        None => fast_ref.read_with_pool(path, pool)?,
                    };
                    let pkg = ShpkPackage::parse_shared(path, Arc::from(bytes))?;
                    Ok((path, pkg))
                }
            })
            .collect();
        for res in global_worker_pool().run_all(shpk_tasks) {
            let (path, pkg) = res?;
            shaders.insert_shpk(path.to_string(), pkg);
        }
    }

    let stage_jobs = collect_native_stage_jobs(shaders);

    let dev = device.clone();
    let created: Vec<Result<PreloadedNativeShader>> =
        global_worker_pool().map_chunks(stage_jobs, move |chunk, _| {
            chunk
                .into_iter()
                .map(|(shpk, is_vs, idx, bc)| {
                    if is_vs {
                        create_vs_from_bc(&dev, &bc, &shpk)
                            .map(|vs| PreloadedNativeShader::Vs(shpk, idx, vs))
                    } else {
                        create_ps_from_bc(&dev, &bc, &shpk)
                            .map(|ps| PreloadedNativeShader::Ps(shpk, idx, ps))
                    }
                })
                .collect()
        });
    for item in created {
        match item? {
            PreloadedNativeShader::Vs(shpk, idx, vs) => shaders.insert_vs(shpk, idx, vs),
            PreloadedNativeShader::Ps(shpk, idx, ps) => shaders.insert_ps(shpk, idx, ps),
        }
    }
    Ok(())
}
