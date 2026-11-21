use std::mem::size_of;

use anyhow::Result;
use bytemuck::{Pod, Zeroable, cast_slice};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, ID3D11Buffer, ID3D11DeviceContext,
};

pub(super) const MAX_QUAD_VERTS: usize = 2048 * 6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct VfxVertex {
    pub pos: [f32; 3],
    pub uv1: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct VfxDrawCb {
    pub world_rows: [[f32; 4]; 3],
    pub vp_rows: [[f32; 4]; 4],
    pub uv1_st: [f32; 4],
    pub uv2_st: [f32; 4],
    pub uvd_st: [f32; 4],
    pub tint_rgba: [f32; 4],
    pub fx_params: [f32; 4],   // [tc2_mode, dist_power, dist_flags_and_add, c2a_flags]
    pub proj_params: [f32; 4], // [near, far, 1/width, 1/height]
}

pub(super) fn upload_cb(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, cb: &VfxDrawCb) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(
            bytemuck::bytes_of(cb).as_ptr(),
            mapped.pData.cast::<u8>(),
            size_of::<VfxDrawCb>(),
        );
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub(super) fn upload_verts(
    ctx: &ID3D11DeviceContext,
    vb: &ID3D11Buffer,
    verts: &[VfxVertex],
) -> Result<()> {
    let count = verts.len().min(MAX_QUAD_VERTS);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        ctx.Map(vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let bytes = cast_slice::<VfxVertex, u8>(&verts[..count]);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast::<u8>(), bytes.len());
        ctx.Unmap(vb, 0);
    }
    Ok(())
}

pub(super) const VFX_HLSL: &str = r#"
cbuffer VfxDrawCb : register(b0) {
    float4 g_WorldRow0;
    float4 g_WorldRow1;
    float4 g_WorldRow2;
    float4 g_VpRow0;
    float4 g_VpRow1;
    float4 g_VpRow2;
    float4 g_VpRow3;
    float4 g_Uv1St;      // scale.xy, scroll.xy
    float4 g_Uv2St;
    float4 g_UvdSt;
    float4 g_TintRgba;
    float4 g_FxParams;   // x=tc2_mode, y=dist_power, z=dist_flags|add4|model8, w=c2a_flags
    float4 g_ProjParams; // x=near, y=far, z=invW, w=invH
};

struct VSIn {
    float3 pos : POSITION;
    float2 uv1 : TEXCOORD0;
    float2 uv2 : TEXCOORD1;
    float4 col : COLOR0;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv1 : TEXCOORD0;
    float2 uv2 : TEXCOORD1;
    float4 col : COLOR0;
};

VSOut VSMain(VSIn i) {
    VSOut o;
    float4 lp = float4(i.pos, 1.0);
    float4 wp = float4(
        dot(g_WorldRow0, lp),
        dot(g_WorldRow1, lp),
        dot(g_WorldRow2, lp),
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
    return o;
}

Texture2D<float4> tTex1  : register(t0);
Texture2D<float4> tTex2  : register(t1);
Texture2D<float4> tDist  : register(t2);
Texture2D<float>  tDepth : register(t3);
SamplerState      sTex1  : register(s0);
SamplerState      sTex2  : register(s1);
SamplerState      sDist  : register(s2);

float LinearizeReverseZ(float z_ndc, float nearZ, float farZ) {
    return (nearZ * farZ) / max(z_ndc * (farZ - nearZ) + nearZ, 1e-4);
}

float4 PSMain(VSOut i) : SV_Target0 {
    float2 uv1 = i.uv1 * g_Uv1St.xy + 0.5 + g_Uv1St.zw;
    float2 uv2 = i.uv2 * g_Uv2St.xy + 0.5 + g_Uv2St.zw;
    float2 uvd = i.uv1 * g_UvdSt.xy + 0.5 + g_UvdSt.zw;

    uint dflags = (uint)(g_FxParams.z + 0.5);
    if (g_FxParams.y > 0.0001) {
        float2 d = tDist.Sample(sDist, uvd).rg;
        float2 off = (d - 0.5) * g_FxParams.y;
        if ((dflags & 1u) != 0u) uv1 += off;
        if ((dflags & 2u) != 0u) uv2 += off;
    }

    float4 c1 = tTex1.Sample(sTex1, uv1);
    uint c2a = (uint)(g_FxParams.w + 0.5);
    if ((c2a & 1u) != 0u) {
        c1.a = max(c1.r, max(c1.g, c1.b));
    }
    if ((c2a & 8u) != 0u) {
        c1.rgb = float3(1.0, 1.0, 1.0);
    }

    int tc2_mode = (int)(g_FxParams.x + 0.5);
    if (tc2_mode > 0) {
        float4 c2 = tTex2.Sample(sTex2, uv2);
        if ((c2a & 2u) != 0u) {
            c2.a = max(c2.r, max(c2.g, c2.b));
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

    float4 tint = i.col * g_TintRgba;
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

    float3 rgb = c1.rgb * tint.rgb;
    float alpha = saturate(c1.a * tint.a * softFade);
    if ((dflags & 4u) != 0u) {
        return float4(rgb * alpha, alpha);
    }
    return float4(rgb, alpha);
}
"#;
