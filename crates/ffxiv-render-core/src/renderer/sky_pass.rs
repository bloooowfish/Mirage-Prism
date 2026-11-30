use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11VertexShader,
};

use super::d3d_helpers::{create_dynamic_cb, update_dynamic_buffer};
use super::shaders::compile_hlsl;
use crate::assets::env::EvaluatedEnv;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(super) struct SkyPassCb {
    pub(super) inv_vp_row0: [f32; 4],
    pub(super) inv_vp_row1: [f32; 4],
    pub(super) inv_vp_row2: [f32; 4],
    pub(super) inv_vp_row3: [f32; 4],
    pub(super) zenith_color: [f32; 4],
    pub(super) horizon_color: [f32; 4],
    pub(super) ground_color: [f32; 4],
    pub(super) sun_dir_and_strength: [f32; 4],
    pub(super) sun_color_and_warmth: [f32; 4],
}

pub(super) struct SkyDrawParams<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) hdr_rtv: &'a ID3D11RenderTargetView,
    pub(super) ds_disabled: &'a ID3D11DepthStencilState,
    pub(super) bs_opaque: &'a ID3D11BlendState,
    pub(super) rs_cull_none: &'a ID3D11RasterizerState,
    pub(super) eval_env: &'a EvaluatedEnv,
    pub(super) view: Mat4,
    pub(super) proj: Mat4,
    pub(super) hdr_scale: f32,
}

pub(super) struct SkyPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
}

impl SkyPass {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(SKY_PASS_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(SKY_PASS_HLSL, "PSMain", "ps_5_0")?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: The D3D11 device reads the borrowed DXBC slices during shader creation and
        // writes owned COM shader references into the output options.
        unsafe {
            device
                .CreateVertexShader(&vs_bc, None, Some(&mut vs))
                .context("CreateVertexShader failed for SkyPass")?;
            device
                .CreatePixelShader(&ps_bc, None, Some(&mut ps))
                .context("CreatePixelShader failed for SkyPass")?;
        }
        let vs = vs.ok_or_else(|| anyhow!("CreateVertexShader returned null for SkyPass"))?;
        let ps = ps.ok_or_else(|| anyhow!("CreatePixelShader returned null for SkyPass"))?;
        let cb = create_dynamic_cb(device, std::mem::size_of::<SkyPassCb>() as u32)?;
        Ok(Self { vs, ps, cb })
    }

    pub(super) fn draw(&self, params: &SkyDrawParams<'_>) -> Result<()> {
        let cb_data = pack_sky_cb(params.eval_env, params.view, params.proj, params.hdr_scale);
        update_dynamic_buffer(params.ctx, &self.cb, bytemuck::bytes_of(&cb_data))?;

        let ctx = params.ctx;
        let rtvs = [Some(params.hdr_rtv.clone())];
        let cbs = [Some(self.cb.clone())];
        // SAFETY: All D3D11 state objects, shaders, RTV, and constant buffer belong to the same
        // device and stay alive for the draw. No DSV or vertex buffer is bound because the
        // fullscreen triangle is generated from SV_VertexID with depth testing/writing disabled.
        unsafe {
            ctx.OMSetRenderTargets(Some(&rtvs), None);
            ctx.OMSetDepthStencilState(params.ds_disabled, 0);
            ctx.OMSetBlendState(params.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.RSSetState(params.rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&cbs));
            ctx.Draw(3, 0);
        }
        Ok(())
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sanitize_rgb(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if rgb.iter().all(|v| v.is_finite()) {
        [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]
    } else {
        fallback
    }
}

pub(super) fn pack_sky_cb(
    eval_env: &EvaluatedEnv,
    view: Mat4,
    proj: Mat4,
    hdr_scale: f32,
) -> SkyPassCb {
    // Strip camera translation so world-ray reconstruction is exact at large coordinates.
    let view_rot = Mat4::from_cols(view.x_axis, view.y_axis, view.z_axis, Vec4::W);
    let inv_vp = (proj * view_rot).inverse();
    let inv_t = inv_vp.transpose();

    let day = eval_env.daylight_factor.clamp(0.0, 1.0);
    let twilight = if eval_env.is_day {
        (1.0 - (day - 0.22).abs() / 0.22).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut zenith = lerp3([0.008, 0.015, 0.042], [0.11, 0.30, 0.76], day.powf(0.65));
    let mut horizon = lerp3([0.025, 0.040, 0.080], [0.50, 0.70, 0.92], day.powf(0.55));
    horizon = lerp3(horizon, [0.84, 0.44, 0.22], twilight * 0.45);
    let mut ground = lerp3([0.012, 0.016, 0.024], [0.25, 0.30, 0.35], day.powf(0.60));

    let precip_overcast = eval_env
        .rain_density
        .max(eval_env.snow_density)
        .clamp(0.0, 1.0);
    if precip_overcast > 1e-3 {
        let overcast_zenith = lerp3([0.014, 0.018, 0.026], [0.24, 0.29, 0.35], day.powf(0.55));
        let overcast_horizon = lerp3([0.024, 0.028, 0.036], [0.42, 0.47, 0.54], day.powf(0.55));
        let cloud_blend = (precip_overcast * 0.72).clamp(0.0, 0.72);
        zenith = lerp3(zenith, overcast_zenith, cloud_blend);
        horizon = lerp3(horizon, overcast_horizon, cloud_blend * 0.85);
    }

    // Blend authentic zone sky SH L0 tint when present.
    let sky_l0 = sanitize_rgb(
        [
            eval_env.sky_sh_r[3],
            eval_env.sky_sh_g[3],
            eval_env.sky_sh_b[3],
        ],
        [0.0; 3],
    );
    let sky_l0_max = sky_l0[0].max(sky_l0[1]).max(sky_l0[2]);
    if sky_l0_max > 0.01 {
        let clamped_sky = [
            sky_l0[0].clamp(0.0, 1.5),
            sky_l0[1].clamp(0.0, 1.5),
            sky_l0[2].clamp(0.0, 1.5),
        ];
        zenith = lerp3(zenith, clamped_sky, 0.35);
    }

    // Blend zone fog color into the horizon & ground mist so distant ward fog matches seamlessly.
    let fog_rgb = sanitize_rgb(eval_env.fog.fog_color, [0.0; 3]);
    let fog_luma = 0.2126 * fog_rgb[0] + 0.7152 * fog_rgb[1] + 0.0722 * fog_rgb[2];
    if eval_env.fog_enabled && fog_luma > 0.005 {
        let clamped_fog = [
            fog_rgb[0].clamp(0.0, 1.5),
            fog_rgb[1].clamp(0.0, 1.5),
            fog_rgb[2].clamp(0.0, 1.5),
        ];
        horizon = lerp3(horizon, clamped_fog, 0.50);
        ground = lerp3(
            ground,
            [
                clamped_fog[0] * 0.55,
                clamped_fog[1] * 0.55,
                clamped_fog[2] * 0.55,
            ],
            0.35,
        );
    }

    let sun_dir = eval_env
        .sun_dir
        .normalize_or(Vec3::new(0.35, 0.80, -0.45).normalize());
    let raw_sun = sanitize_rgb(eval_env.dir_light_color_sq, [1.0, 0.94, 0.84]);
    let raw_sun_max = raw_sun[0].max(raw_sun[1]).max(raw_sun[2]);
    let sun_color = if eval_env.is_day {
        if raw_sun_max > 0.05 {
            let norm = 1.0 / raw_sun_max;
            lerp3(
                [1.0, 0.95, 0.84],
                [raw_sun[0] * norm, raw_sun[1] * norm, raw_sun[2] * norm],
                0.65,
            )
        } else {
            [1.0, 0.94, 0.82]
        }
    } else {
        [0.55, 0.68, 0.92]
    };
    let base_sun_strength = if eval_env.is_day {
        0.55 + 0.45 * day
    } else {
        0.22
    };
    let sun_strength = base_sun_strength * (1.0 - precip_overcast * 0.75);
    let horizon_warmth = if eval_env.is_day {
        0.16 + 0.48 * twilight
    } else {
        0.04
    };

    SkyPassCb {
        inv_vp_row0: inv_t.x_axis.to_array(),
        inv_vp_row1: inv_t.y_axis.to_array(),
        inv_vp_row2: inv_t.z_axis.to_array(),
        inv_vp_row3: inv_t.w_axis.to_array(),
        zenith_color: [zenith[0], zenith[1], zenith[2], day],
        horizon_color: [
            horizon[0],
            horizon[1],
            horizon[2],
            hdr_scale.clamp(0.1, 2.0),
        ],
        ground_color: [ground[0], ground[1], ground[2], twilight],
        sun_dir_and_strength: [sun_dir.x, sun_dir.y, sun_dir.z, sun_strength],
        sun_color_and_warmth: [sun_color[0], sun_color[1], sun_color[2], horizon_warmth],
    }
}

const SKY_PASS_HLSL: &str = r#"
cbuffer SkyPassCb : register(b0) {
    float4 g_InvVpRow0;
    float4 g_InvVpRow1;
    float4 g_InvVpRow2;
    float4 g_InvVpRow3;
    float4 g_ZenithColor;        // xyz = linear RGB, w = daylight factor
    float4 g_HorizonColor;       // xyz = linear RGB, w = hdr_scale
    float4 g_GroundColor;        // xyz = linear RGB, w = twilight factor
    float4 g_SunDirAndStrength;  // xyz = normalized sun/moon dir, w = strength
    float4 g_SunColorAndWarmth;  // xyz = linear sun tint, w = horizon warmth
};

struct VSOut {
    float4 pos : SV_Position;
    float2 ndc : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.0, 1.0);
    o.ndc = p;
    return o;
}

float4 PSMain(VSOut i) : SV_Target {
    float4 clip = float4(i.ndc.x, i.ndc.y, 0.5, 1.0);
    float4 world = float4(
        dot(g_InvVpRow0, clip),
        dot(g_InvVpRow1, clip),
        dot(g_InvVpRow2, clip),
        dot(g_InvVpRow3, clip)
    );
    float invW = (world.w >= 0.0) ? (1.0 / max(world.w, 1e-6)) : (-1.0 / max(-world.w, 1e-6));
    float3 dir = normalize(world.xyz * invW);

    float3 zenith = g_ZenithColor.rgb;
    float3 horizon = g_HorizonColor.rgb;
    float3 ground = g_GroundColor.rgb;

    float3 sky;
    if (dir.y >= 0.0) {
        float up = saturate(dir.y);
        float skyT = pow(up, 0.52);
        sky = lerp(horizon, zenith, skyT);
        float haze = pow(1.0 - up, 6.0);
        sky = lerp(sky, horizon * 1.06, haze * 0.35);
    } else {
        float down = saturate(-dir.y);
        float groundT = pow(down, 0.42);
        sky = lerp(horizon, ground, groundT);
    }

    float3 sunDir = normalize(g_SunDirAndStrength.xyz);
    float sunStrength = g_SunDirAndStrength.w;
    float3 sunColor = g_SunColorAndWarmth.rgb;
    float horizonWarmth = g_SunColorAndWarmth.w;

    float2 dirXZ = dir.xz;
    float2 sunXZ = sunDir.xz;
    float dirXZLen = length(dirXZ);
    float sunXZLen = length(sunXZ);
    float azAlign = (dirXZLen > 1e-4 && sunXZLen > 1e-4)
        ? saturate(dot(dirXZ / dirXZLen, sunXZ / sunXZLen))
        : 0.0;
    float horizonBand = pow(1.0 - saturate(abs(dir.y)), 4.0);
    sky += sunColor * (horizonBand * azAlign * horizonWarmth * 0.45);

    float sunCos = dot(dir, sunDir);
    float aboveHorizon = smoothstep(-0.08, 0.08, dir.y);
    float mieGlow = pow(saturate(sunCos), 10.0) * 0.22 * sunStrength * aboveHorizon;
    float corona = pow(saturate(sunCos), 160.0) * 0.85 * sunStrength * aboveHorizon;
    float disc = smoothstep(0.99935, 0.99975, sunCos) * 2.6 * sunStrength * smoothstep(-0.03, 0.05, dir.y);
    sky += sunColor * (mieGlow + corona + disc);

    // Match bg_composite.shpk HDR target encoding: sqrt(linear) * hdr_scale.
    float hdrScale = g_HorizonColor.w;
    float3 encoded = sqrt(max(sky, 0.0)) * hdrScale;
    return float4(encoded, 0.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::camera::Camera;

    #[test]
    fn sky_pass_cb_layout_and_midday_vs_midnight() {
        assert_eq!(std::mem::size_of::<SkyPassCb>(), 144);
        assert_eq!(std::mem::size_of::<SkyPassCb>() % 16, 0);

        use crate::assets::env::ZoneEnvironment;
        let env = ZoneEnvironment {
            is_indoor_housing: false,
            ..ZoneEnvironment::default()
        };
        let noon = env.evaluate(12.0);
        let midnight = env.evaluate(0.0);
        let cam = Camera::look_at(Vec3::new(10.0, 4.0, 20.0), Vec3::new(10.0, 4.0, 0.0));
        let view = cam.view_matrix();
        let proj = cam.projection_matrix(16.0 / 9.0);

        let cb_noon = pack_sky_cb(&noon, view, proj, 1.0);
        let cb_night = pack_sky_cb(&midnight, view, proj, 1.0);

        assert!(cb_noon.zenith_color[2] > cb_night.zenith_color[2] * 5.0);
        assert!(cb_noon.horizon_color[0] > cb_night.horizon_color[0] * 5.0);
        assert!(cb_noon.sun_dir_and_strength[1] > 0.5);

        // Verify inverse-VP row packing reconstructs camera.forward() at screen center NDC (0, 0).
        let clip = Vec4::new(0.0, 0.0, 0.5, 1.0);
        let w = Vec4::new(
            Vec4::from(cb_noon.inv_vp_row0).dot(clip),
            Vec4::from(cb_noon.inv_vp_row1).dot(clip),
            Vec4::from(cb_noon.inv_vp_row2).dot(clip),
            Vec4::from(cb_noon.inv_vp_row3).dot(clip),
        );
        let ray = (w.truncate() / w.w).normalize();
        assert!(
            ray.dot(cam.forward()) > 0.9999,
            "expected reconstructed center ray {:?} to match forward {:?}",
            ray,
            cam.forward()
        );
    }

    #[test]
    fn sky_pass_hlsl_compiles_cleanly() {
        let vs_bc = compile_hlsl(SKY_PASS_HLSL, "VSMain", "vs_5_0")
            .expect("SkyPass VSMain HLSL must compile");
        let ps_bc = compile_hlsl(SKY_PASS_HLSL, "PSMain", "ps_5_0")
            .expect("SkyPass PSMain HLSL must compile");
        assert!(!vs_bc.is_empty());
        assert!(!ps_bc.is_empty());
    }
}
