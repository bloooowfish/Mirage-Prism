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
    // Symmetric 7-tap bilinear weights matched to BloomBlur_Linear.shcd ICB:
    // uv1.xy (0.598), uv1.zw / uv3.xy (0.891 @ +-1.45), uv2.xy / uv3.zw (0.275 @ +-3.35), uv2.zw / uv0 (0.033 @ +-5.2)
    o.uv0 = uv - g_Step * 5.20;
    o.uv1 = float4(uv, uv + g_Step * 1.45);
    o.uv2 = float4(uv + g_Step * 3.35, uv + g_Step * 5.20);
    o.uv3 = float4(uv - g_Step * 1.45, uv - g_Step * 3.35);
    return o;
}
"#;

pub(super) const TAA_RESOLVE_PS_HLSL: &str = r#"
cbuffer TaaParam : register(b0) {
    float4 g_TexSize;    // w, h, 1/w, 1/h
    float4 g_TaaCtrl;    // reset, sharpen_strength, clip_sigma, pad
};

Texture2D<float4> tCurrent : register(t0);
Texture2D<float4> tHistory : register(t1);
Texture2D<float2> tVelocity : register(t2);
Texture2D<float>  tDepth    : register(t3);
SamplerState sLinear : register(s0);
SamplerState sPoint  : register(s1);

float3 RgbToYCoCg(float3 c) {
    float y  = dot(c, float3(0.25, 0.50, 0.25));
    float co = dot(c, float3(0.50, 0.00, -0.50));
    float cg = dot(c, float3(-0.25, 0.50, -0.25));
    return float3(y, co, cg);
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
            float3 c = saturate(tCurrent.Load(int3(p, 0)).rgb);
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
        return float4(currCenter, 1.0);
    }

    float3 mean = m1 / 9.0;
    float3 var = max(m2 / 9.0 - mean * mean, 0.0);
    float3 stddev = sqrt(var) * g_TaaCtrl.z;
    float3 boxMin = mean - stddev;
    float3 boxMax = mean + stddev;

    float3 histRgb = saturate(tHistory.SampleLevel(sLinear, prevUv, 0).rgb);
    float3 histYcc = clamp(RgbToYCoCg(histRgb), boxMin, boxMax);
    float3 clippedHist = saturate(YCoCgToRgb(histYcc));

    // Moderate 5-tap edge sharpen on current input to preserve crisp wood & foliage detail
    float3 blurAvg = 0.25 * (nTop + nBot + nLeft + nRight);
    float3 currSharp = saturate(currCenter + (currCenter - blurAvg) * g_TaaCtrl.y);

    float velPx = length(vel * g_TexSize.xy);
    float alpha = lerp(0.12, 0.35, saturate(velPx * 0.25));
    float3 resolved = lerp(clippedHist, currSharp, alpha);
    return float4(saturate(resolved), 1.0);
}
"#;

pub(super) const LUM_VS_HLSL: &str = r#"
cbuffer LumStep : register(b0) {
    float2 g_Step;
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
    float2 d = g_Step * 0.5;
    o.uv0 = float4(uv + float2(-d.x, -d.y), uv + float2(d.x, -d.y));
    o.uv1 = float4(uv + float2(-d.x,  d.y), uv + float2(d.x,  d.y));
    return o;
}
"#;

pub(super) const VIEW_DEPTH_PS_HLSL: &str = r#"
cbuffer ViewDepthParam : register(b0) {
    float4 g_CamNearFar;
};
Texture2D<float> tDepth : register(t0);
SamplerState sPoint : register(s0);
float4 PSMain(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float z = tDepth.Sample(sPoint, uv);
    bool isSky = (z <= 1e-6);
    float d = isSky
        ? 6502.5
        : clamp((g_CamNearFar.x * g_CamNearFar.y) / max(z * (g_CamNearFar.y - g_CamNearFar.x) + g_CamNearFar.x, 1e-4), 0.0, 6502.5);
    float hi = floor(d / 25.5);
    float r = saturate(hi / 255.0);
    float g = saturate((d - 25.5 * hi) / 25.5);
    float sky = isSky ? 1.0 : 0.0;
    return float4(r, g, 1.0 - sky, sky);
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
