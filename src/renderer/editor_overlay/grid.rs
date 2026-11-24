use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11VertexShader,
};

use crate::renderer::d3d_helpers::{create_dynamic_cb, update_dynamic_buffer};
use crate::renderer::shaders::compile_hlsl;

const REVERSE_Z_GRID_BIAS: f32 = 1e-5;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GridCbData {
    view_proj: [f32; 16],
    center_and_step: [f32; 4],
    fade_and_major: [f32; 4],
    bias_and_pad: [f32; 4],
}

pub(crate) struct GridPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb_param: ID3D11Buffer,
}

fn major_step_for(minor_step: f32) -> f32 {
    let ratio = (1.0 / minor_step).round();
    if (2.0..=20.0).contains(&ratio) && (minor_step * ratio - 1.0).abs() < 1e-3 {
        1.0
    } else {
        minor_step * 4.0
    }
}

impl GridPass {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(GRID_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(GRID_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        // SAFETY: Compiled DXBC bytecodes and output COM slots remain live for shader creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let cb_param = create_dynamic_cb(device, std::mem::size_of::<GridCbData>() as u32)?;

        Ok(Self {
            vs: vs.ok_or_else(|| anyhow!("CreateVertexShader (overlay grid) returned null"))?,
            ps: ps.ok_or_else(|| anyhow!("CreatePixelShader (overlay grid) returned null"))?,
            cb_param,
        })
    }

    pub(crate) fn render(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        grid_y: f32,
        grid_step: f32,
    ) -> Result<()> {
        if !grid_y.is_finite() || !camera_pos.is_finite() {
            return Ok(());
        }
        let minor_step = if grid_step.is_finite() {
            grid_step.clamp(0.02, 10.0)
        } else {
            0.25
        };
        let major_step = major_step_for(minor_step);
        let half_extent = (minor_step * 64.0).clamp(24.0, 64.0);
        let fade_end = half_extent * 0.92;
        let fade_start = half_extent * 0.35;

        let cb = GridCbData {
            view_proj: vp_jittered.transpose().to_cols_array(),
            center_and_step: [camera_pos.x, camera_pos.z, grid_y, minor_step],
            fade_and_major: [fade_start, fade_end, half_extent, major_step],
            bias_and_pad: [REVERSE_Z_GRID_BIAS, 0.0, 0.0, 0.0],
        };
        update_dynamic_buffer(ctx, &self.cb_param, cast_slice(std::slice::from_ref(&cb)))?;

        // SAFETY: Vertex shader generates 6 vertices purely from SV_VertexID without VB/IA inputs.
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            let cb_ref = [Some(self.cb_param.clone())];
            ctx.VSSetConstantBuffers(0, Some(&cb_ref));
            ctx.PSSetConstantBuffers(0, Some(&cb_ref));
            ctx.Draw(6, 0);
        }
        Ok(())
    }
}

const GRID_HLSL: &str = r#"
cbuffer OverlayGridParam : register(b0) {
    row_major float4x4 m_ViewProj;
    float4 g_CenterAndStep; // xy = camXZ, z = gridY, w = minorStep
    float4 g_FadeAndMajor;  // x = fadeStart, y = fadeEnd, z = halfExtent, w = majorStep
    float4 g_BiasAndPad;    // x = reverseZBias
};

struct VSOut {
    float4 pos     : SV_Position;
    float2 worldXZ : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    static const float2 CORNERS[6] = {
        float2(-1.0, -1.0),
        float2( 1.0, -1.0),
        float2( 1.0,  1.0),
        float2(-1.0, -1.0),
        float2( 1.0,  1.0),
        float2(-1.0,  1.0),
    };
    float2 localXZ = CORNERS[id] * g_FadeAndMajor.z;
    float2 worldXZ = g_CenterAndStep.xy + localXZ;
    float4 clipPos = mul(m_ViewProj, float4(worldXZ.x, g_CenterAndStep.z, worldXZ.y, 1.0));
    // Homogeneous Reverse-Z bias (+bias * w) shifts z/w by +bias while preserving exact near-plane clipping when w < 0.
    clipPos.z += g_BiasAndPad.x * clipPos.w;
    VSOut o;
    o.pos = clipPos;
    o.worldXZ = worldXZ;
    return o;
}

float gridCoverage(float2 worldXZ, float stepSize, float lineWidthPx) {
    float2 coord = worldXZ / stepSize;
    float2 deriv = max(fwidth(coord), float2(1e-5, 1e-5));
    float2 distPx = abs(frac(coord - 0.5) - 0.5) / deriv;
    float2 lineCov = (1.0 - saturate(distPx - (lineWidthPx - 0.5))) * saturate(1.15 - deriv);
    return max(lineCov.x, lineCov.y);
}

float4 PSMain(VSOut i) : SV_Target {
    float minorCov = gridCoverage(i.worldXZ, g_CenterAndStep.w, 1.0);
    float majorCov = gridCoverage(i.worldXZ, g_FadeAndMajor.w, 1.35);

    float2 axisDeriv = max(fwidth(i.worldXZ), float2(1e-5, 1e-5));
    float xAxisCov = (1.0 - saturate(abs(i.worldXZ.y) / axisDeriv.y - 0.85)) * saturate(1.15 - axisDeriv.y);
    float zAxisCov = (1.0 - saturate(abs(i.worldXZ.x) / axisDeriv.x - 0.85)) * saturate(1.15 - axisDeriv.x);

    float dist = length(i.worldXZ - g_CenterAndStep.xy);
    float radialFade = 1.0 - smoothstep(g_FadeAndMajor.x, g_FadeAndMajor.y, dist);

    float3 rgb = float3(0.68, 0.74, 0.84);
    float alpha = minorCov * 0.24;

    if (majorCov > 0.001) {
        rgb = lerp(rgb, float3(0.86, 0.90, 0.96), majorCov);
        alpha = max(alpha, majorCov * 0.48);
    }
    if (xAxisCov > 0.001) {
        rgb = lerp(rgb, float3(0.95, 0.36, 0.36), xAxisCov);
        alpha = max(alpha, xAxisCov * 0.72);
    }
    if (zAxisCov > 0.001) {
        rgb = lerp(rgb, float3(0.36, 0.62, 0.98), zAxisCov);
        alpha = max(alpha, zAxisCov * 0.72);
    }

    alpha *= radialFade;
    if (alpha <= 0.004) {
        discard;
    }
    return float4(rgb, alpha);
}
"#;
