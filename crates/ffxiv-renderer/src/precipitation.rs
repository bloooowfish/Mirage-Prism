use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11VertexShader,
};

use super::d3d_helpers::{create_dynamic_cb, update_dynamic_buffer};
use super::shaders::compile_hlsl;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::Camera;

const MAX_RAIN_INSTANCES: u32 = 4200;
const MIN_RAIN_INSTANCES: u32 = 1400;
const MAX_SNOW_INSTANCES: u32 = 3600;
const MIN_SNOW_INSTANCES: u32 = 1400;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(super) struct PrecipitationCb {
    pub(super) vp_row0: [f32; 4],
    pub(super) vp_row1: [f32; 4],
    pub(super) vp_row2: [f32; 4],
    pub(super) vp_row3: [f32; 4],
    pub(super) camera_pos_time: [f32; 4],
    pub(super) camera_right_mode: [f32; 4],
    pub(super) camera_up_density: [f32; 4],
    pub(super) wind_and_speed: [f32; 4],
    pub(super) color_and_alpha: [f32; 4],
    pub(super) box_and_sway: [f32; 4],
}

pub(super) struct PrecipitationDrawParams<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) hdr_rtv: &'a ID3D11RenderTargetView,
    pub(super) depth_dsv: &'a ID3D11DepthStencilView,
    pub(super) ds_depth_read_only: &'a ID3D11DepthStencilState,
    pub(super) bs_alpha_hdr: &'a ID3D11BlendState,
    pub(super) rs_cull_none: &'a ID3D11RasterizerState,
    pub(super) camera: &'a Camera,
    pub(super) eval_env: &'a EvaluatedEnv,
    pub(super) vp_mat: Mat4,
    pub(super) elapsed_sec: f32,
    pub(super) hdr_scale: f32,
    pub(super) is_indoor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PrecipKind {
    Rain,
    Snow,
}

pub(super) struct PrecipitationPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
}

impl PrecipitationPass {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(PRECIPITATION_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(PRECIPITATION_HLSL, "PSMain", "ps_5_0")?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: The D3D11 device reads compiled DXBC bytecode slices and writes owned COM shaders.
        unsafe {
            device
                .CreateVertexShader(&vs_bc, None, Some(&mut vs))
                .context("CreateVertexShader failed for PrecipitationPass")?;
            device
                .CreatePixelShader(&ps_bc, None, Some(&mut ps))
                .context("CreatePixelShader failed for PrecipitationPass")?;
        }
        let vs =
            vs.ok_or_else(|| anyhow!("CreateVertexShader returned null for PrecipitationPass"))?;
        let ps =
            ps.ok_or_else(|| anyhow!("CreatePixelShader returned null for PrecipitationPass"))?;
        let cb = create_dynamic_cb(device, std::mem::size_of::<PrecipitationCb>() as u32)?;
        Ok(Self { vs, ps, cb })
    }

    pub(super) fn draw(&self, params: &PrecipitationDrawParams<'_>) -> Result<usize> {
        if params.is_indoor {
            return Ok(0);
        }
        let has_rain = params.eval_env.rain_density > 1e-3;
        let has_snow = params.eval_env.snow_density > 1e-3;
        if !has_rain && !has_snow {
            return Ok(0);
        }

        let ctx = params.ctx;
        let rtvs = [Some(params.hdr_rtv.clone())];
        let cbs = [Some(self.cb.clone())];
        // SAFETY: HDR color target and frame DSV share swapchain dimensions; depth testing is
        // read-only and all vertices/instances are generated in the vertex shader from IDs.
        unsafe {
            ctx.OMSetRenderTargets(Some(&rtvs), Some(params.depth_dsv));
            ctx.OMSetDepthStencilState(params.ds_depth_read_only, 0);
            ctx.OMSetBlendState(params.bs_alpha_hdr, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.RSSetState(params.rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&cbs));
            ctx.PSSetConstantBuffers(0, Some(&cbs));
        }

        let mut draw_count = 0usize;
        if has_rain {
            let density = params.eval_env.rain_density.clamp(0.0, 1.0);
            let cb_data = pack_precipitation_cb(
                params.camera,
                params.eval_env,
                params.vp_mat,
                params.elapsed_sec,
                params.hdr_scale,
                PrecipKind::Rain,
            );
            update_dynamic_buffer(ctx, &self.cb, bytemuck::bytes_of(&cb_data))?;
            let instances = (MIN_RAIN_INSTANCES as f32
                + density * (MAX_RAIN_INSTANCES - MIN_RAIN_INSTANCES) as f32)
                .round() as u32;
            // SAFETY: Pipeline states, shaders, and constant buffer are bound cleanly on ctx.
            unsafe {
                ctx.DrawInstanced(6, instances.max(1), 0, 0);
            }
            draw_count += 1;
        }
        if has_snow {
            let density = params.eval_env.snow_density.clamp(0.0, 1.0);
            let cb_data = pack_precipitation_cb(
                params.camera,
                params.eval_env,
                params.vp_mat,
                params.elapsed_sec,
                params.hdr_scale,
                PrecipKind::Snow,
            );
            update_dynamic_buffer(ctx, &self.cb, bytemuck::bytes_of(&cb_data))?;
            let instances = (MIN_SNOW_INSTANCES as f32
                + density * (MAX_SNOW_INSTANCES - MIN_SNOW_INSTANCES) as f32)
                .round() as u32;
            // SAFETY: Pipeline states, shaders, and constant buffer are bound cleanly on ctx.
            unsafe {
                ctx.DrawInstanced(6, instances.max(1), 0, 0);
            }
            draw_count += 1;
        }
        Ok(draw_count)
    }
}

fn sanitize_pos_rgb(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if rgb.iter().all(|v| v.is_finite()) {
        [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]
    } else {
        fallback
    }
}

fn compute_precip_encoded_rgb(
    base_rgb: [f32; 3],
    eval_env: &EvaluatedEnv,
    hdr_scale: f32,
) -> [f32; 3] {
    let sky_l0 = sanitize_pos_rgb(
        [
            eval_env.sky_sh_r[3],
            eval_env.sky_sh_g[3],
            eval_env.sky_sh_b[3],
        ],
        [0.12; 3],
    );
    let sun_luma = 0.2126 * eval_env.dir_light_color_sq[0]
        + 0.7152 * eval_env.dir_light_color_sq[1]
        + 0.0722 * eval_env.dir_light_color_sq[2];
    let light_gain =
        (0.28 + 0.55 * sun_luma.min(1.6) + 0.45 * sky_l0[1].min(1.2)).clamp(0.24, 1.35);
    let scale = hdr_scale.clamp(0.1, 2.0);
    [
        (base_rgb[0] * light_gain).clamp(0.02, 2.5).sqrt() * scale,
        (base_rgb[1] * light_gain).clamp(0.02, 2.5).sqrt() * scale,
        (base_rgb[2] * light_gain).clamp(0.02, 2.5).sqrt() * scale,
    ]
}

pub(super) fn pack_precipitation_cb(
    camera: &Camera,
    eval_env: &EvaluatedEnv,
    vp_mat: Mat4,
    elapsed_sec: f32,
    hdr_scale: f32,
    kind: PrecipKind,
) -> PrecipitationCb {
    let vp_t = vp_mat.transpose();
    let cam_right = camera.right();
    let cam_up = cam_right.cross(camera.forward()).normalize_or(Vec3::Y);
    let wind_dir = if eval_env.wind_dir_world.is_finite() {
        Vec3::new(eval_env.wind_dir_world.x, 0.0, eval_env.wind_dir_world.z).normalize_or(Vec3::X)
    } else {
        Vec3::X
    };
    let wind_str = if eval_env.wind_strength.is_finite() {
        eval_env.wind_strength.clamp(0.0, 3.0)
    } else {
        0.35
    };

    let (
        mode,
        density,
        base_rgb,
        fall_speed,
        wind_scale,
        sway_amp,
        sway_freq,
        box_xz,
        box_y,
        p_size,
        alpha,
    ) = match kind {
        PrecipKind::Rain => {
            let d = eval_env.rain_density.clamp(0.0, 1.0);
            (
                0.0,
                d,
                sanitize_pos_rgb(eval_env.rain_color, [0.78, 0.84, 0.92]),
                19.5,
                1.2 + wind_str * 1.8,
                0.0,
                0.0,
                36.0,
                22.0,
                0.011,
                0.26 + 0.24 * d,
            )
        }
        PrecipKind::Snow => {
            let d = eval_env.snow_density.clamp(0.0, 1.0);
            (
                1.0,
                d,
                sanitize_pos_rgb(eval_env.snow_color, [0.95, 0.97, 1.0]),
                2.15,
                0.55 + wind_str * 1.15,
                eval_env.snow_sway_spread.clamp(0.35, 2.2),
                eval_env.snow_sway_freq.clamp(0.6, 4.0),
                34.0,
                20.0,
                0.048,
                0.56 + 0.28 * d,
            )
        }
    };

    let encoded_rgb = compute_precip_encoded_rgb(base_rgb, eval_env, hdr_scale);
    PrecipitationCb {
        vp_row0: vp_t.x_axis.to_array(),
        vp_row1: vp_t.y_axis.to_array(),
        vp_row2: vp_t.z_axis.to_array(),
        vp_row3: vp_t.w_axis.to_array(),
        camera_pos_time: [camera.pos.x, camera.pos.y, camera.pos.z, elapsed_sec],
        camera_right_mode: [cam_right.x, cam_right.y, cam_right.z, mode],
        camera_up_density: [cam_up.x, cam_up.y, cam_up.z, density],
        wind_and_speed: [
            wind_dir.x * wind_scale,
            fall_speed,
            wind_dir.z * wind_scale,
            sway_amp,
        ],
        color_and_alpha: [encoded_rgb[0], encoded_rgb[1], encoded_rgb[2], alpha],
        box_and_sway: [box_xz, box_y, p_size, sway_freq],
    }
}

const PRECIPITATION_HLSL: &str = r#"
cbuffer PrecipitationCb : register(b0) {
    float4 g_VpRow0;
    float4 g_VpRow1;
    float4 g_VpRow2;
    float4 g_VpRow3;
    float4 g_CameraPosTime;     // xyz = camera pos, w = elapsed seconds
    float4 g_CameraRightMode;   // xyz = camera right, w = 0 rain / 1 snow
    float4 g_CameraUpDensity;   // xyz = camera up, w = density 0..1
    float4 g_WindAndSpeed;      // xz = wind velocity, y = fall speed, w = snow sway amp
    float4 g_ColorAndAlpha;     // rgb = encoded HDR tint, w = base alpha
    float4 g_BoxAndSway;        // x = box_xz, y = box_y, z = particle size, w = sway freq
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
    float fade : TEXCOORD1;
};

float hash11(uint n) {
    n = (n ^ 61u) ^ (n >> 16u);
    n *= 9u;
    n = n ^ (n >> 4u);
    n *= 0x27d4eb2du;
    n = n ^ (n >> 15u);
    return (float)(n & 0x00FFFFFFu) / 16777216.0;
}

VSOut VSMain(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
    VSOut o;
    float rx = hash11(iid * 4u + 0u);
    float ry = hash11(iid * 4u + 1u);
    float rz = hash11(iid * 4u + 2u);
    float rv = hash11(iid * 4u + 3u);

    float3 camPos = g_CameraPosTime.xyz;
    float time = g_CameraPosTime.w;
    float isSnow = g_CameraRightMode.w;
    float3 boxExt = float3(g_BoxAndSway.x, g_BoxAndSway.y, g_BoxAndSway.x);

    float fallSpeed = g_WindAndSpeed.y * (0.78 + 0.44 * rv);
    float3 drift = float3(g_WindAndSpeed.x, -fallSpeed, g_WindAndSpeed.z) * time;
    float3 rel = frac(float3(rx, ry, rz) + (drift - camPos) / boxExt) - 0.5;
    float3 worldCenter = camPos + rel * boxExt;

    if (isSnow > 0.5) {
        float phase = rv * 6.2831853 + time * g_BoxAndSway.w;
        float sway = g_WindAndSpeed.w * 0.65;
        worldCenter.x += sin(phase) * sway;
        worldCenter.z += cos(phase * 0.83 + rx * 6.2831853) * sway;
    }

    static const float2 CORNERS[6] = {
        float2(-1.0, -1.0),
        float2( 1.0, -1.0),
        float2(-1.0,  1.0),
        float2(-1.0,  1.0),
        float2( 1.0, -1.0),
        float2( 1.0,  1.0)
    };
    float2 corner = CORNERS[vid % 6u];

    float3 viewVec = worldCenter - camPos;
    float dist = length(viewVec);
    float3 viewDir = (dist > 1e-4) ? (viewVec / dist) : float3(0.0, 0.0, -1.0);

    float3 rightAxis;
    float3 upAxis;
    float halfW;
    float halfH;

    if (isSnow < 0.5) {
        float3 vel = normalize(float3(g_WindAndSpeed.x, -fallSpeed, g_WindAndSpeed.z));
        float3 sideRaw = cross(viewDir, vel);
        float sideLen = length(sideRaw);
        rightAxis = (sideLen > 1e-3) ? (sideRaw / sideLen) : normalize(g_CameraRightMode.xyz);
        upAxis = -vel;
        halfW = g_BoxAndSway.z * (0.75 + 0.50 * rv);
        halfH = (0.30 + 0.28 * rv);
    } else {
        rightAxis = normalize(g_CameraRightMode.xyz);
        upAxis = normalize(g_CameraUpDensity.xyz);
        float r = g_BoxAndSway.z * (0.55 + 0.75 * rv);
        halfW = r;
        halfH = r;
    }

    float3 worldPos = worldCenter + rightAxis * (corner.x * halfW) + upAxis * (corner.y * halfH);
    float edgeXZ = 1.0 - smoothstep(0.32, 0.49, max(abs(rel.x), abs(rel.z)));
    float edgeY = 1.0 - smoothstep(0.34, 0.49, abs(rel.y));
    float nearFade = smoothstep(1.6, 3.6, dist);
    float groundFade = smoothstep(-2.0, 0.15, worldCenter.y);

    float4 wp = float4(worldPos, 1.0);
    o.pos = float4(
        dot(g_VpRow0, wp),
        dot(g_VpRow1, wp),
        dot(g_VpRow2, wp),
        dot(g_VpRow3, wp)
    );
    o.uv = corner;
    o.fade = edgeXZ * edgeY * nearFade * groundFade;
    return o;
}

float4 PSMain(VSOut i) : SV_Target {
    float alpha;
    if (g_CameraRightMode.w < 0.5) {
        float xCore = exp(-i.uv.x * i.uv.x * 5.5);
        float yTaper = saturate(1.0 - i.uv.y * i.uv.y);
        alpha = xCore * yTaper;
    } else {
        float d = length(i.uv);
        alpha = smoothstep(1.0, 0.18, d);
        alpha *= alpha * 0.85 + 0.15;
    }
    float outAlpha = saturate(alpha * i.fade * g_ColorAndAlpha.a);
    if (outAlpha < 0.004) {
        discard;
    }
    return float4(g_ColorAndAlpha.rgb, outAlpha);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precipitation_hlsl_compiles_cleanly() {
        let vs_bc = compile_hlsl(PRECIPITATION_HLSL, "VSMain", "vs_5_0")
            .expect("PrecipitationPass VSMain HLSL must compile");
        let ps_bc = compile_hlsl(PRECIPITATION_HLSL, "PSMain", "ps_5_0")
            .expect("PrecipitationPass PSMain HLSL must compile");
        assert!(!vs_bc.is_empty());
        assert!(!ps_bc.is_empty());
    }

    #[test]
    fn precipitation_cb_packs_rain_and_snow_cleanly() {
        assert_eq!(std::mem::size_of::<PrecipitationCb>(), 160);
        assert_eq!(std::mem::size_of::<PrecipitationCb>() % 16, 0);

        use crate::assets::env::{ZoneEnvironment, ZoneWeatherPreset};
        let mut env = ZoneEnvironment {
            is_indoor_housing: false,
            active: ZoneWeatherPreset {
                weather_id: 7,
                ..ZoneWeatherPreset::default()
            },
            ..ZoneEnvironment::default()
        };
        let rain_eval = env.evaluate(12.0);
        assert!(rain_eval.rain_density > 0.5);
        assert!(rain_eval.snow_density < 1e-4);

        let cam = Camera::default();
        let vp = cam.projection_matrix(16.0 / 9.0) * cam.view_matrix();
        let cb_rain = pack_precipitation_cb(&cam, &rain_eval, vp, 1.5, 1.0, PrecipKind::Rain);
        assert_eq!(cb_rain.camera_right_mode[3], 0.0);
        assert!(cb_rain.camera_up_density[3] > 0.5);
        assert!(cb_rain.color_and_alpha[3] > 0.25);

        env.active.weather_id = 15;
        let snow_eval = env.evaluate(12.0);
        assert!(snow_eval.snow_density > 0.5);
        assert!(snow_eval.rain_density < 1e-4);
        let cb_snow = pack_precipitation_cb(&cam, &snow_eval, vp, 1.5, 1.0, PrecipKind::Snow);
        assert_eq!(cb_snow.camera_right_mode[3], 1.0);
        assert!(cb_snow.camera_up_density[3] > 0.5);

        env.is_indoor_housing = true;
        let indoor_eval = env.evaluate(12.0);
        assert_eq!(indoor_eval.rain_density, 0.0);
        assert_eq!(indoor_eval.snow_density, 0.0);
    }
}
