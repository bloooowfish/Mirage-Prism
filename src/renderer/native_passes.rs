use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, ID3D11Buffer, ID3D11Device, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::core::s;

use crate::assets::GameAssets;
use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::ShaderCache;

pub(super) struct NativePasses {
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
    pub viewpos_vs: ID3D11VertexShader,
    pub viewpos_ps: ID3D11PixelShader,
    pub viewpos_layout: ID3D11InputLayout,
    pub dirshadow_vs: ID3D11VertexShader,
    pub dirshadow_ps: ID3D11PixelShader,
    pub dirshadow_layout: ID3D11InputLayout,
    pub dir_vs: ID3D11VertexShader,
    pub dir_ps: ID3D11PixelShader,
    pub dir_shadow_masked_ps: ID3D11PixelShader,
    pub dir_fake_spec_ps: [ID3D11PixelShader; 3],
    pub dir_layout: ID3D11InputLayout,
    pub point_vs: ID3D11VertexShader,
    pub point_vol_vs: ID3D11VertexShader,
    pub point_vol_layout: ID3D11InputLayout,
    pub point_ps: [ID3D11PixelShader; 3],
    pub point_shadow_ps: [ID3D11PixelShader; 3],
    pub point_shadow_noao_ps: [ID3D11PixelShader; 3],
    pub point_layout: ID3D11InputLayout,
    pub spot_vs: ID3D11VertexShader,
    pub spot_vol_vs: ID3D11VertexShader,
    pub spot_vol_layout: ID3D11InputLayout,
    pub spot_ps: [ID3D11PixelShader; 3],
    pub spot_shadow_ps: [ID3D11PixelShader; 3],
    pub spot_shadow_noao_ps: [ID3D11PixelShader; 3],
    pub spot_hard_ps: [ID3D11PixelShader; 3],
    pub spot_hard_shadow_ps: [ID3D11PixelShader; 3],
    pub spot_hard_shadow_noao_ps: [ID3D11PixelShader; 3],
    pub spot_layout: ID3D11InputLayout,
    pub plane_vs: ID3D11VertexShader,
    pub plane_ps: [ID3D11PixelShader; 3],
    pub plane_shadow_ps: [ID3D11PixelShader; 3],
    pub plane_shadow_noao_ps: [ID3D11PixelShader; 3],
    pub plane_gobo_ps: [ID3D11PixelShader; 3],
    pub plane_shadow_gobo_ps: [ID3D11PixelShader; 3],
    pub plane_shadow_gobo_noao_ps: [ID3D11PixelShader; 3],
    pub plane_layout: ID3D11InputLayout,
    pub line_vol_vs: ID3D11VertexShader,
    pub line_vol_layout: ID3D11InputLayout,
    pub line_ps: [ID3D11PixelShader; 3],
    pub line_shadow_ps: [ID3D11PixelShader; 3],
    pub line_shadow_noao_ps: [ID3D11PixelShader; 3],
    pub comp_vs: ID3D11VertexShader,
    pub comp_ps: ID3D11PixelShader,
    pub comp_layout: ID3D11InputLayout,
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
    verts.push([0.0, 0.0, 0.0]); // 0: apex
    verts.push([0.0, 0.0, 1.0]); // 1: base center
    for i in 0..SEGMENTS {
        let a = std::f32::consts::TAU * (i as f32 / SEGMENTS as f32);
        let (sa, ca) = a.sin_cos();
        verts.push([ca, sa, 1.0]);
    }
    let mut indices = Vec::with_capacity(SEGMENTS * 6);
    for i in 0..SEGMENTS {
        let i0 = 2 + i as u16;
        let i1 = 2 + ((i + 1) % SEGMENTS) as u16;
        // Outward side face & outward (+Z) base cap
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
        0, 3, 2, 0, 2, 1, // -Z
        4, 5, 6, 4, 6, 7, // +Z
        0, 4, 7, 0, 7, 3, // -X
        1, 2, 6, 1, 6, 5, // +X
        0, 1, 5, 0, 5, 4, // -Y
        3, 7, 6, 3, 6, 2, // +Y
    ];
    (verts, indices)
}

#[expect(
    clippy::too_many_lines,
    reason = "remediation: separate loading and initialization by native pipeline"
)]
pub(super) fn create_native_passes(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
) -> Result<NativePasses> {
    let quad_verts: [f32; 12] = [
        -1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
    ];
    let quad_indices: [u16; 6] = [1, 0, 2, 2, 3, 1];
    let comp_verts: [f32; 12] = [
        -1.0, -1.0, 0.5, 1.0, 3.0, -1.0, 0.5, 1.0, -1.0, 3.0, 0.5, 1.0,
    ];

    let quad_vb = create_immutable_buffer(
        device,
        cast_slice(&quad_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let quad_ib = create_immutable_buffer(
        device,
        cast_slice(&quad_indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let (sphere_verts, sphere_indices) = build_unit_sphere_mesh();
    let sphere_vb = create_immutable_buffer(
        device,
        cast_slice(&sphere_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let sphere_ib = create_immutable_buffer(
        device,
        cast_slice(&sphere_indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let sphere_index_count = sphere_indices.len() as u32;

    let (cone_verts, cone_indices) = build_unit_cone_mesh();
    let cone_vb = create_immutable_buffer(
        device,
        cast_slice(&cone_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let cone_ib = create_immutable_buffer(
        device,
        cast_slice(&cone_indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let cone_index_count = cone_indices.len() as u32;

    let (box_verts, box_indices) = build_unit_box_mesh();
    let box_vb = create_immutable_buffer(
        device,
        cast_slice(&box_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let box_ib = create_immutable_buffer(
        device,
        cast_slice(&box_indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let box_index_count = box_indices.len() as u32;

    let comp_vb = create_immutable_buffer(
        device,
        cast_slice(&comp_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;

    let create_pos3_layout = |vs_bc: &[u8]| -> Result<ID3D11InputLayout> {
        let elem = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let mut l = None;
        // SAFETY: The element descriptors borrow static semantic names; both layout bytes and shader signature live through creation.
        unsafe {
            device.CreateInputLayout(&[elem], vs_bc, Some(&mut l))?;
        }
        Ok(l.unwrap())
    };
    let create_pos4_layout = |vs_bc: &[u8]| -> Result<ID3D11InputLayout> {
        let elem = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let mut l = None;
        // SAFETY: The volume element and vertex signature are borrowed for CreateInputLayout, which copies the layout.
        unsafe {
            device.CreateInputLayout(&[elem], vs_bc, Some(&mut l))?;
        }
        Ok(l.unwrap())
    };

    shaders.load_shpk(assets, "createviewposition.shpk")?;
    let vp_vs_bc = shaders
        .get_shpk("createviewposition.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let viewpos_vs =
        shaders.get_or_create_vs(device, "shader/sm5/shpk/createviewposition.shpk", 0)?;
    let viewpos_ps =
        shaders.get_or_create_ps(device, "shader/sm5/shpk/createviewposition.shpk", 0)?;
    let viewpos_layout = create_pos3_layout(&vp_vs_bc)?;

    shaders.load_shpk(assets, "directionalshadow.shpk")?;
    let ds_vs_bc = shaders
        .get_shpk("directionalshadow.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let dirshadow_vs =
        shaders.get_or_create_vs(device, "shader/sm5/shpk/directionalshadow.shpk", 0)?;
    let dirshadow_ps =
        shaders.get_or_create_ps(device, "shader/sm5/shpk/directionalshadow.shpk", 2)?;
    let dirshadow_layout = create_pos3_layout(&ds_vs_bc)?;

    shaders.load_shpk(assets, "directionallighting.shpk")?;
    let dir_vs_bc = shaders
        .get_shpk("directionallighting.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let dir_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/directionallighting.shpk", 0)?;
    let dir_ps = shaders.get_or_create_ps(device, "shader/sm5/shpk/directionallighting.shpk", 1)?;
    let dir_shadow_masked_ps =
        shaders.get_or_create_ps(device, "shader/sm5/shpk/directionallighting.shpk", 2)?;
    let dir_fake_spec_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/directionallighting.shpk", 3)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/directionallighting.shpk", 6)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/directionallighting.shpk", 9)?,
    ];
    let dir_layout = create_pos3_layout(&dir_vs_bc)?;

    shaders.load_shpk(assets, "pointlighting.shpk")?;
    let point_vs_bc = shaders
        .get_shpk("pointlighting.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let point_vol_vs_bc = shaders
        .get_shpk("pointlighting.shpk")
        .unwrap()
        .vertex_shaders[2]
        .bytecode
        .clone();
    let point_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/pointlighting.shpk", 0)?;
    let point_vol_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/pointlighting.shpk", 2)?;
    let point_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 242)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 249)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 256)?,
    ];
    let point_shadow_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 247)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 254)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 261)?,
    ];
    let point_shadow_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 243)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 250)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/pointlighting.shpk", 257)?,
    ];
    let point_layout = create_pos3_layout(&point_vs_bc)?;
    let point_vol_layout = create_pos3_layout(&point_vol_vs_bc)?;

    shaders.load_shpk(assets, "spotlighting.shpk")?;
    let spot_vs_bc = shaders
        .get_shpk("spotlighting.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let spot_vol_vs_bc = shaders
        .get_shpk("spotlighting.shpk")
        .unwrap()
        .vertex_shaders[2]
        .bytecode
        .clone();
    let spot_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/spotlighting.shpk", 0)?;
    let spot_vol_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/spotlighting.shpk", 2)?;
    let spot_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 467)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 474)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 481)?,
    ];
    let spot_shadow_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 472)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 479)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 486)?,
    ];
    let spot_shadow_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 468)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 475)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 482)?,
    ];
    let spot_hard_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 446)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 453)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 460)?,
    ];
    let spot_hard_shadow_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 451)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 458)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 465)?,
    ];
    let spot_hard_shadow_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 447)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 454)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/spotlighting.shpk", 461)?,
    ];
    let spot_layout = create_pos3_layout(&spot_vs_bc)?;
    let spot_vol_layout = create_pos3_layout(&spot_vol_vs_bc)?;

    shaders.load_shpk(assets, "planelighting.shpk")?;
    let plane_vs_bc = shaders
        .get_shpk("planelighting.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let plane_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/planelighting.shpk", 0)?;
    let plane_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 123)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 130)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 137)?,
    ];
    let plane_shadow_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 128)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 135)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 142)?,
    ];
    let plane_shadow_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 124)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 131)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 138)?,
    ];
    let plane_gobo_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 174)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 181)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 188)?,
    ];
    let plane_shadow_gobo_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 179)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 186)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 193)?,
    ];
    let plane_shadow_gobo_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 175)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 182)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/planelighting.shpk", 189)?,
    ];
    let plane_layout = create_pos3_layout(&plane_vs_bc)?;

    shaders.load_shpk(assets, "linelighting.shpk")?;
    let line_vol_vs_bc = shaders
        .get_shpk("linelighting.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let line_vol_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/linelighting.shpk", 0)?;
    let line_vol_layout = create_pos3_layout(&line_vol_vs_bc)?;
    let line_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 97)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 104)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 111)?,
    ];
    let line_shadow_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 102)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 109)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 116)?,
    ];
    let line_shadow_noao_ps = [
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 98)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 105)?,
        shaders.get_or_create_ps(device, "shader/sm5/shpk/linelighting.shpk", 112)?,
    ];

    shaders.load_shpk(assets, "bg_composite.shpk")?;
    let comp_vs_bc = shaders
        .get_shpk("bg_composite.shpk")
        .unwrap()
        .vertex_shaders[0]
        .bytecode
        .clone();
    let comp_vs = shaders.get_or_create_vs(device, "shader/sm5/shpk/bg_composite.shpk", 0)?;
    let comp_ps = shaders.get_or_create_ps(device, "shader/sm5/shpk/bg_composite.shpk", 0)?;
    let comp_layout = create_pos4_layout(&comp_vs_bc)?;

    Ok(NativePasses {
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
        viewpos_vs,
        viewpos_ps,
        viewpos_layout,
        dirshadow_vs,
        dirshadow_ps,
        dirshadow_layout,
        dir_vs,
        dir_ps,
        dir_shadow_masked_ps,
        dir_fake_spec_ps,
        dir_layout,
        point_vs,
        point_vol_vs,
        point_vol_layout,
        point_ps,
        point_shadow_ps,
        point_shadow_noao_ps,
        point_layout,
        spot_vs,
        spot_vol_vs,
        spot_vol_layout,
        spot_ps,
        spot_shadow_ps,
        spot_shadow_noao_ps,
        spot_hard_ps,
        spot_hard_shadow_ps,
        spot_hard_shadow_noao_ps,
        spot_layout,
        plane_vs,
        plane_ps,
        plane_shadow_ps,
        plane_shadow_noao_ps,
        plane_gobo_ps,
        plane_shadow_gobo_ps,
        plane_shadow_gobo_noao_ps,
        plane_layout,
        line_vol_vs,
        line_vol_layout,
        line_ps,
        line_shadow_ps,
        line_shadow_noao_ps,
        comp_vs,
        comp_ps,
        comp_layout,
    })
}
