pub mod light_volume;

use crate::renderer::row_min::RowMinTable;
use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_UNORDERED_ACCESS, D3D11_BUFFER_DESC,
    D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_UAV_DIMENSION_TEXTURE2D, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING, ID3D11Buffer, ID3D11ComputeShader, ID3D11Device,
    ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC};

use crate::renderer::shaders::compile_hlsl;

const HIZ_W: u32 = 64;
const HIZ_H: u32 = 36;
const HIZ_Z_BIAS: f32 = 0.0005;

/// Six normalized inward-pointing view-projection frustum planes (D3D11 `[0, 1]` Z range).
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    pub planes: [Vec4; 6],
}

impl Frustum {
    /// Extracts normalized Gribb-Hartmann planes for D3D11 `[0, 1]` clip space (valid for Reverse-Z,
    /// Forward-Z, perspective, and orthographic projections).
    pub fn from_view_proj(vp: Mat4) -> Self {
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);

        let raw = [
            r3 + r0, // left:   x >= -w
            r3 - r0, // right:  x <=  w
            r3 + r1, // bottom: y >= -w
            r3 - r1, // top:    y <=  w
            r2,      // z=0:    z >=  0
            r3 - r2, // z=w:    z <=  w
        ];

        let mut planes = [Vec4::ZERO; 6];
        for (i, p) in raw.into_iter().enumerate() {
            let len = Vec3::new(p.x, p.y, p.z).length();
            if len > 1e-6 && p.is_finite() {
                planes[i] = p / len;
            } else {
                planes[i] = Vec4::new(0.0, 0.0, 0.0, 1.0);
            }
        }
        Self { planes }
    }

    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        for p in &self.planes {
            let pv = Vec3::new(
                if p.x >= 0.0 { max.x } else { min.x },
                if p.y >= 0.0 { max.y } else { min.y },
                if p.z >= 0.0 { max.z } else { min.z },
            );
            if pv.x * p.x + pv.y * p.y + pv.z * p.z + p.w < 0.0 {
                return false;
            }
        }
        true
    }

    pub fn intersects_sphere(&self, center: Vec3, radius: f32) -> bool {
        for p in &self.planes {
            let dist = center.x * p.x + center.y * p.y + center.z * p.z + p.w;
            if dist < -radius {
                return false;
            }
        }
        true
    }
}

/// Transforms a local AABB by an affine matrix using Arvo's exact center+extents method, padded symmetrically.
pub fn transform_aabb(local_min: Vec3, local_max: Vec3, world: Mat4, pad: f32) -> (Vec3, Vec3) {
    let center_local = (local_min + local_max) * 0.5;
    let half_local = (local_max - local_min).abs() * 0.5;
    let center_world = world.transform_point3(center_local);

    let ax = world.x_axis.truncate().abs();
    let ay = world.y_axis.truncate().abs();
    let az = world.z_axis.truncate().abs();
    let half_world = ax * half_local.x + ay * half_local.y + az * half_local.z + Vec3::splat(pad);
    (center_world - half_world, center_world + half_world)
}

pub fn dist_sq_point_to_aabb(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    let clamped = p.clamp(min, max);
    p.distance_squared(clamped)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HiZCb {
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
}

#[derive(Clone, Copy)]
struct StagingMeta {
    vp: Mat4,
    cam_pos: Vec3,
    cam_fwd: Vec3,
    show_furniture: bool,
    pending: bool,
}

impl Default for StagingMeta {
    fn default() -> Self {
        Self {
            vp: Mat4::IDENTITY,
            cam_pos: Vec3::ZERO,
            cam_fwd: Vec3::NEG_Z,
            show_furniture: true,
            pending: false,
        }
    }
}

/// Conservative async `64x36` min-Reverse-Z Hi-Z occlusion culler with non-blocking 2-frame readback ring.
pub struct HiZOcclusion {
    cs_build: ID3D11ComputeShader,
    cb_build: ID3D11Buffer,
    last_cb_size: (u32, u32),
    hiz_tex: ID3D11Texture2D,
    hiz_uav: ID3D11UnorderedAccessView,
    staging: [ID3D11Texture2D; 2],
    staging_meta: [StagingMeta; 2],
    write_idx: usize,
    cpu_depths: Vec<f32>,
    /// Row range minima of `cpu_depths`, rebuilt with every readback.
    cpu_row_min: RowMinTable,
    cpu_meta: Option<StagingMeta>,
    generation: u64,
}

pub struct HiZDispatchFrame<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub src_w: u32,
    pub src_h: u32,
    pub vp: Mat4,
    pub cam_pos: Vec3,
    pub cam_fwd: Vec3,
    pub show_furniture: bool,
}

impl HiZOcclusion {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let cs_bc = compile_hlsl(HIZ_BUILD_CS_HLSL, "CSMain", "cs_5_0")?;
        let mut cs_build = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device
                .CreateComputeShader(&cs_bc, None, Some(&mut cs_build))
                .context("CreateComputeShader failed for HIZ_BUILD_CS_HLSL")?;
        }
        let cs_build =
            cs_build.ok_or_else(|| anyhow!("CreateComputeShader returned null for Hi-Z"))?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_build = None;
        // SAFETY: The descriptor and output slot are valid for buffer creation; no initial CPU data is requested.
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_build))?;
        }
        let cb_build = cb_build.ok_or_else(|| anyhow!("CreateBuffer returned null for Hi-Z CB"))?;

        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: HIZ_W,
            Height: HIZ_H,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut hiz_tex = None;
        let mut hiz_uav = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&tex_desc, None, Some(&mut hiz_tex))?;
            let ht = hiz_tex.unwrap();
            let uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            device.CreateUnorderedAccessView(&ht, Some(&uav_desc), Some(&mut hiz_uav))?;
            hiz_tex = Some(ht);
        }

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..tex_desc
        };
        let mut st0 = None;
        let mut st1 = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&staging_desc, None, Some(&mut st0))?;
            device.CreateTexture2D(&staging_desc, None, Some(&mut st1))?;
        }

        Ok(Self {
            cs_build,
            cb_build,
            last_cb_size: (0, 0),
            hiz_tex: hiz_tex.unwrap(),
            hiz_uav: hiz_uav.unwrap(),
            staging: [st0.unwrap(), st1.unwrap()],
            staging_meta: [StagingMeta::default(); 2],
            write_idx: 0,
            cpu_depths: vec![0.0; (HIZ_W * HIZ_H) as usize],
            cpu_row_min: RowMinTable::new(HIZ_W as usize, HIZ_H as usize),
            cpu_meta: None,
            generation: 0,
        })
    }

    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cpu_meta = None;
        self.staging_meta[0].pending = false;
        self.staging_meta[1].pending = false;
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// Non-blocking poll of the oldest pending staging copy; never stalls the GPU/CPU pipeline.
    pub fn try_readback(&mut self, ctx: &ID3D11DeviceContext) {
        let oldest_idx = self.write_idx;
        let check_order = [oldest_idx, 1 - oldest_idx];
        for idx in check_order {
            if !self.staging_meta[idx].pending {
                continue;
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: The pending slot owns a CPU-readable staging texture; data is accessed only on successful Map.
            let ok = unsafe {
                ctx.Map(
                    &self.staging[idx],
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            if ok.is_ok() {
                // SAFETY: The mapped HIZ_W by HIZ_H R32 texture provides HIZ_W floats per row at RowPitch until Unmap.
                unsafe {
                    let src_ptr = mapped.pData.cast::<u8>();
                    let pitch = mapped.RowPitch as usize;
                    let row_floats = HIZ_W as usize;
                    for y in 0..HIZ_H as usize {
                        let row_slice = std::slice::from_raw_parts(
                            src_ptr.add(y * pitch).cast::<f32>(),
                            row_floats,
                        );
                        let dst_start = y * row_floats;
                        self.cpu_depths[dst_start..dst_start + row_floats]
                            .copy_from_slice(row_slice);
                    }
                    ctx.Unmap(&self.staging[idx], 0);
                }
                self.cpu_row_min.rebuild(&self.cpu_depths);
                self.cpu_meta = Some(self.staging_meta[idx]);
                self.staging_meta[idx].pending = false;
                if idx == oldest_idx {
                    break;
                }
            }
        }
    }

    pub fn dispatch_and_copy(&mut self, frame: &HiZDispatchFrame<'_>) -> Result<()> {
        let HiZDispatchFrame {
            ctx,
            depth_copy_srv,
            src_w,
            src_h,
            vp,
            cam_pos,
            cam_fwd,
            show_furniture,
        } = *frame;
        if self.last_cb_size != (src_w, src_h) {
            let cb = HiZCb {
                src_w,
                src_h,
                dst_w: HIZ_W,
                dst_h: HIZ_H,
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: cb_build holds one HiZCb. The successful write-discard mapping is distinct from cb and is unmapped before dispatch.
            unsafe {
                ctx.Map(
                    &self.cb_build,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )?;
                std::ptr::copy_nonoverlapping(
                    cast_slice(&[cb]).as_ptr(),
                    mapped.pData.cast::<u8>(),
                    std::mem::size_of::<HiZCb>(),
                );
                ctx.Unmap(&self.cb_build, 0);
            }
            self.last_cb_size = (src_w, src_h);
        }

        // SAFETY: All compute shader resources, UAVs, CBs, and staging targets belong to this context's device.
        unsafe {
            let empty_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let empty_uavs: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            ctx.CSSetShader(&self.cs_build, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb_build.clone())]));
            ctx.CSSetShaderResources(0, Some(&[Some(depth_copy_srv.clone())]));
            let uavs = [Some(self.hiz_uav.clone())];
            ctx.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            ctx.Dispatch(HIZ_W, HIZ_H, 1);

            ctx.CSSetUnorderedAccessViews(0, 1, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            let slot = self.write_idx;
            ctx.CopyResource(&self.staging[slot], &self.hiz_tex);
            self.staging_meta[slot] = StagingMeta {
                vp,
                cam_pos,
                cam_fwd,
                show_furniture,
                pending: true,
            };
            self.write_idx = 1 - slot;
        }
        Ok(())
    }

    pub fn is_active_for(&self, cam_pos: Vec3, cam_fwd: Vec3, show_furniture: bool) -> bool {
        let Some(meta) = self.cpu_meta else {
            return false;
        };
        meta.show_furniture == show_furniture
            && cam_pos.distance(meta.cam_pos) < 0.08
            && cam_fwd.dot(meta.cam_fwd) > 0.9995
    }

    /// Returns `true` ONLY when every corner of `[min, max]` is strictly farther (smaller Reverse-Z)
    /// than the farthest depth in the 1-texel-dilated Hi-Z tile region of the cached frame.
    pub fn is_aabb_occluded(&self, min: Vec3, max: Vec3, cam_pos: Vec3) -> bool {
        let Some(meta) = self.cpu_meta else {
            return false;
        };
        // Never cull anything containing or very close to the camera
        if cam_pos.x >= min.x - 0.5
            && cam_pos.x <= max.x + 0.5
            && cam_pos.y >= min.y - 0.5
            && cam_pos.y <= max.y + 0.5
            && cam_pos.z >= min.z - 0.5
            && cam_pos.z <= max.z + 0.5
        {
            return false;
        }

        let base = meta.vp.x_axis * min.x
            + meta.vp.y_axis * min.y
            + meta.vp.z_axis * min.z
            + meta.vp.w_axis;
        let dx = meta.vp.x_axis * (max.x - min.x);
        let dy = meta.vp.y_axis * (max.y - min.y);
        let dz = meta.vp.z_axis * (max.z - min.z);
        let c000 = base;
        let c100 = c000 + dx;
        let c010 = c000 + dy;
        let c110 = c100 + dy;
        let corners = [
            c000,
            c100,
            c010,
            c110,
            c000 + dz,
            c100 + dz,
            c010 + dz,
            c110 + dz,
        ];

        let mut min_u = f32::INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        let mut max_ndc_z = 0.0f32;

        for clip in corners {
            if clip.w <= 0.15 {
                return false;
            }
            let inv_w = 1.0 / clip.w;
            let u = (clip.x * inv_w) * 0.5 + 0.5;
            let v = 0.5 - (clip.y * inv_w) * 0.5;
            let ndc_z = clip.z * inv_w;
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
            max_ndc_z = max_ndc_z.max(ndc_z);
        }

        if max_u <= 0.0 || min_u >= 1.0 || max_v <= 0.0 || min_v >= 1.0 {
            return false;
        }
        let u0 = min_u.clamp(0.0, 1.0);
        let u1 = max_u.clamp(0.0, 1.0);
        let v0 = min_v.clamp(0.0, 1.0);
        let v1 = max_v.clamp(0.0, 1.0);

        let x0 = ((u0 * HIZ_W as f32).floor() as i32 - 1).clamp(0, HIZ_W as i32 - 1) as u32;
        let x1 = ((u1 * HIZ_W as f32).ceil() as i32 + 1).clamp(0, HIZ_W as i32 - 1) as u32;
        let y0 = ((v0 * HIZ_H as f32).floor() as i32 - 1).clamp(0, HIZ_H as i32 - 1) as u32;
        let y1 = ((v1 * HIZ_H as f32).ceil() as i32 + 1).clamp(0, HIZ_H as i32 - 1) as u32;

        let threshold = max_ndc_z + HIZ_Z_BIAS;
        // Equivalent to "no texel in the rectangle is NaN or <= threshold".
        (y0..=y1).all(|ty| {
            self.cpu_row_min
                .row_min(ty as usize, x0 as usize, x1 as usize)
                > threshold
        })
    }
}

const HIZ_BUILD_CS_HLSL: &str = r#"
cbuffer HiZCb : register(b0) {
    uint g_SrcW;
    uint g_SrcH;
    uint g_DstW;
    uint g_DstH;
};

Texture2D<float> tDepth : register(t0);
RWTexture2D<float> uOut : register(u0);

groupshared float gs_min[256];

[numthreads(16, 16, 1)]
void CSMain(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint gidx : SV_GroupIndex) {
    if (gid.x >= g_DstW || gid.y >= g_DstH) {
        return;
    }
    uint x0 = (gid.x * g_SrcW) / g_DstW;
    uint x1 = min(((gid.x + 1u) * g_SrcW + g_DstW - 1u) / g_DstW, g_SrcW);
    uint y0 = (gid.y * g_SrcH) / g_DstH;
    uint y1 = min(((gid.y + 1u) * g_SrcH + g_DstH - 1u) / g_DstH, g_SrcH);

    float minZ = 1.0;
    for (uint y = y0 + gtid.y; y < y1; y += 16u) {
        for (uint x = x0 + gtid.x; x < x1; x += 16u) {
            minZ = min(minZ, tDepth.Load(int3(x, y, 0)));
        }
    }
    gs_min[gidx] = minZ;
    GroupMemoryBarrierWithGroupSync();

    [unroll]
    for (uint stride = 128u; stride > 0u; stride >>= 1u) {
        if (gidx < stride) {
            gs_min[gidx] = min(gs_min[gidx], gs_min[gidx + stride]);
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if (gidx == 0u) {
        uOut[gid.xy] = gs_min[0];
    }
}
"#;
