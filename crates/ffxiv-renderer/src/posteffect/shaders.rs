pub(super) const POST_VS_HLSL: &str = r#"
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
"#;

pub(super) const BLOOM_BLUR_VS_HLSL: &str = r#"
cbuffer BlurStep : register(b0) {
    float2 g_Step;
    float2 g_Pad;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv0 : TEXCOORD0;
    float4 uv1 : TEXCOORD1;
    float4 uv2 : TEXCOORD2;
    float4 uv3 : TEXCOORD3;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    float2 uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    // Symmetric 7-tap bilinear weights matched to BloomBlur_Linear.shcd ICB (retail PostEffectManager):
    // uv1.xy (0.598), uv1.zw / uv3.xy (0.891 @ +-1.40733), uv2.xy / uv3.zw (0.275 @ +-3.29421), uv2.zw / uv0 (0.033 @ +-5.20181)
    o.uv0 = uv - g_Step * 5.20181;
    o.uv1 = float4(uv, uv + g_Step * 1.40733);
    o.uv2 = float4(uv + g_Step * 3.29421, uv + g_Step * 5.20181);
    o.uv3 = float4(uv - g_Step * 1.40733, uv - g_Step * 3.29421);
    return o;
}
"#;

pub(super) const GAUSS_5X5_VS_HLSL: &str = r#"
cbuffer BlurStep : register(b0) {
    float2 g_Step;
    float2 g_Pad;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv0 : TEXCOORD0;
    float4 uv1 : TEXCOORD1;
    float4 uv2 : TEXCOORD2;
    float4 uv3 : TEXCOORD3;
    float4 uv4 : TEXCOORD4;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    float2 uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    float2 d = g_Step * 1.182425;
    o.uv0 = uv + float2( d.x,  d.y);
    o.uv1 = float4(uv, uv + float2(-d.x, 0.0));
    o.uv2 = float4(uv + float2( d.x, 0.0), uv + float2(0.0, -d.y));
    o.uv3 = float4(uv + float2(0.0,  d.y), uv + float2(-d.x, -d.y));
    o.uv4 = float4(uv + float2(-d.x,  d.y), uv + float2( d.x, -d.y));
    return o;
}
"#;

// Note: Retail ffxiv_dx11.exe embeds native CMAA2/TSCMAA/FSR1/DLSS while SqPack provides
// FXAALuma.shcd, FXAA.shcd, and GtaoTAA.shcd. Our post-tonemap AA pairs refined TAA resolve
// (with 3x3 depth disocclusion + anti-ringing sharpen) with native FXAALuma.shcd + FXAA.shcd.
pub(super) const TAA_RESOLVE_PS_HLSL: &str = r#"
cbuffer TaaParam : register(b0) {
    float4 g_TexSize;    // w, h, 1/w, 1/h
    float4 g_TaaCtrl;    // reset, sharpen_strength, clip_sigma, depth_prev_valid
};

Texture2D<float4> tCurrent   : register(t0);
Texture2D<float4> tHistory   : register(t1);
Texture2D<float2> tVelocity  : register(t2);
Texture2D<float>  tDepth     : register(t3);
Texture2D<float>  tDepthPrev : register(t4);
SamplerState sLinear : register(s0);
SamplerState sPoint  : register(s1);

float3 RgbToYCoCg(float3 c) {
    float y  = dot(c, float3(0.25, 0.50, 0.25));
    float co = dot(c, float3(0.50, 0.00, -0.50));
    float cg = dot(c, float3(-0.25, 0.50, -0.25));
    return float3(y, co, cg);
}

// Output alpha carries FXAA luma with the exact `FXAALuma.shcd` weights (no gamma), so the default
// TAA + FXAA path feeds `FXAA.shcd` directly. History reads only `.rgb`, so alpha never feeds back.
// FXAALuma read the RGBA16F-stored color, so luma is taken from the half-rounded RGB for parity.
float4 WithFxaaLuma(float3 rgb) {
    float3 stored = f16tof32(f32tof16(rgb));
    return float4(rgb, dot(stored, float3(0.298910, 0.586610, 0.114480)));
}

float3 YCoCgToRgb(float3 ycc) {
    float y = ycc.x;
    float co = ycc.y;
    float cg = ycc.z;
    return float3(y + co - cg, y + cg, y - co - cg);
}

float4 PSMain(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    int2 px = int2(pos.xy);
    int2 maxPx = int2(g_TexSize.xy) - int2(1, 1);

    // Closest depth in 3x3 neighborhood (reverse-Z => largest depth is nearest)
    float bestDepth = -1.0;
    int2 bestPx = px;
    float3 m1 = 0.0;
    float3 m2 = 0.0;
    float3 rgbMin = 65504.0;
    float3 rgbMax = 0.0;
    float3 nTop = 0.0, nBot = 0.0, nLeft = 0.0, nRight = 0.0;
    float3 currCenter = 0.0;

    [unroll]
    for (int dy = -1; dy <= 1; dy++) {
        [unroll]
        for (int dx = -1; dx <= 1; dx++) {
            int2 p = clamp(px + int2(dx, dy), int2(0, 0), maxPx);
            float d = tDepth.Load(int3(p, 0));
            if (d > bestDepth) {
                bestDepth = d;
                bestPx = p;
            }
            float3 c = max(tCurrent.Load(int3(p, 0)).rgb, 0.0);
            rgbMin = min(rgbMin, c);
            rgbMax = max(rgbMax, c);
            if (dx == 0 && dy == 0) currCenter = c;
            if (dx == 0 && dy == -1) nTop = c;
            if (dx == 0 && dy == 1)  nBot = c;
            if (dx == -1 && dy == 0) nLeft = c;
            if (dx == 1 && dy == 0)  nRight = c;

            float3 ycc = RgbToYCoCg(c);
            m1 += ycc;
            m2 += ycc * ycc;
        }
    }

    float2 vel = tVelocity.Load(int3(bestPx, 0));
    float2 prevUv = uv + vel;

    bool valid = (g_TaaCtrl.x < 0.5)
        && all(prevUv >= float2(0.0, 0.0))
        && all(prevUv <= float2(1.0, 1.0));

    if (!valid) {
        return WithFxaaLuma(currCenter);
    }

    float disocc = 0.0;
    if (g_TaaCtrl.w > 0.5) {
        float prevDepth = tDepthPrev.SampleLevel(sPoint, prevUv, 0);
        float depthDiff = abs(bestDepth - prevDepth);
        float depthTol = max(bestDepth, prevDepth) * 0.15 + 0.002;
        disocc = saturate((depthDiff - depthTol) * 20.0);
    }

    float velPx = length(vel * g_TexSize.xy);
    float motionFactor = max(saturate(velPx * 0.25), disocc);
    float sigma = lerp(g_TaaCtrl.z, 0.75, motionFactor);

    float3 mean = m1 / 9.0;
    float3 var = max(m2 / 9.0 - mean * mean, 0.0);
    float3 stddev = sqrt(var) * sigma;
    float3 boxMin = mean - stddev;
    float3 boxMax = mean + stddev;

    float3 histRgb = max(tHistory.SampleLevel(sLinear, prevUv, 0).rgb, 0.0);
    float3 histYcc = clamp(RgbToYCoCg(histRgb), boxMin, boxMax);
    float3 clippedHist = max(YCoCgToRgb(histYcc), 0.0);

    // Anti-ringing 5-tap edge sharpen clamped to local 3x3 min/max bounds
    float3 blurAvg = 0.25 * (nTop + nBot + nLeft + nRight);
    float3 currSharp = clamp(currCenter + (currCenter - blurAvg) * g_TaaCtrl.y, rgbMin, rgbMax);

    float alpha = lerp(0.20, 0.45, motionFactor);
    float3 resolved = lerp(clippedHist, currSharp, alpha);
    return WithFxaaLuma(max(resolved, 0.0));
}
"#;

pub(super) const LUM_VS_HLSL: &str = r#"
cbuffer LumStep : register(b0) {
    float2 g_Offset;
    float2 g_Pad;
};

struct VSOut {
    float4 pos : SV_Position;
    float4 uv0 : TEXCOORD0;
    float4 uv1 : TEXCOORD1;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    float2 uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    float2 d = g_Offset;
    o.uv0 = float4(uv + float2(-d.x, -d.y), uv + float2(d.x, -d.y));
    o.uv1 = float4(uv + float2(-d.x,  d.y), uv + float2(d.x,  d.y));
    return o;
}
"#;

pub(super) const GLARE_DOWNSAMPLE_VS_HLSL: &str = r#"
cbuffer DownsampleStep : register(b0) {
    float2 g_HalfTexel;
    float2 g_Pad;
};

struct VSOut {
    float4 pos : SV_Position;
    float4 uv0 : TEXCOORD0;
    float4 uv1 : TEXCOORD1;
    float2 uv2 : TEXCOORD2;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    float2 uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    o.uv0 = float4(uv, uv + float2(-g_HalfTexel.x, -g_HalfTexel.y));
    o.uv1 = float4(uv + float2( g_HalfTexel.x, -g_HalfTexel.y), uv + float2(-g_HalfTexel.x,  g_HalfTexel.y));
    o.uv2 = uv + float2( g_HalfTexel.x,  g_HalfTexel.y);
    return o;
}
"#;

pub(super) const VIGNETTE_VS_HLSL: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
    float2 p   : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    o.p = p;
    return o;
}
"#;
