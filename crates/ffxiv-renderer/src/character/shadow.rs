//! Skinned (4-bone `U8x4` + 8-bone `U16x4`) and rigid character shadow-depth pass with
//! hair/eyelash alpha-cutout discard for BOTH directional CSM and omni/spot/plane local shadows.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CULL_BACK, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UINT, DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32_FLOAT,
};
use windows::core::PCSTR;

use super::{CharacterGpuRuntime, PreparedCharaMeshDraw};
use crate::assets::mdl::RawVertexElement;
use crate::assets::skeleton::JointMatrix3x4;
use crate::renderer::Renderer;
use crate::renderer::culling::Frustum;
use crate::renderer::d3d_helpers::{
    RasterizerDescSpec, create_dynamic_cb, create_rasterizer_state, update_dynamic_buffer,
};
use crate::renderer::shaders::{compile_hlsl, vertex_type_to_dxgi};
use crate::scene::character::{CharacterActorHandle, material_plan::CharaDrawStage};

/// Minimum inward normal push (meters) for directional CSM (matches retail `skin.shpk` `0.35 * 0.01`).
const DIR_MIN_NORMAL_OFFSET: f32 = 0.0035;
/// Minimum inward normal push (meters) for local omni/spot/plane shadows where `pointlighting.shpk`
/// uses `m_CharaShadowBias = 0.0` (0 receiver bias) across a ~1.5-texel PCF+bilinear footprint.
const LOCAL_MIN_NORMAL_OFFSET: f32 = 0.006;

const CHARA_SHADOW_SKINNED_VS_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowBias : register(b1) {
    float4 g_ShadowBias; // x = inward normal push (meters)
};

struct JointMat {
    float3 c0;
    float3 c1;
    float3 c2;
    float3 c3;
};

StructuredBuffer<JointMat> g_Joints : register(t0);

struct VsIn {
    float4 pos     : POSITION0;
    uint4  weights : BLENDWEIGHT0;
    uint4  indices : BLENDINDICES0;
    float4 normal  : NORMAL0;
    float4 uv      : TEXCOORD0;
};

struct VsOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

float3 apply_joint(uint idx, float3 p) {
    JointMat j = g_Joints[idx & 255u];
    return j.c0 * p.x + j.c1 * p.y + j.c2 * p.z + j.c3;
}

float3 apply_joint_dir(uint idx, float3 n) {
    JointMat j = g_Joints[idx & 255u];
    return j.c0 * n.x + j.c1 * n.y + j.c2 * n.z;
}

void skin_pos_and_nrm(
    float3 p,
    float3 n,
    uint4 w,
    uint4 idx,
    out float3 outPos,
    out float3 outNrm
) {
    uint4 wLo = w & 255u;
    uint4 wHi = (w >> 8u) & 255u;
    uint4 iLo = idx & 255u;
    uint4 iHi = (idx >> 8u) & 255u;
    float3 accP = float3(0.0, 0.0, 0.0);
    float3 accN = float3(0.0, 0.0, 0.0);
    float wsum = 0.0;
    [unroll]
    for (int k = 0; k < 4; ++k) {
        float wk = (float)wLo[k] * (1.0 / 255.0);
        if (wk > 0.0) {
            accP += apply_joint(iLo[k], p) * wk;
            accN += apply_joint_dir(iLo[k], n) * wk;
            wsum += wk;
        }
    }
    if (any(wHi != 0u)) {
        [unroll]
        for (int k = 0; k < 4; ++k) {
            float wk = (float)wHi[k] * (1.0 / 255.0);
            if (wk > 0.0) {
                accP += apply_joint(iHi[k], p) * wk;
                accN += apply_joint_dir(iHi[k], n) * wk;
                wsum += wk;
            }
        }
    }
    if (wsum > 1e-4) {
        float invW = 1.0 / wsum;
        outPos = accP * invW;
        outNrm = accN * invW;
    } else {
        outPos = apply_joint(0u, p);
        outNrm = apply_joint_dir(0u, n);
    }
}

VsOut VSMain(VsIn i) {
    VsOut o;
    float3 viewPos;
    float3 viewNrm;
    skin_pos_and_nrm(i.pos.xyz, i.normal.xyz, i.weights, i.indices, viewPos, viewNrm);
    if (g_ShadowBias.x > 0.0) {
        float nlen = length(viewNrm);
        if (nlen > 1e-4) {
            viewPos -= (viewNrm / nlen) * g_ShadowBias.x;
        }
    }
    o.pos = mul(m_ShadowProj, float4(viewPos, 1.0));
    o.uv = i.uv.xy;
    return o;
}
"#;

const CHARA_SHADOW_RIGID_VS_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowBias : register(b1) {
    float4 g_ShadowBias; // x = inward normal push (meters)
};

struct JointMat {
    float3 c0;
    float3 c1;
    float3 c2;
    float3 c3;
};

StructuredBuffer<JointMat> g_Joints : register(t0);

struct VsIn {
    float4 pos    : POSITION0;
    float4 normal : NORMAL0;
    float4 uv     : TEXCOORD0;
};

struct VsOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VsOut VSMain(VsIn i) {
    VsOut o;
    JointMat j = g_Joints[0];
    float3 viewPos = j.c0 * i.pos.x + j.c1 * i.pos.y + j.c2 * i.pos.z + j.c3;
    if (g_ShadowBias.x > 0.0) {
        float3 viewNrm = j.c0 * i.normal.x + j.c1 * i.normal.y + j.c2 * i.normal.z;
        float nlen = length(viewNrm);
        if (nlen > 1e-4) {
            viewPos -= (viewNrm / nlen) * g_ShadowBias.x;
        }
    }
    o.pos = mul(m_ShadowProj, float4(viewPos, 1.0));
    o.uv = i.uv.xy;
    return o;
}
"#;

const CHARA_SHADOW_CUTOUT_PS_HLSL: &str = r#"
cbuffer CutoutParam : register(b0) {
    float4 g_CutoutParam;
};

Texture2D<float4> tNormal : register(t0);
SamplerState sNormal : register(s0);

struct PsIn {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

void PSMainAlpha(PsIn i) {
    if (tNormal.Sample(sNormal, i.uv).a < g_CutoutParam.x) {
        discard;
    }
}

void PSMainBlue(PsIn i) {
    if (tNormal.Sample(sNormal, i.uv).b < g_CutoutParam.x) {
        discard;
    }
}
"#;

/// Per-draw cache of the shadow input layout so the per-face loops skip the element-list clone and
/// hashed `layouts` lookup.
pub(in crate::character) enum ShadowLayoutSlot {
    Unresolved,
    /// The mesh lacks the position (or skin) elements the shadow VS needs.
    Missing,
    Ready {
        layout: ID3D11InputLayout,
        has_normal: bool,
    },
}

/// Returns the draw's cached shadow layout and whether it has a normal stream, resolving it once.
fn resolve_shadow_layout(
    shadow: &mut CharaShadowShaders,
    device: &ID3D11Device,
    draw: &mut PreparedCharaMeshDraw,
) -> Result<Option<(ID3D11InputLayout, bool)>> {
    if matches!(draw.shadow_layout, ShadowLayoutSlot::Unresolved) {
        draw.shadow_layout =
            match shadow.get_or_create_layout(device, draw.skinned, &draw.mesh_elements)? {
                Some(layout) => ShadowLayoutSlot::Ready {
                    layout,
                    has_normal: draw
                        .mesh_elements
                        .iter()
                        .any(|el| el.vertex_usage == 3 && el.usage_index == 0),
                },
                None => ShadowLayoutSlot::Missing,
            };
    }
    Ok(match &draw.shadow_layout {
        ShadowLayoutSlot::Ready { layout, has_normal } => Some((layout.clone(), *has_normal)),
        ShadowLayoutSlot::Unresolved | ShadowLayoutSlot::Missing => None,
    })
}

/// Lazy-compiled character shadow shaders & input-layout cache owned by `CharaSystemResources`.
pub(super) struct CharaShadowShaders {
    skinned_vs: ID3D11VertexShader,
    skinned_vs_bc: Vec<u8>,
    rigid_vs: ID3D11VertexShader,
    rigid_vs_bc: Vec<u8>,
    cutout_alpha_ps: ID3D11PixelShader,
    cutout_blue_ps: ID3D11PixelShader,
    cb_bias: ID3D11Buffer,
    cb_cutout: ID3D11Buffer,
    rs_local_back: ID3D11RasterizerState,
    rs_local_none: ID3D11RasterizerState,
    layouts: HashMap<(bool, Vec<RawVertexElement>), ID3D11InputLayout>,
}

impl CharaShadowShaders {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let jobs = [
            (CHARA_SHADOW_SKINNED_VS_HLSL, "VSMain", "vs_5_0"),
            (CHARA_SHADOW_RIGID_VS_HLSL, "VSMain", "vs_5_0"),
            (CHARA_SHADOW_CUTOUT_PS_HLSL, "PSMainAlpha", "ps_5_0"),
            (CHARA_SHADOW_CUTOUT_PS_HLSL, "PSMainBlue", "ps_5_0"),
        ];
        let tasks: Vec<_> = jobs
            .into_iter()
            .map(|(src, entry, target)| {
                move |_: &mut crate::assets::SqPackReaderPool| compile_hlsl(src, entry, target)
            })
            .collect();
        let mut compiled = crate::assets::global_worker_pool()
            .run_all(tasks)
            .into_iter();
        let skinned_vs_bc = compiled.next().expect("slot 0")?;
        let rigid_vs_bc = compiled.next().expect("slot 1")?;
        let alpha_ps_bc = compiled.next().expect("slot 2")?;
        let blue_ps_bc = compiled.next().expect("slot 3")?;

        let (mut skinned_vs, mut rigid_vs, mut cutout_alpha_ps, mut cutout_blue_ps) =
            (None, None, None, None);
        // SAFETY: Compiled DXBC bytecodes remain live for shader creation on `device`.
        unsafe {
            device.CreateVertexShader(&skinned_vs_bc, None, Some(&mut skinned_vs))?;
            device.CreateVertexShader(&rigid_vs_bc, None, Some(&mut rigid_vs))?;
            device.CreatePixelShader(&alpha_ps_bc, None, Some(&mut cutout_alpha_ps))?;
            device.CreatePixelShader(&blue_ps_bc, None, Some(&mut cutout_blue_ps))?;
        }
        // Dedicated local-shadow rasterizer states for characters: `pointlighting.shpk` applies
        // `m_CharaShadowBias = 0.0` across a ~1.5-texel PCF+bilinear footprint, so characters need
        // slope bias > 1.5 without perturbing shared BG omni-shadow states.
        let rs_local_back = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_BACK,
                front_ccw: true,
                scissor: false,
                depth_bias: 800,
                depth_bias_clamp: 0.015,
                slope_bias: 2.75,
            },
        )?;
        let rs_local_none = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_NONE,
                front_ccw: true,
                scissor: false,
                depth_bias: 800,
                depth_bias_clamp: 0.015,
                slope_bias: 2.75,
            },
        )?;
        Ok(Self {
            skinned_vs: skinned_vs.ok_or_else(|| anyhow!("chara shadow skinned VS null"))?,
            skinned_vs_bc,
            rigid_vs: rigid_vs.ok_or_else(|| anyhow!("chara shadow rigid VS null"))?,
            rigid_vs_bc,
            cutout_alpha_ps: cutout_alpha_ps
                .ok_or_else(|| anyhow!("chara shadow cutout alpha PS null"))?,
            cutout_blue_ps: cutout_blue_ps
                .ok_or_else(|| anyhow!("chara shadow cutout blue PS null"))?,
            cb_bias: create_dynamic_cb(device, 16)?,
            cb_cutout: create_dynamic_cb(device, 16)?,
            rs_local_back,
            rs_local_none,
            layouts: HashMap::new(),
        })
    }

    fn get_or_create_layout(
        &mut self,
        device: &ID3D11Device,
        skinned: bool,
        elements: &[RawVertexElement],
    ) -> Result<Option<ID3D11InputLayout>> {
        let key = (skinned, elements.to_vec());
        if let Some(layout) = self.layouts.get(&key) {
            return Ok(Some(layout.clone()));
        }
        let Some(pos) = elements
            .iter()
            .find(|el| el.vertex_usage == 0 && el.usage_index == 0)
        else {
            return Ok(None);
        };
        let nrm = elements
            .iter()
            .find(|el| el.vertex_usage == 3 && el.usage_index == 0);
        let uv = elements
            .iter()
            .find(|el| el.vertex_usage == 4 && el.usage_index == 0);

        let mut descs = Vec::with_capacity(5);
        descs.push(D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
            SemanticIndex: 0,
            Format: vertex_type_to_dxgi(pos.vertex_type)?,
            InputSlot: u32::from(pos.stream),
            AlignedByteOffset: u32::from(pos.offset),
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        });

        if skinned {
            let Some(bw) = elements
                .iter()
                .find(|el| el.vertex_usage == 1 && el.usage_index == 0)
            else {
                return Ok(None);
            };
            let Some(bi) = elements
                .iter()
                .find(|el| el.vertex_usage == 2 && el.usage_index == 0)
            else {
                return Ok(None);
            };
            let coerce_u8x4 = |vtype: u8| -> Result<_> {
                if vtype == 8 {
                    Ok(DXGI_FORMAT_R8G8B8A8_UINT)
                } else {
                    vertex_type_to_dxgi(vtype)
                }
            };
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"BLENDWEIGHT".as_ptr().cast()),
                SemanticIndex: 0,
                Format: coerce_u8x4(bw.vertex_type)?,
                InputSlot: u32::from(bw.stream),
                AlignedByteOffset: u32::from(bw.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"BLENDINDICES".as_ptr().cast()),
                SemanticIndex: 0,
                Format: coerce_u8x4(bi.vertex_type)?,
                InputSlot: u32::from(bi.stream),
                AlignedByteOffset: u32::from(bi.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }

        if let Some(nrm_el) = nrm {
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"NORMAL".as_ptr().cast()),
                SemanticIndex: 0,
                Format: vertex_type_to_dxgi(nrm_el.vertex_type)?,
                InputSlot: u32::from(nrm_el.stream),
                AlignedByteOffset: u32::from(nrm_el.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        } else {
            // Safe fallback alias for meshes without NORMAL0 (`g_ShadowBias.x` is forced to 0.0).
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"NORMAL".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: u32::from(pos.stream),
                AlignedByteOffset: u32::from(pos.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }

        if let Some(uv_el) = uv {
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
                SemanticIndex: 0,
                Format: vertex_type_to_dxgi(uv_el.vertex_type)?,
                InputSlot: u32::from(uv_el.stream),
                AlignedByteOffset: u32::from(uv_el.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        } else {
            // Safe fallback alias for meshes without TEXCOORD0 (never read when cutout is off).
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: u32::from(pos.stream),
                AlignedByteOffset: u32::from(pos.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }

        let vs_bc = if skinned {
            &self.skinned_vs_bc
        } else {
            &self.rigid_vs_bc
        };
        let mut layout = None;
        // SAFETY: Static C-string semantic names, descriptors, and VS bytecode live for this call.
        unsafe {
            device.CreateInputLayout(&descs, vs_bc, Some(&mut layout))?;
        }
        let layout = layout.ok_or_else(|| anyhow!("CreateInputLayout (chara shadow) null"))?;
        self.layouts.insert(key, layout.clone());
        Ok(Some(layout))
    }
}

/// Borrowed shadow target & projection resources for one shadow face / cascade draw.
pub(crate) struct CharaShadowFaceParams<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) cb_shadow_proj: &'a ID3D11Buffer,
    pub(crate) rs_cull_back: &'a ID3D11RasterizerState,
    pub(crate) rs_cull_none: &'a ID3D11RasterizerState,
    pub(crate) viewport: D3D11_VIEWPORT,
    pub(crate) light_view: Mat4,
    pub(crate) frustum: &'a Frustum,
    pub(crate) is_local_shadow: bool,
}

fn bind_shadow_streams(
    ctx: &ID3D11DeviceContext,
    layout: &ID3D11InputLayout,
    draw: &PreparedCharaMeshDraw,
) {
    let stream_count = usize::from(draw.vertex_stream_count).clamp(1, 3);
    let mut bufs: [Option<ID3D11Buffer>; 3] = Default::default();
    let mut strides = [0u32; 3];
    let mut offsets = [0u32; 3];
    for i in 0..stream_count {
        bufs[i] = Some(draw.vb.clone());
        strides[i] = u32::from(draw.vertex_buffer_strides[i]);
        offsets[i] = draw.vertex_buffer_offsets[i];
    }
    // SAFETY: `bufs`, `strides`, and `offsets` each hold `stream_count` valid entries for `draw`.
    unsafe {
        ctx.IASetInputLayout(layout);
        ctx.IASetVertexBuffers(
            0,
            stream_count as u32,
            Some(bufs.as_ptr()),
            Some(strides.as_ptr()),
            Some(offsets.as_ptr()),
        );
        ctx.IASetIndexBuffer(&draw.ib, DXGI_FORMAT_R16_UINT, 0);
    }
}

fn bind_shadow_cutout_ps(
    ctx: &ID3D11DeviceContext,
    shadow: &CharaShadowShaders,
    draw: &PreparedCharaMeshDraw,
) -> Result<()> {
    if let Some(cutout) = &draw.mat.shadow_cutout {
        let cb_data: [f32; 4] = [cutout.threshold, 0.0, 0.0, 0.0];
        update_dynamic_buffer(ctx, &shadow.cb_cutout, cast_slice(&cb_data))?;
        let ps = if cutout.use_alpha_channel {
            &shadow.cutout_alpha_ps
        } else {
            &shadow.cutout_blue_ps
        };
        // SAFETY: Cutout PS, CB, SRV, and sampler are retained COM objects on `device`.
        unsafe {
            ctx.PSSetShader(ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(shadow.cb_cutout.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(cutout.srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(cutout.sampler.clone())]));
        }
    } else {
        // SAFETY: Unbinding PS runs depth-only rasterization into the bound shadow DSV.
        unsafe {
            ctx.PSSetShader(None, None);
        }
    }
    Ok(())
}

impl CharacterGpuRuntime {
    pub(crate) fn has_shadow_casters(&self) -> bool {
        self.actors.iter().any(|a| {
            a.visible
                && a.cast_shadows
                && a.draws
                    .iter()
                    .any(|d| d.mat.stage == CharaDrawStage::OpaqueGBuffer)
        })
    }

    /// Renders all visible shadow-casting characters into the currently bound shadow DSV for one
    /// directional cascade or local omni/spot/plane shadow face.
    pub(crate) fn draw_shadow_face(&mut self, params: &CharaShadowFaceParams<'_>) -> Result<usize> {
        if !self.has_shadow_casters() {
            return Ok(0);
        }

        // SAFETY: Shadow DSV and depth-stencil state are bound by the caller; `cb_shadow_proj`,
        // `cb_bias`, and `joint_srv_curr` belong to `params.device`.
        unsafe {
            params.ctx.RSSetViewports(Some(&[params.viewport]));
            params
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            params.ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(params.cb_shadow_proj.clone()),
                    Some(self.res.shadow.cb_bias.clone()),
                ]),
            );
            params
                .ctx
                .VSSetShaderResources(0, Some(&[Some(self.res.joint_srv_curr.clone())]));
        }

        let min_normal_offset = if params.is_local_shadow {
            LOCAL_MIN_NORMAL_OFFSET
        } else {
            DIR_MIN_NORMAL_OFFSET
        };
        let mut submitted = 0usize;
        let mut bias_written: Option<f32> = None;
        for actor_idx in 0..self.actors.len() {
            let (visible, cast_shadows, world_aabb, scaled_world, draw_count) = {
                let a = &self.actors[actor_idx];
                (
                    a.visible,
                    a.cast_shadows,
                    a.bounds.world_aabb,
                    a.scaled_world(),
                    a.draws.len(),
                )
            };
            if !visible || !cast_shadows {
                continue;
            }
            if !params.frustum.intersects_aabb(world_aabb.0, world_aabb.1) {
                continue;
            }
            let light_wv = params.light_view * scaled_world;

            for draw_idx in 0..draw_count {
                if self.actors[actor_idx].draws[draw_idx].mat.stage != CharaDrawStage::OpaqueGBuffer
                {
                    continue;
                }
                let skinned = self.actors[actor_idx].draws[draw_idx].skinned;
                let Some((layout, has_normal)) = resolve_shadow_layout(
                    &mut self.res.shadow,
                    params.device,
                    &mut self.actors[actor_idx].draws[draw_idx],
                )?
                else {
                    continue;
                };

                if skinned {
                    self.pack_draw_joints_single(actor_idx, draw_idx, light_wv);
                    let bytes: &[u8] = cast_slice(&self.joint_scratch_curr);
                    update_dynamic_buffer(params.ctx, &self.res.joint_buf_curr, bytes)?;
                } else {
                    let rigid_joint = [JointMatrix3x4::from_mat4(light_wv)];
                    update_dynamic_buffer(
                        params.ctx,
                        &self.res.joint_buf_curr,
                        cast_slice(&rigid_joint),
                    )?;
                }

                let draw = &self.actors[actor_idx].draws[draw_idx];
                let normal_offset = if has_normal {
                    draw.mat.shadow_normal_offset.max(min_normal_offset)
                } else {
                    0.0
                };
                // Most draws share the same bias; only re-map the CB when it changes.
                if bias_written.is_none_or(|prev| prev.to_bits() != normal_offset.to_bits()) {
                    let bias_data: [f32; 4] = [normal_offset, 0.0, 0.0, 0.0];
                    update_dynamic_buffer(
                        params.ctx,
                        &self.res.shadow.cb_bias,
                        cast_slice(&bias_data),
                    )?;
                    bias_written = Some(normal_offset);
                }

                bind_shadow_streams(params.ctx, &layout, draw);
                let (rs_back, rs_none) = if params.is_local_shadow {
                    (
                        &self.res.shadow.rs_local_back,
                        &self.res.shadow.rs_local_none,
                    )
                } else {
                    (params.rs_cull_back, params.rs_cull_none)
                };
                let rs = if draw.mat.two_sided { rs_none } else { rs_back };
                let vs = if skinned {
                    &self.res.shadow.skinned_vs
                } else {
                    &self.res.shadow.rigid_vs
                };
                bind_shadow_cutout_ps(params.ctx, &self.res.shadow, draw)?;

                // SAFETY: Input layout, VB/IB, VS/PS, joint SRV, and shadow DSV are validly bound.
                unsafe {
                    params.ctx.RSSetState(rs);
                    params.ctx.VSSetShader(vs, None);
                    for &(start_index, index_count) in &draw.index_spans {
                        params.ctx.DrawIndexed(index_count, start_index, 0);
                        submitted += 1;
                    }
                }
            }
        }

        // SAFETY: Clearing temporary shadow PS/SRV/CB bindings prevents hazards in subsequent passes.
        unsafe {
            params.ctx.VSSetShaderResources(0, Some(&[None]));
            params.ctx.VSSetConstantBuffers(1, Some(&[None]));
            params.ctx.PSSetShader(None, None);
            params.ctx.PSSetShaderResources(0, Some(&[None]));
            params.ctx.PSSetConstantBuffers(0, Some(&[None]));
        }
        Ok(submitted)
    }

    /// Draws candidate characters into the bound marquee visibility UAV with zero normal bias so
    /// every visible pixel matches the rendered G-buffer depth surface.
    pub(crate) fn draw_visibility_pass(
        &mut self,
        params: &CharaVisibilityPassParams<'_>,
        candidates: &[(CharacterActorHandle, u32)],
    ) -> Result<()> {
        if candidates.is_empty() {
            return Ok(());
        }
        let zero_bias = [0.0f32; 4];
        update_dynamic_buffer(params.ctx, &self.res.shadow.cb_bias, cast_slice(&zero_bias))?;
        // SAFETY: Caller has bound `depth_dsv`, marquee UAV `u0`, viewport, scissor rect, `ds_disabled`,
        // and PS `t0 = depth_copy_srv`. `cb_proj`, `cb_bias`, `joint_srv_curr`, `ps_chara`, and `cb_cand`
        // belong to `params.device`.
        unsafe {
            params
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            params.ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(params.cb_proj.clone()),
                    Some(self.res.shadow.cb_bias.clone()),
                ]),
            );
            params
                .ctx
                .VSSetShaderResources(0, Some(&[Some(self.res.joint_srv_curr.clone())]));
            params.ctx.PSSetShader(params.ps_chara, None);
            params
                .ctx
                .PSSetConstantBuffers(0, Some(&[Some(params.cb_cand.clone())]));
        }

        for &(handle, cand_idx) in candidates {
            let Some(actor_idx) = self
                .actors
                .iter()
                .position(|a| a.handle == handle && a.visible)
            else {
                continue;
            };
            let cand_data: [u32; 4] = [cand_idx, 0, 0, 0];
            update_dynamic_buffer(params.ctx, params.cb_cand, cast_slice(&cand_data))?;
            let view_world = params.view * self.actors[actor_idx].scaled_world();
            let draw_count = self.actors[actor_idx].draws.len();

            for draw_idx in 0..draw_count {
                let skinned = self.actors[actor_idx].draws[draw_idx].skinned;
                let Some((layout, _)) = resolve_shadow_layout(
                    &mut self.res.shadow,
                    params.device,
                    &mut self.actors[actor_idx].draws[draw_idx],
                )?
                else {
                    continue;
                };
                if skinned {
                    self.pack_draw_joints_single(actor_idx, draw_idx, view_world);
                    update_dynamic_buffer(
                        params.ctx,
                        &self.res.joint_buf_curr,
                        cast_slice(&self.joint_scratch_curr),
                    )?;
                } else {
                    let rigid_joint = [JointMatrix3x4::from_mat4(view_world)];
                    update_dynamic_buffer(
                        params.ctx,
                        &self.res.joint_buf_curr,
                        cast_slice(&rigid_joint),
                    )?;
                }

                let draw = &self.actors[actor_idx].draws[draw_idx];
                bind_shadow_streams(params.ctx, &layout, draw);
                let rs = if draw.mat.two_sided {
                    params.rs_none
                } else {
                    params.rs_back
                };
                let vs = if skinned {
                    &self.res.shadow.skinned_vs
                } else {
                    &self.res.shadow.rigid_vs
                };
                // SAFETY: Input layout, VB/IB, VS/PS, joint SRV, and marquee UAV are validly bound.
                unsafe {
                    params.ctx.RSSetState(rs);
                    params.ctx.VSSetShader(vs, None);
                    for &(start_index, index_count) in &draw.index_spans {
                        params.ctx.DrawIndexed(index_count, start_index, 0);
                    }
                }
            }
        }

        // SAFETY: Clear temporary VS/PS bindings before transitioning away from the marquee pass.
        unsafe {
            params.ctx.VSSetShaderResources(0, Some(&[None]));
            params.ctx.VSSetConstantBuffers(1, Some(&[None]));
            params.ctx.PSSetConstantBuffers(0, Some(&[None]));
        }
        Ok(())
    }
}

pub(crate) struct CharaVisibilityPassParams<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub view: Mat4,
    pub cb_proj: &'a ID3D11Buffer,
    pub cb_cand: &'a ID3D11Buffer,
    pub ps_chara: &'a ID3D11PixelShader,
    pub rs_back: &'a ID3D11RasterizerState,
    pub rs_none: &'a ID3D11RasterizerState,
}

impl Renderer {
    /// Submits shadow-casting characters into the currently bound directional CSM cascade.
    /// Zero work when `self.scene_gpu.characters` is `None`.
    pub(crate) fn draw_character_dir_shadow(
        &mut self,
        shadow_view: Mat4,
        shadow_frustum: &Frustum,
    ) -> Result<usize> {
        let Some(mut rt) = self.scene_gpu.characters.take() else {
            return Ok(0);
        };
        let map_size = self.scene_gpu.shadow_map_size as f32;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: map_size,
            Height: map_size,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let res = rt.draw_shadow_face(&CharaShadowFaceParams {
            device: &self.gpu.device,
            ctx: &self.gpu.ctx,
            cb_shadow_proj: &self.scratch.cb_shadow_proj,
            rs_cull_back: &self.states.raster.shadow_back,
            rs_cull_none: &self.states.raster.shadow_none,
            viewport,
            light_view: shadow_view,
            frustum: shadow_frustum,
            is_local_shadow: false,
        });
        self.scene_gpu.characters = Some(rt);
        res
    }
}
