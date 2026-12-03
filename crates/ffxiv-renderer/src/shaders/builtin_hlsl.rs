use std::ffi::CString;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::core::PCSTR;

use super::disk_cache::{hlsl_cache_key, store_cached_dxbc, try_read_cached_dxbc};
use super::dxbc_isgn::is_valid_dxbc_blob;

pub fn compile_hlsl(source: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let cache_key = hlsl_cache_key(source, entry, target);
    if let Some(cached) = try_read_cached_dxbc(&cache_key) {
        return Ok(cached);
    }
    let entry_c = CString::new(entry)?;
    let target_c = CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: The source byte range, NUL-terminated entry/target strings and output slots live for D3DCompile.
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr().cast()),
            PCSTR(target_c.as_ptr().cast()),
            1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(err) = hr {
        tracing::error!(target: "mirage_prism::renderer::d3d11",
            operation = "shader_compile", hresult = err.code().0, "HLSL compilation failed");
        let msg = errors
            .as_ref()
            // SAFETY: The borrowed error blob owns its reported byte range while the diagnostic string is copied.
            .map(|b| unsafe {
                let slice = std::slice::from_raw_parts(
                    b.GetBufferPointer().cast::<u8>(),
                    b.GetBufferSize(),
                );
                String::from_utf8_lossy(slice).into_owned()
            })
            .unwrap_or_default();
        return Err(crate::diag::CoreError::new(
            "shader_compile_error",
            format!("D3DCompile {entry} ({target}) failed: {err:?}\n{msg}"),
        )
        .with_hresult(err.code().0)
        .into());
    }
    let blob = code.ok_or_else(|| {
        crate::diag::CoreError::new("missing_shader_blob", "D3DCompile returned null blob")
    })?;
    // SAFETY: The owned shader blob keeps GetBufferPointer valid for GetBufferSize bytes until the copy completes.
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
            .to_vec()
    };
    if is_valid_dxbc_blob(&bytes) {
        store_cached_dxbc(cache_key, &bytes);
    }
    Ok(bytes)
}

pub(super) const SHADOW_DEPTH_VS_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowInstances : register(b1) {
    float4 g_InstRows[33 * 6];
};

float4 VSMain(float4 pos : POSITION, uint instId : SV_InstanceID) : SV_Position {
    uint baseIdx = instId * 6;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0], p),
        dot(g_InstRows[baseIdx + 1], p),
        dot(g_InstRows[baseIdx + 2], p)
    );
    return mul(m_ShadowProj, float4(viewPos, 1.0));
}
"#;

pub(super) const SHADOW_CUTOUT_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowInstances : register(b1) {
    float4 g_InstRows[33 * 6];
};

struct ShadowCutoutOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

ShadowCutoutOut VSMain(float4 pos : POSITION, float4 uv : TEXCOORD0, uint instId : SV_InstanceID) {
    ShadowCutoutOut o;
    uint baseIdx = instId * 6;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0], p),
        dot(g_InstRows[baseIdx + 1], p),
        dot(g_InstRows[baseIdx + 2], p)
    );
    o.pos = mul(m_ShadowProj, float4(viewPos, 1.0));
    o.uv = uv.xy;
    return o;
}

Texture2D<float4> tColor0 : register(t0);
SamplerState sColor0 : register(s0);

void PSMain(ShadowCutoutOut i) {
    if (tColor0.Sample(sColor0, i.uv).a < 0.5) {
        discard;
    }
}
"#;

pub(super) const DIR_SHADOW_CSM_HLSL: &str = r#"
cbuffer CommonParam : register(b0) {
    float4 m_RenderTargetSize;
    float4 m_ScreenPosToNdc;
};

cbuffer CameraParam : register(b1) {
    float4 m_CameraPad[14];
    row_major float4x4 m_InvProj;
};

cbuffer CsmResolveParam : register(b2) {
    row_major float4x4 m_ShadowFromView[3];
    float4 m_FadeParam;
    float4 m_TexelSize;
};

Texture2D<float>      tDepth       : register(t0);
Texture2DArray<float> tShadowArray : register(t1);
SamplerComparisonState sShadowCmp  : register(s0);

float4 VSMain(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    return float4(p, 0.5, 1.0);
}

float cascade_edge(float3 uvw) {
    return max(max(abs(uvw.x - 0.5), abs(uvw.y - 0.5)), abs(uvw.z - 0.5));
}

float sample_cascade(uint idx, float3 uvw) {
    float z = saturate(uvw.z);
    if (m_TexelSize.z < 0.5) {
        return tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy, (float)idx), z);
    }
    if (m_TexelSize.z < 1.5) {
        float2 h = m_TexelSize.xy * 0.5;
        float s = 0.0;
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2(-h.x, -h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2( h.x, -h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2(-h.x,  h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2( h.x,  h.y), (float)idx), z);
        return s * 0.25;
    }
    static const float2 POISSON9[9] = {
        float2( 0.000,  0.000),
        float2(-0.613,  0.341),
        float2( 0.654,  0.295),
        float2(-0.184, -0.731),
        float2( 0.422, -0.588),
        float2(-0.871, -0.228),
        float2( 0.205,  0.869),
        float2(-0.347,  0.805),
        float2( 0.855, -0.264)
    };
    float2 r = m_TexelSize.xy * 1.25;
    float s = 0.0;
    [unroll]
    for (uint k = 0; k < 9; ++k) {
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + POISSON9[k] * r, (float)idx), z);
    }
    return s * (1.0 / 9.0);
}

float4 PSMain(float4 pos : SV_Position) : SV_Target {
    float d = tDepth.Load(int3((int2)pos.xy, 0));
    if (d <= 0.000001) {
        return float4(1.0, 1.0, 1.0, 1.0);
    }
    float2 ndc = pos.xy * m_ScreenPosToNdc.xy + m_ScreenPosToNdc.zw;
    float4 vh = mul(m_InvProj, float4(ndc, d, 1.0));
    float3 view_pos = vh.xyz / vh.w;
    float4 vp4 = float4(view_pos, 1.0);

    float limit = 0.495;
    float band = max(m_FadeParam.w, 0.0001);
    uint count = (uint)m_FadeParam.z;

    float shadow = 1.0;
    float3 uvw0 = mul(m_ShadowFromView[0], vp4).xyz;
    float e0 = cascade_edge(uvw0);
    if (e0 < limit) {
        shadow = sample_cascade(0, uvw0);
        if (count > 1 && e0 > limit - band) {
            float3 uvw1 = mul(m_ShadowFromView[1], vp4).xyz;
            if (cascade_edge(uvw1) < limit) {
                shadow = lerp(shadow, sample_cascade(1, uvw1), saturate((e0 - (limit - band)) / band));
            }
        }
    } else if (count > 1) {
        float3 uvw1 = mul(m_ShadowFromView[1], vp4).xyz;
        float e1 = cascade_edge(uvw1);
        if (e1 < limit) {
            shadow = sample_cascade(1, uvw1);
            if (count > 2 && e1 > limit - band) {
                float3 uvw2 = mul(m_ShadowFromView[2], vp4).xyz;
                if (cascade_edge(uvw2) < limit) {
                    shadow = lerp(shadow, sample_cascade(2, uvw2), saturate((e1 - (limit - band)) / band));
                }
            }
        } else if (count > 2) {
            float3 uvw2 = mul(m_ShadowFromView[2], vp4).xyz;
            if (cascade_edge(uvw2) < limit) {
                shadow = sample_cascade(2, uvw2);
            }
        }
    }

    if (m_FadeParam.y > 0.0) {
        float fade = saturate((-view_pos.z - m_FadeParam.x) * m_FadeParam.y);
        shadow = lerp(shadow, 1.0, fade * fade);
    }
    return float4(shadow, shadow, shadow, shadow);
}
"#;

pub(super) const PRESENT_HLSL: &str = r#"
cbuffer PresentParam : register(b0) {
    uint g_Mode;
    float g_Exposure;
    float g_Width;
    float g_Height;
};

Texture2D<float4> tHdr        : register(t0);
Texture2D<float4> tGBuf0      : register(t1);
Texture2D<float4> tGBuf1      : register(t2);
Texture2D<float4> tGBuf2      : register(t3);
Texture2D<float4> tLightDif   : register(t4);
Texture2D<float>  tDepth      : register(t5);
Texture2D<float>  tOcclusion  : register(t6);
Texture2D<float>  tShadowMask : register(t7);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    o.uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}

float3 ACESFilm(float3 x) {
    float a = 2.51;
    float b = 0.03;
    float c = 2.43;
    float d = 0.59;
    float e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

float4 PSMain(VSOut input) : SV_Target {
    int3 coord = int3((int2)input.pos.xy, 0);
    float d = tDepth.Load(coord);

    if (d <= 0.000001) {
        if (g_Mode == 6) {
            return float4(0.0, 0.0, 0.0, 1.0);
        }
        if (g_Mode == 8 || g_Mode == 9) {
            return float4(1.0, 1.0, 1.0, 1.0);
        }
        float3 bg = lerp(float3(0.08, 0.09, 0.12), float3(0.16, 0.19, 0.25), saturate(input.uv.y));
        return float4(bg, 1.0);
    }

    if (g_Mode == 2) {
        return float4(tGBuf2.Load(coord).rgb, 1.0);
    } else if (g_Mode == 3) {
        return float4(tGBuf0.Load(coord).rgb, 1.0);
    } else if (g_Mode == 4) {
        return float4(tGBuf1.Load(coord).rgb, 1.0);
    } else if (g_Mode == 5) {
        float3 ld = ACESFilm(max(tLightDif.Load(coord).rgb, 0.0));
        return float4(pow(ld, 1.0 / 2.2), 1.0);
    } else if (g_Mode == 6) {
        float vis = pow(saturate(d), 0.25);
        return float4(vis, vis, vis, 1.0);
    } else if (g_Mode == 8) {
        float ao = saturate(tOcclusion.Load(coord));
        return float4(ao, ao, ao, 1.0);
    } else if (g_Mode == 9) {
        float sh = saturate(tShadowMask.Load(coord));
        return float4(sh, sh, sh, 1.0);
    }

    // bg_composite writes sqrt(linear) into hdr_composite
    float3 compSqrt = max(tHdr.Load(coord).rgb, 0.0);
    float3 hdrLinear = (compSqrt * compSqrt) * g_Exposure;
    float3 mapped = ACESFilm(hdrLinear);
    return float4(pow(mapped, 1.0 / 2.2), 1.0);
}
"#;
