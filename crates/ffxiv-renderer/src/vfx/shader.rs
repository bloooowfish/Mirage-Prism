use std::mem::size_of;

use anyhow::Result;
use bytemuck::{Pod, Zeroable, cast_slice};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, ID3D11Buffer, ID3D11DeviceContext,
};

pub(super) const MAX_QUAD_VERTS: usize = 2048 * 6;
pub(super) const MAX_VFX_DRAWS: usize = 2048;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct VfxVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv1: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct VfxFrameCb {
    pub vp_rows: [[f32; 4]; 4],
    pub proj_params: [f32; 4],     // [near, far, 1/width, 1/height]
    pub exposure_params: [f32; 4], // [hdr_scale, tm_blend, 0, 0]
    pub camera_pos: [f32; 4],      // world-space camera position
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct VfxDrawData {
    pub world_rows: [[f32; 4]; 3],
    pub uv1_st: [f32; 4],
    pub uv2_st: [f32; 4],
    pub uvd_st: [f32; 4],
    pub tint_rgba: [f32; 4],
    pub fx_params: [f32; 4], // [tc2_mode, dist_power, dist_flags|add4|model8, c2a_flags]
    pub uv_rot: [f32; 4],    // [cos1, sin1, cos2, sin2]
    pub fresnel_edge: [f32; 4],
    pub fresnel_center: [f32; 4],
    pub fresnel_ctrl: [f32; 4], // [exp, enabled, blend_enc, 0]
}

pub(super) fn upload_frame_cb(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    cb: &VfxFrameCb,
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    crate::renderer::profiler::note_dynamic_upload();
    // SAFETY: WRITE_DISCARD maps the dynamic frame buffer sized for VfxFrameCb; the Pod source is disjoint and copied before Unmap.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(
            bytemuck::bytes_of(cb).as_ptr(),
            mapped.pData.cast::<u8>(),
            size_of::<VfxFrameCb>(),
        );
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub(super) fn upload_slice<T: Pod>(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    items: &[T],
    max_items: usize,
) -> Result<()> {
    let count = items.len().min(max_items);
    if count == 0 {
        return Ok(());
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    crate::renderer::profiler::note_dynamic_upload();
    // SAFETY: Callers pass the buffer capacity in elements of T; the capped Pod slice is disjoint from the writable mapping until Unmap.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let bytes = cast_slice::<T, u8>(&items[..count]);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast::<u8>(), bytes.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub(super) const VFX_HLSL: &str = r#"
struct VfxDrawData {
    float4 worldRow0;
    float4 worldRow1;
    float4 worldRow2;
    float4 uv1St;
    float4 uv2St;
    float4 uvdSt;
    float4 tintRgba;
    float4 fxParams;      // x=tc2_mode, y=dist_power, z=dist_flags|add4|model8, w=c2a_flags
    float4 uvRot;         // cos1, sin1, cos2, sin2
    float4 fresnelEdge;
    float4 fresnelCenter;
    float4 fresnelCtrl;   // x=exp, y=enabled, z=blend_enc, w=0
};

cbuffer VfxFrameCb : register(b0) {
    float4 g_VpRow0;
    float4 g_VpRow1;
    float4 g_VpRow2;
    float4 g_VpRow3;
    float4 g_ProjParams;     // x=near, y=far, z=invW, w=invH
    float4 g_ExposureParams; // x=hdr_scale, y=tm_blend, z=0, w=0
    float4 g_CameraPos;      // world-space camera pos
};

StructuredBuffer<VfxDrawData> g_Draws : register(t4);

struct VSIn {
    float3 pos     : POSITION;
    float3 normal  : NORMAL;
    float2 uv1     : TEXCOORD0;
    float2 uv2     : TEXCOORD1;
    float4 col     : COLOR0;
    uint   drawIdx : TEXCOORD2;
};

struct VSOut {
    float4 pos     : SV_Position;
    float2 uv1     : TEXCOORD0;
    float2 uv2     : TEXCOORD1;
    float4 col     : COLOR0;
    nointerpolation uint drawIdx : TEXCOORD2;
    float3 worldPos    : TEXCOORD3;
    float3 worldNormal : TEXCOORD4;
};

VSOut VSMain(VSIn i) {
    VSOut o;
    VfxDrawData d = g_Draws[i.drawIdx];
    float4 lp = float4(i.pos, 1.0);
    float4 wp = float4(
        dot(d.worldRow0, lp),
        dot(d.worldRow1, lp),
        dot(d.worldRow2, lp),
        1.0
    );
    o.pos = float4(
        dot(g_VpRow0, wp),
        dot(g_VpRow1, wp),
        dot(g_VpRow2, wp),
        dot(g_VpRow3, wp)
    );
    o.uv1 = i.uv1;
    o.uv2 = i.uv2;
    o.col = i.col;
    o.drawIdx = i.drawIdx;
    o.worldPos = wp.xyz;
    o.worldNormal = float3(
        dot(d.worldRow0.xyz, i.normal),
        dot(d.worldRow1.xyz, i.normal),
        dot(d.worldRow2.xyz, i.normal)
    );
    return o;
}

Texture2D<float4> tTex1       : register(t0);
Texture2D<float4> tTex2       : register(t1);
Texture2D<float4> tDist       : register(t2);
Texture2D<float>  tDepth      : register(t3);
Texture2D<float4> tAdaptedLum : register(t5);
SamplerState      sTex1       : register(s0);
SamplerState      sTex2       : register(s1);
SamplerState      sDist       : register(s2);

float LinearizeReverseZ(float z_ndc, float nearZ, float farZ) {
    return (nearZ * farZ) / max(z_ndc * (farZ - nearZ) + nearZ, 1e-4);
}

struct PSOut {
    float4 color   : SV_Target0;
    float4 dofMask : SV_Target1;
};

PSOut PSMain(VSOut i) {
    VfxDrawData dData = g_Draws[i.drawIdx];
    float2 rot1 = float2(
        i.uv1.x * dData.uvRot.x - i.uv1.y * dData.uvRot.y,
        i.uv1.x * dData.uvRot.y + i.uv1.y * dData.uvRot.x
    );
    float2 rot2 = float2(
        i.uv2.x * dData.uvRot.z - i.uv2.y * dData.uvRot.w,
        i.uv2.x * dData.uvRot.w + i.uv2.y * dData.uvRot.z
    );
    float2 uv1 = rot1 * dData.uv1St.xy + 0.5 + dData.uv1St.zw;
    float2 uv2 = rot2 * dData.uv2St.xy + 0.5 + dData.uv2St.zw;
    float2 uvd = rot1 * dData.uvdSt.xy + 0.5 + dData.uvdSt.zw;

    uint dflags = (uint)(dData.fxParams.z + 0.5);
    if (dData.fxParams.y > 0.0001) {
        float2 d = tDist.Sample(sDist, uvd).rg;
        float2 off = (d - 0.5) * dData.fxParams.y;
        if ((dflags & 1u) != 0u) uv1 += off;
        if ((dflags & 2u) != 0u) uv2 += off;
    }

    float4 c1 = tTex1.Sample(sTex1, uv1);
    uint c2a = (uint)(dData.fxParams.w + 0.5);
    if ((c2a & 16u) != 0u) {
        c1.a = dot(c1.rgb, float3(0.298912, 0.586611, 0.114478));
    } else if ((c2a & 1u) != 0u) {
        c1.a = max(c1.r, max(c1.g, c1.b));
    }
    if ((c2a & 8u) != 0u) {
        c1.rgb = float3(1.0, 1.0, 1.0);
    }

    int tc2_mode = (int)(dData.fxParams.x + 0.5);
    if (tc2_mode > 0) {
        float4 c2 = tTex2.Sample(sTex2, uv2);
        if ((c2a & 2u) != 0u) {
            c2.a = dot(c2.rgb, float3(0.298912, 0.586611, 0.114478));
        }
        if (tc2_mode == 1) {
            c1.rgb *= c2.rgb * 1.45;
            if ((c2a & 4u) != 0u) c1.a *= c2.a;
        } else if (tc2_mode == 2) {
            c1.rgb += c2.rgb * c2.a;
            if ((c2a & 4u) != 0u) c1.a = saturate(c1.a + c2.a);
        } else {
            if ((c2a & 4u) != 0u) c1.a *= c2.a;
        }
    }

    float4 tint = i.col * dData.tintRgba;
    if (dData.fresnelCtrl.y > 0.5) {
        float3 vDir = normalize(g_CameraPos.xyz - i.worldPos);
        float nLen = length(i.worldNormal);
        float3 nrm = (nLen > 1e-4) ? (i.worldNormal / nLen) : float3(0.0, 1.0, 0.0);
        float ndotv = abs(dot(vDir, nrm));
        float f = pow(max(ndotv, 1e-5), max(dData.fresnelCtrl.x, 0.01));
        tint *= lerp(dData.fresnelEdge, dData.fresnelCenter, f);
    }

    float mask = c1.a * max(max(c1.r, c1.g), c1.b);
    if (mask <= 0.0015 || tint.a <= 0.002) {
        discard;
    }

    float sceneZ = tDepth.Load(int3(int2(i.pos.xy), 0)).r;
    float sceneDist = LinearizeReverseZ(sceneZ, g_ProjParams.x, g_ProjParams.y);
    float partDist = LinearizeReverseZ(i.pos.z, g_ProjParams.x, g_ProjParams.y);
    float softFade = ((dflags & 8u) != 0u)
        ? 1.0
        : saturate((sceneDist - partDist) * 4.5);

    float adaptedL = tAdaptedLum.Load(int3(0, 0, 0)).r;
    float effL = lerp(1.0, max(adaptedL, 0.001), g_ExposureParams.y);
    float expScale = g_ExposureParams.x * rsqrt(max(effL, 0.001));
    float3 rgb = max(c1.rgb * tint.rgb, 0.0) * expScale;
    float alpha = saturate(c1.a * tint.a * softFade);
    int blendEnc = (int)(dData.fresnelCtrl.z + 0.5);
    PSOut o;
    float blendType = 0.0;
    if (blendEnc == 1) {
        o.color = float4(rgb, alpha);
        blendType = 1.0;
    } else if (blendEnc == 2) {
        o.color = float4(saturate(rgb * alpha), alpha);
        blendType = 1.0;
    } else if (blendEnc == 3) {
        o.color = float4(lerp(float3(1.0, 1.0, 1.0), saturate(rgb), alpha), alpha);
        blendType = -1.0;
    } else {
        o.color = float4(rgb, alpha);
        blendType = 0.0;
    }
    float lum = dot(o.color.rgb, float3(0.298910, 0.586610, 0.114480));
    if (blendType < -0.5) {
        lum = 1.0 - lum;
    }
    float dmask = max(1.0 - blendType * blendType, lum);
    o.dofMask = float4(0.0, 0.0, 0.0, saturate(dmask * 2.0) * o.color.a);
    return o;
}
"#;
