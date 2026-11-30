use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_LINELIST, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VERTEX_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_USAGE_DYNAMIC, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32B32_FLOAT,
};
use windows::core::PCSTR;

use crate::renderer::d3d_helpers::{create_dynamic_cb, update_dynamic_buffer};
use crate::renderer::shaders::compile_hlsl;

const INITIAL_VB_VERTICES: usize = 8192;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct OverlayVertex {
    pub(crate) pos: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PrimCbData {
    view_proj: [f32; 16],
    light_dir: [f32; 4],
}

#[derive(Default)]
pub(crate) struct PrimitiveBatcher {
    pub(crate) triangles: Vec<OverlayVertex>,
    pub(crate) lines: Vec<OverlayVertex>,
}

impl PrimitiveBatcher {
    pub(crate) fn clear(&mut self) {
        self.triangles.clear();
        self.lines.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.triangles.is_empty() && self.lines.is_empty()
    }

    pub(crate) fn push_line(&mut self, a: Vec3, b: Vec3, color: [u8; 4]) {
        self.lines.push(OverlayVertex {
            pos: a.to_array(),
            normal: [0.0; 3],
            color,
        });
        self.lines.push(OverlayVertex {
            pos: b.to_array(),
            normal: [0.0; 3],
            color,
        });
    }

    pub(crate) fn push_tri_unlit(&mut self, a: Vec3, b: Vec3, c: Vec3, color: [u8; 4]) {
        self.triangles.push(OverlayVertex {
            pos: a.to_array(),
            normal: [0.0; 3],
            color,
        });
        self.triangles.push(OverlayVertex {
            pos: b.to_array(),
            normal: [0.0; 3],
            color,
        });
        self.triangles.push(OverlayVertex {
            pos: c.to_array(),
            normal: [0.0; 3],
            color,
        });
    }

    pub(crate) fn push_tri_shaded(&mut self, pos: [Vec3; 3], normals: [Vec3; 3], color: [u8; 4]) {
        for i in 0..3 {
            self.triangles.push(OverlayVertex {
                pos: pos[i].to_array(),
                normal: normals[i].to_array(),
                color,
            });
        }
    }

    pub(crate) fn push_quad_unlit(
        &mut self,
        p0: Vec3,
        p1: Vec3,
        p2: Vec3,
        p3: Vec3,
        color: [u8; 4],
    ) {
        self.push_tri_unlit(p0, p1, p2, color);
        self.push_tri_unlit(p0, p2, p3, color);
    }

    pub(crate) fn push_wire_circle(
        &mut self,
        center: Vec3,
        axes: [Vec3; 2],
        radius: f32,
        segments: usize,
        color: [u8; 4],
    ) {
        if segments < 3 || !radius.is_finite() || radius <= 1e-5 {
            return;
        }
        let step = std::f32::consts::TAU / segments as f32;
        let mut prev = center + axes[0] * radius;
        for i in 1..=segments {
            let ang = step * i as f32;
            let (s, c) = ang.sin_cos();
            let curr = center + (axes[0] * c + axes[1] * s) * radius;
            self.push_line(prev, curr, color);
            prev = curr;
        }
    }

    pub(crate) fn push_wire_box(&mut self, corners: &[Vec3; 8], color: [u8; 4]) {
        const EDGES: [(usize, usize); 12] = [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        for (a, b) in EDGES {
            self.push_line(corners[a], corners[b], color);
        }
    }

    pub(crate) fn push_wire_obb_brackets(
        &mut self,
        world: Mat4,
        lmin: Vec3,
        lmax: Vec3,
        color: [u8; 4],
    ) {
        if !world.is_finite() || !lmin.is_finite() || !lmax.is_finite() {
            return;
        }
        let bmin = lmin.min(lmax);
        let bmax = lmin.max(lmax);
        let local_ext = (bmax - bmin).max(Vec3::splat(0.02));
        let sx_len = world.x_axis.truncate().length().max(1e-4);
        let sy_len = world.y_axis.truncate().length().max(1e-4);
        let sz_len = world.z_axis.truncate().length().max(1e-4);
        let arm = Vec3::new(
            (local_ext.x * sx_len * 0.24).clamp(0.03, 0.22) / sx_len,
            (local_ext.y * sy_len * 0.24).clamp(0.03, 0.22) / sy_len,
            (local_ext.z * sz_len * 0.24).clamp(0.03, 0.22) / sz_len,
        );
        for ix in 0..2 {
            for iy in 0..2 {
                for iz in 0..2 {
                    let sx = if ix == 0 { 1.0 } else { -1.0 };
                    let sy = if iy == 0 { 1.0 } else { -1.0 };
                    let sz = if iz == 0 { 1.0 } else { -1.0 };
                    let c = Vec3::new(
                        if ix == 0 { bmin.x } else { bmax.x },
                        if iy == 0 { bmin.y } else { bmax.y },
                        if iz == 0 { bmin.z } else { bmax.z },
                    );
                    let wc = world.transform_point3(c);
                    self.push_line(
                        wc,
                        world.transform_point3(c + Vec3::X * (sx * arm.x)),
                        color,
                    );
                    self.push_line(
                        wc,
                        world.transform_point3(c + Vec3::Y * (sy * arm.y)),
                        color,
                    );
                    self.push_line(
                        wc,
                        world.transform_point3(c + Vec3::Z * (sz * arm.z)),
                        color,
                    );
                }
            }
        }
    }

    pub(crate) fn push_octahedron(&mut self, center: Vec3, radius: f32, color: [u8; 4]) {
        if !radius.is_finite() || radius <= 1e-5 {
            return;
        }
        let px = center + Vec3::X * radius;
        let nx = center - Vec3::X * radius;
        let py = center + Vec3::Y * radius;
        let ny = center - Vec3::Y * radius;
        let pz = center + Vec3::Z * radius;
        let nz = center - Vec3::Z * radius;
        let faces = [
            (py, pz, px),
            (py, px, nz),
            (py, nz, nx),
            (py, nx, pz),
            (ny, px, pz),
            (ny, nz, px),
            (ny, nx, nz),
            (ny, pz, nx),
        ];
        for (a, b, c) in faces {
            let n = (b - a).cross(c - a).normalize_or(Vec3::Y);
            self.push_tri_shaded([a, b, c], [n, n, n], color);
        }
    }
}

pub(crate) struct PrimitivesPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb_param: ID3D11Buffer,
    vb: ID3D11Buffer,
    vb_capacity: usize,
}

fn create_dynamic_vb(device: &ID3D11Device, capacity_verts: usize) -> Result<ID3D11Buffer> {
    let byte_width = (capacity_verts * std::mem::size_of::<OverlayVertex>()) as u32;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width.max(28),
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf = None;
    // SAFETY: The dynamic vertex buffer descriptor and output slot remain live during creation.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (editor overlay dynamic VB) returned null"))
}

impl PrimitivesPipeline {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(PRIM_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(PRIM_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        // SAFETY: Compiled DXBC bytecodes and output COM slots remain live for shader creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }

        let descs = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"NORMAL".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"COLOR".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                InputSlot: 0,
                AlignedByteOffset: 24,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout = None;
        // SAFETY: Static C-string semantic names, element descriptors, and VS bytecode remain live.
        unsafe {
            device.CreateInputLayout(&descs, &vs_bc, Some(&mut layout))?;
        }

        let cb_param = create_dynamic_cb(device, std::mem::size_of::<PrimCbData>() as u32)?;
        let vb = create_dynamic_vb(device, INITIAL_VB_VERTICES)?;

        Ok(Self {
            vs: vs.ok_or_else(|| anyhow!("CreateVertexShader (overlay prim) returned null"))?,
            ps: ps.ok_or_else(|| anyhow!("CreatePixelShader (overlay prim) returned null"))?,
            layout: layout
                .ok_or_else(|| anyhow!("CreateInputLayout (overlay prim) returned null"))?,
            cb_param,
            vb,
            vb_capacity: INITIAL_VB_VERTICES,
        })
    }

    fn ensure_capacity(&mut self, device: &ID3D11Device, needed_verts: usize) -> Result<()> {
        if needed_verts <= self.vb_capacity {
            return Ok(());
        }
        let next = needed_verts.next_power_of_two().max(INITIAL_VB_VERTICES);
        self.vb = create_dynamic_vb(device, next)?;
        self.vb_capacity = next;
        Ok(())
    }

    fn upload_and_draw(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        verts: &[OverlayVertex],
        topology: windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY,
    ) -> Result<()> {
        if verts.is_empty() {
            return Ok(());
        }
        self.ensure_capacity(device, verts.len())?;
        update_dynamic_buffer(ctx, &self.vb, cast_slice(verts))?;
        let stride = std::mem::size_of::<OverlayVertex>() as u32;
        let offset = 0u32;
        // SAFETY: Dynamic VB holds at least `verts.len()` OverlayVertex entries matching `self.layout`.
        unsafe {
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetPrimitiveTopology(topology);
            ctx.Draw(verts.len() as u32, 0);
        }
        Ok(())
    }

    pub(crate) fn draw(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        vp: Mat4,
        light_dir: Vec3,
        batcher: &PrimitiveBatcher,
    ) -> Result<()> {
        if batcher.is_empty() {
            return Ok(());
        }
        let cb = PrimCbData {
            view_proj: vp.transpose().to_cols_array(),
            light_dir: [light_dir.x, light_dir.y, light_dir.z, 0.0],
        };
        update_dynamic_buffer(ctx, &self.cb_param, cast_slice(std::slice::from_ref(&cb)))?;

        // SAFETY: All bound pipeline objects belong to this device and remain owned by `self`.
        unsafe {
            ctx.IASetInputLayout(&self.layout);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            let cb_ref = [Some(self.cb_param.clone())];
            ctx.VSSetConstantBuffers(0, Some(&cb_ref));
            ctx.PSSetConstantBuffers(0, Some(&cb_ref));
        }

        self.upload_and_draw(
            device,
            ctx,
            &batcher.triangles,
            D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        )?;
        self.upload_and_draw(
            device,
            ctx,
            &batcher.lines,
            D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
        )?;
        Ok(())
    }
}

const PRIM_HLSL: &str = r#"
cbuffer OverlayPrimParam : register(b0) {
    row_major float4x4 m_ViewProj;
    float4 g_LightDir;
};

struct VSIn {
    float3 pos    : POSITION;
    float3 normal : NORMAL;
    float4 color  : COLOR;
};

struct VSOut {
    float4 pos    : SV_Position;
    float3 normal : TEXCOORD0;
    float4 color  : COLOR0;
};

VSOut VSMain(VSIn i) {
    VSOut o;
    o.pos = mul(m_ViewProj, float4(i.pos, 1.0));
    o.normal = i.normal;
    o.color = i.color;
    return o;
}

float4 PSMain(VSOut i) : SV_Target {
    float nLenSq = dot(i.normal, i.normal);
    if (nLenSq < 0.01) {
        return i.color;
    }
    float3 n = i.normal * rsqrt(nLenSq);
    float3 l = normalize(g_LightDir.xyz);
    float ndl = dot(n, l) * 0.42 + 0.58;
    float3 rgb = saturate(i.color.rgb * clamp(ndl, 0.42, 1.12));
    return float4(rgb, i.color.a);
}
"#;

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_4;

    use glam::{Mat4, Quat, Vec3};

    use super::PrimitiveBatcher;

    #[test]
    fn quick_no_assets_obb_brackets_follow_rotation() {
        let lmin = Vec3::new(-1.0, 0.0, -0.2);
        let lmax = Vec3::new(1.0, 1.0, 0.2);
        let color = [175, 232, 255, 225];

        let mut id_batch = PrimitiveBatcher::default();
        id_batch.push_wire_obb_brackets(Mat4::IDENTITY, lmin, lmax, color);
        assert_eq!(id_batch.lines.len(), 48);
        assert!(id_batch.lines.iter().all(|v| v.color == color));

        let world = Mat4::from_rotation_translation(
            Quat::from_rotation_y(FRAC_PI_4),
            Vec3::new(2.0, 0.5, -1.0),
        );
        let mut rot_batch = PrimitiveBatcher::default();
        rot_batch.push_wire_obb_brackets(world, lmin, lmax, color);
        assert_eq!(rot_batch.lines.len(), 48);

        let local_corners = [
            Vec3::new(lmin.x, lmin.y, lmin.z),
            Vec3::new(lmin.x, lmin.y, lmax.z),
            Vec3::new(lmin.x, lmax.y, lmin.z),
            Vec3::new(lmin.x, lmax.y, lmax.z),
            Vec3::new(lmax.x, lmin.y, lmin.z),
            Vec3::new(lmax.x, lmin.y, lmax.z),
            Vec3::new(lmax.x, lmax.y, lmin.z),
            Vec3::new(lmax.x, lmax.y, lmax.z),
        ];
        let expected_axes = [
            world.x_axis.truncate().normalize(),
            world.y_axis.truncate().normalize(),
            world.z_axis.truncate().normalize(),
        ];

        for (corner_idx, &lc) in local_corners.iter().enumerate() {
            let expected_wc = world.transform_point3(lc);
            let base = corner_idx * 6;
            for (axis_idx, &expected_axis) in expected_axes.iter().enumerate() {
                let p0 = Vec3::from_array(rot_batch.lines[base + axis_idx * 2].pos);
                let p1 = Vec3::from_array(rot_batch.lines[base + axis_idx * 2 + 1].pos);
                assert!((p0 - expected_wc).length() < 1e-5);
                let dir = (p1 - p0).normalize();
                assert!(
                    dir.dot(expected_axis).abs() > 0.9999,
                    "corner {corner_idx} axis {axis_idx} dir {dir:?} not aligned with {expected_axis:?}",
                );
            }
        }
    }
}
