use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_UAV_DIMENSION_TEXTURE2D, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11ComputeShader, ID3D11Device,
    ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16_FLOAT,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
    DXGI_FORMAT_R24G8_TYPELESS, DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;
use crate::assets::shcd::ShcdProgram;
use crate::renderer::GtaoQuality;
use crate::renderer::camera::Camera;
use crate::renderer::gpu_cache::create_2d_srv;
use crate::renderer::shaders::compile_hlsl;

const HILBERT_WIDTH: u32 = 64;

#[cfg(any(test, feature = "test-hooks"))]
#[path = "ao_probe.rs"]
mod ao_probe;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScreenParam {
    backbuffer_size: [f32; 2],
    inv_backbuffer_size: [f32; 2],
    viewport_size: [f32; 2],
    inv_viewport_size: [f32; 2],
    dyn_res_scale: [f32; 2],
    dyn_res_change_scale: [f32; 2],
}

pub struct GtaoTargets {
    pub width: u32,
    pub height: u32,
    prefilter_srv: ID3D11ShaderResourceView,
    prefilter_uavs: [ID3D11UnorderedAccessView; 5],
    ao_a_srv: ID3D11ShaderResourceView,
    ao_a_uav: ID3D11UnorderedAccessView,
    ao_b_srv: ID3D11ShaderResourceView,
    ao_b_uav: ID3D11UnorderedAccessView,
    edges_srv: ID3D11ShaderResourceView,
    edges_uav: ID3D11UnorderedAccessView,
    occ_srv: [ID3D11ShaderResourceView; 2],
    occ_uav: [ID3D11UnorderedAccessView; 2],
    velocity_srv: ID3D11ShaderResourceView,
    velocity_uav: ID3D11UnorderedAccessView,
    prev_depth_tex: ID3D11Texture2D,
    prev_depth_srv: ID3D11ShaderResourceView,
}

#[derive(Clone, Copy)]
enum PreviousDepth {
    FrameEnd,
    BeforeWater,
}

struct AoFrame {
    index: u32,
    depth: PreviousDepth,
}

/// Native FFXIV 7.58 Intel XeGTAO High/Medium + `ScreenSpaceVelocity` + `GtaoTAA` pipeline.
pub struct GtaoPass {
    cs_velocity: ID3D11ComputeShader,
    cs_prefilter: ID3D11ComputeShader,
    cs_main_high: ID3D11ComputeShader,
    cs_main_med: ID3D11ComputeShader,
    cs_denoise: ID3D11ComputeShader,
    cs_denoise_last: ID3D11ComputeShader,
    cs_taa: ID3D11ComputeShader,
    cs_pack: ID3D11ComputeShader,
    hilbert_srv: ID3D11ShaderResourceView,
    cb_const: ID3D11Buffer,
    cb_taa: ID3D11Buffer,
    cb_screen: ID3D11Buffer,
    cb_vel_param: ID3D11Buffer,
    screen_cb_dirty: bool,
    last_taa_params: Option<[[f32; 4]; 2]>,
    previous_frame: Option<AoFrame>,
    curr_idx: usize,
    #[cfg(any(test, feature = "test-hooks"))]
    bound_temporal_depth: Option<ID3D11ShaderResourceView>,
    targets: GtaoTargets,
}

impl GtaoPass {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let cs_velocity = load_cs(
            device,
            assets,
            "shader/sm5/compute/ScreenSpaceVelocity.shcd",
        )?;
        let cs_prefilter = load_cs(device, assets, "shader/sm5/compute/GtaoPrefilterDepth.shcd")?;
        let cs_main_high = load_cs(device, assets, "shader/sm5/compute/GtaoMainPass_High.shcd")?;
        let cs_main_med = load_cs(device, assets, "shader/sm5/compute/GtaoMainPass.shcd")?;
        let cs_denoise = load_cs(device, assets, "shader/sm5/compute/GtaoDenoise.shcd")?;
        let cs_denoise_last = load_cs(
            device,
            assets,
            "shader/sm5/compute/GtaoDenoiseLastPass.shcd",
        )?;
        let cs_taa = load_cs(device, assets, "shader/sm5/compute/GtaoTAA.shcd")?;

        let pack_bc = compile_hlsl(GTAO_PACK_CS_HLSL, "CSMain", "cs_5_0")?;
        let mut cs_pack = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device
                .CreateComputeShader(&pack_bc, None, Some(&mut cs_pack))
                .context("CreateComputeShader failed for GTAO_PACK_CS_HLSL")?;
        }
        let cs_pack =
            cs_pack.ok_or_else(|| anyhow!("CreateComputeShader returned null for pack"))?;

        let hilbert_srv = create_hilbert_lut_srv(device)?;
        let cb_const = create_dyn_cb(device, 96)?;
        let cb_taa = create_dyn_cb(device, 32)?;
        let cb_screen = create_dyn_cb(device, 48)?;
        let vel_init = [1.0f32, 1.0, 0.0, 0.0];
        let vel_desc = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let vel_sub = D3D11_SUBRESOURCE_DATA {
            pSysMem: vel_init.as_ptr().cast(),
            ..Default::default()
        };
        let mut cb_vel_param = None;
        // SAFETY: The immutable CB descriptor and 16-byte stack payload stay live through buffer creation.
        unsafe {
            device.CreateBuffer(&vel_desc, Some(&vel_sub), Some(&mut cb_vel_param))?;
        }
        let cb_vel_param = cb_vel_param.ok_or_else(|| anyhow!("CreateBuffer cb_vel_param"))?;

        let targets = GtaoTargets::new(device, width, height)?;
        Ok(Self {
            cs_velocity,
            cs_prefilter,
            cs_main_high,
            cs_main_med,
            cs_denoise,
            cs_denoise_last,
            cs_taa,
            cs_pack,
            hilbert_srv,
            cb_const,
            cb_taa,
            cb_screen,
            cb_vel_param,
            screen_cb_dirty: true,
            last_taa_params: None,
            previous_frame: None,
            curr_idx: 0,
            #[cfg(any(test, feature = "test-hooks"))]
            bound_temporal_depth: None,
            targets,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        if self.targets.width == width && self.targets.height == height {
            return Ok(());
        }
        self.reset_history();
        self.targets = GtaoTargets::new(device, width, height)?;
        self.screen_cb_dirty = true;
        self.curr_idx = 0;
        Ok(())
    }

    pub fn reset_history(&mut self) {
        self.previous_frame = None;
    }

    pub fn ao_srv(&self) -> &ID3D11ShaderResourceView {
        &self.targets.occ_srv[self.curr_idx]
    }

    pub fn velocity_srv(&self) -> &ID3D11ShaderResourceView {
        &self.targets.velocity_srv
    }

    pub fn dispatch_velocity(
        &mut self,
        ctx: &ID3D11DeviceContext,
        cb_camera: &ID3D11Buffer,
        depth_copy_srv: &ID3D11ShaderResourceView,
        gbuf3_vel_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        if self.screen_cb_dirty {
            let w = self.targets.width as f32;
            let h = self.targets.height as f32;
            let screen = ScreenParam {
                backbuffer_size: [w, h],
                inv_backbuffer_size: [1.0 / w, 1.0 / h],
                viewport_size: [w, h],
                inv_viewport_size: [1.0 / w, 1.0 / h],
                dyn_res_scale: [1.0, 1.0],
                dyn_res_change_scale: [1.0, 1.0],
            };
            write_dyn_cb(ctx, &self.cb_screen, bytemuck::bytes_of(&screen))?;
            self.screen_cb_dirty = false;
        }

        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
        unsafe {
            ctx.CSSetShader(&self.cs_velocity, None);
            ctx.CSSetConstantBuffers(
                0,
                Some(&[
                    Some(cb_camera.clone()),
                    Some(self.cb_screen.clone()),
                    Some(self.cb_vel_param.clone()),
                ]),
            );
            ctx.CSSetShaderResources(
                0,
                Some(&[Some(depth_copy_srv.clone()), Some(gbuf3_vel_srv.clone())]),
            );
            let vel_uav = [Some(self.targets.velocity_uav.clone())];
            ctx.CSSetUnorderedAccessViews(0, 1, Some(vel_uav.as_ptr()), None);
            ctx.Dispatch(
                self.targets.width.div_ceil(8),
                self.targets.height.div_ceil(8),
                1,
            );

            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn upload_frame_constants(
        &mut self,
        ctx: &ID3D11DeviceContext,
        camera: &Camera,
        frame_index: u32,
        enable_taa: bool,
        quality: GtaoQuality,
    ) -> Result<()> {
        let c_data = gtao_frame_constants(
            self.targets.width,
            self.targets.height,
            camera,
            frame_index,
            enable_taa,
            quality,
        );
        write_dyn_cb(ctx, &self.cb_const, cast_slice(&c_data))?;

        // Retail `0x14034DA40:348-367` `GtaoTAA` `cConstant1`:
        // `[dx, dy, temporal_enable, 0.0], [0.99, 1.0, 0.75, 6.0]`.
        let taa_params: [[f32; 4]; 2] = [[0.0, 0.0, 1.0, 0.0], [0.99, 1.0, 0.75, 6.0]];
        if self.last_taa_params != Some(taa_params) {
            write_dyn_cb(ctx, &self.cb_taa, cast_slice(&taa_params))?;
            self.last_taa_params = Some(taa_params);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: group GTAO frame inputs and samplers at the pass boundary"
    )]
    pub fn dispatch(
        &mut self,
        ctx: &ID3D11DeviceContext,
        camera: &Camera,
        cb_camera: &ID3D11Buffer,
        depth_copy_tex: &ID3D11Texture2D,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        has_water: bool,
        normal_srv: &ID3D11ShaderResourceView,
        gbuf3_vel_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        frame_index: u32,
        enable_taa: bool,
        quality: GtaoQuality,
    ) -> Result<()> {
        // A failed submission cannot be a temporal input, even if retried at the same index.
        let previous_depth = self
            .previous_frame
            .take()
            .filter(|frame| enable_taa && frame.index.wrapping_add(1) == frame_index)
            .map(|frame| frame.depth);
        self.dispatch_velocity(ctx, cb_camera, depth_copy_srv, gbuf3_vel_srv)?;

        let prev_idx = self.curr_idx;
        let next_idx = 1 - self.curr_idx;

        self.upload_frame_constants(ctx, camera, frame_index, enable_taa, quality)?;

        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        let prefilter_uav_opts: [Option<ID3D11UnorderedAccessView>; 5] = [
            Some(self.targets.prefilter_uavs[0].clone()),
            Some(self.targets.prefilter_uavs[1].clone()),
            Some(self.targets.prefilter_uavs[2].clone()),
            Some(self.targets.prefilter_uavs[3].clone()),
            Some(self.targets.prefilter_uavs[4].clone()),
        ];

        // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
        unsafe {
            // 1. Prefilter depth into 5-mip R16_FLOAT hierarchy
            ctx.CSSetShader(&self.cs_prefilter, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb_const.clone())]));
            ctx.CSSetShaderResources(0, Some(&[Some(depth_copy_srv.clone())]));
            ctx.CSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.CSSetUnorderedAccessViews(0, 5, Some(prefilter_uav_opts.as_ptr()), None);
            ctx.Dispatch(
                self.targets.width.div_ceil(16),
                self.targets.height.div_ceil(16),
                1,
            );

            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            // 2. Main XeGTAO pass (High or Medium) -> writes AO (u5) + Edge flags (u6)
            let cs_main = match quality {
                GtaoQuality::Medium => &self.cs_main_med,
                GtaoQuality::High | GtaoQuality::Off => &self.cs_main_high,
            };
            ctx.CSSetShader(cs_main, None);
            ctx.CSSetConstantBuffers(
                0,
                Some(&[Some(cb_camera.clone()), Some(self.cb_const.clone())]),
            );
            ctx.CSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.prefilter_srv.clone()),
                    Some(self.hilbert_srv.clone()),
                    Some(normal_srv.clone()),
                ]),
            );
            ctx.CSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(point_clamp.clone())]),
            );
            let main_uavs = [
                Some(self.targets.ao_a_uav.clone()),
                Some(self.targets.edges_uav.clone()),
            ];
            ctx.CSSetUnorderedAccessViews(5, 2, Some(main_uavs.as_ptr()), None);
            ctx.Dispatch(
                self.targets.width.div_ceil(8),
                self.targets.height.div_ceil(8),
                1,
            );

            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            // 3 & 4. Two-pass edge-aware bilateral denoise: ao_a -> ao_b -> ao_a
            self.dispatch_denoise_passes(ctx, point_clamp);

            // 5. Temporal accumulation (native GtaoTAA.shcd -> u7) or cold-start RGBA8 pack
            if let Some(previous_depth) = previous_depth {
                let prev_depth_bind = match previous_depth {
                    PreviousDepth::BeforeWater => &self.targets.prev_depth_srv,
                    PreviousDepth::FrameEnd => depth_prev_srv,
                };
                ctx.CSSetShader(&self.cs_taa, None);
                ctx.CSSetConstantBuffers(
                    0,
                    Some(&[Some(self.cb_const.clone()), Some(self.cb_taa.clone())]),
                );
                ctx.CSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.targets.velocity_srv.clone()),
                        Some(self.targets.ao_a_srv.clone()),
                        Some(self.targets.occ_srv[prev_idx].clone()),
                        Some(depth_copy_srv.clone()),
                        Some(prev_depth_bind.clone()),
                    ]),
                );
                #[cfg(any(test, feature = "test-hooks"))]
                ctx.CSGetShaderResources(
                    4,
                    Some(std::slice::from_mut(&mut self.bound_temporal_depth)),
                );
                ctx.CSSetSamplers(
                    0,
                    Some(&[
                        Some(point_clamp.clone()),
                        Some(linear_clamp.clone()),
                        Some(point_clamp.clone()),
                        Some(point_clamp.clone()),
                    ]),
                );
                let taa_uav = [Some(self.targets.occ_uav[next_idx].clone())];
                ctx.CSSetUnorderedAccessViews(7, 1, Some(taa_uav.as_ptr()), None);
                ctx.Dispatch(
                    self.targets.width.div_ceil(8),
                    self.targets.height.div_ceil(8),
                    1,
                );
            } else {
                ctx.CSSetShader(&self.cs_pack, None);
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    self.bound_temporal_depth = None;
                }
                ctx.CSSetShaderResources(0, Some(&[Some(self.targets.ao_a_srv.clone())]));
                let pack_uavs = [Some(self.targets.occ_uav[next_idx].clone())];
                ctx.CSSetUnorderedAccessViews(0, 1, Some(pack_uavs.as_ptr()), None);
                ctx.Dispatch(
                    self.targets.width.div_ceil(8),
                    self.targets.height.div_ceil(8),
                    1,
                );
            }

            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            // Only snapshot pre-water depth locally when water will overwrite `depth_copy_tex` later;
            // dry frames share the frame-end `depth_prev_tex` copy bit-for-bit.
            if has_water {
                ctx.CopyResource(&self.targets.prev_depth_tex, depth_copy_tex);
            }
        }
        self.curr_idx = next_idx;
        self.previous_frame = Some(AoFrame {
            index: frame_index,
            depth: if has_water {
                PreviousDepth::BeforeWater
            } else {
                PreviousDepth::FrameEnd
            },
        });
        Ok(())
    }

    fn dispatch_denoise_passes(&self, ctx: &ID3D11DeviceContext, point_clamp: &ID3D11SamplerState) {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        let gx = self.targets.width.div_ceil(16);
        let gy = self.targets.height.div_ceil(8);
        // SAFETY: All compute views and samplers belong to this device and stay live through dispatch.
        unsafe {
            ctx.CSSetShader(&self.cs_denoise, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb_const.clone())]));
            ctx.CSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.ao_a_srv.clone()),
                    Some(self.targets.edges_srv.clone()),
                ]),
            );
            ctx.CSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            let denoise1_uavs = [Some(self.targets.ao_b_uav.clone())];
            ctx.CSSetUnorderedAccessViews(5, 1, Some(denoise1_uavs.as_ptr()), None);
            ctx.Dispatch(gx, gy, 1);
            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            ctx.CSSetShader(&self.cs_denoise_last, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb_const.clone())]));
            ctx.CSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.ao_b_srv.clone()),
                    Some(self.targets.edges_srv.clone()),
                ]),
            );
            ctx.CSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            let denoise2_uavs = [Some(self.targets.ao_a_uav.clone())];
            ctx.CSSetUnorderedAccessViews(5, 1, Some(denoise2_uavs.as_ptr()), None);
            ctx.Dispatch(gx, gy, 1);
            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
        }
    }
}

pub(crate) fn gtao_frame_constants(
    width: u32,
    height: u32,
    camera: &Camera,
    frame_index: u32,
    enable_taa: bool,
    quality: GtaoQuality,
) -> [[f32; 4]; 6] {
    let w = width as f32;
    let h = height as f32;
    let aspect = w / h;
    let tan_y = (camera.fov_y_rad * 0.5).tan();
    let tan_x = tan_y * aspect;
    let near = camera.near;
    let far = camera.far;
    let span = (far - near).max(0.01);

    let noise_idx = if enable_taa {
        (frame_index % 64) as f32
    } else {
        0.0
    };
    let radius_multiplier = match quality {
        GtaoQuality::Medium => 1.5,
        GtaoQuality::High | GtaoQuality::Off => 3.0,
    };
    [
        // EffectRadius, RadiusMultiplier, EffectFalloffRange, DenoiseBlurBeta
        [1.0, radius_multiplier, 0.43, 5.0],
        // DepthLinearizeMul, DepthLinearizeAdd (finite rev-Z RH), SampleDistributionPower, ThinOccluderComp
        [-(near * far) / span, -near / span, 3.04, 1.5],
        // ViewportSize, ViewportPixelSize
        [w, h, 1.0 / w, 1.0 / h],
        // NDCToViewMul.xy, NDCToViewAdd.xy
        [2.0 * tan_x, -2.0 * tan_y, -tan_x, tan_y],
        // NoiseIndex, FinalValuePower, NDCToViewMul_x_PixelSize, pad
        [noise_idx, 2.48, (2.0 * tan_x) / w, (-2.0 * tan_y) / h],
        // Retail `0x14034E7C0:45-47`: class-1/7 ThinOccluderComp `[6.0, 30.0]` + GtaoTAA UV scale `[1.0, 1.0]`
        [6.0, 30.0, 1.0, 1.0],
    ]
}

impl GtaoTargets {
    fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let pre_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 5,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut pre_tex = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&pre_desc, None, Some(&mut pre_tex))?;
        }
        let pre_tex = pre_tex.ok_or_else(|| anyhow!("CreateTexture2D prefilter_depth failed"))?;

        let mut pre_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        pre_srv_desc.Anonymous.Texture2D.MipLevels = 5;
        let mut prefilter_srv = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateShaderResourceView(
                &pre_tex,
                Some(&pre_srv_desc),
                Some(&mut prefilter_srv),
            )?;
        }
        let prefilter_srv = prefilter_srv.unwrap();

        let mut uavs: Vec<ID3D11UnorderedAccessView> = Vec::with_capacity(5);
        for mip in 0..5u32 {
            let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R16_FLOAT,
                ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            uav_desc.Anonymous.Texture2D.MipSlice = mip;
            let mut uav = None;
            // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
            unsafe {
                device.CreateUnorderedAccessView(&pre_tex, Some(&uav_desc), Some(&mut uav))?;
            }
            uavs.push(uav.unwrap());
        }
        let prefilter_uavs: [ID3D11UnorderedAccessView; 5] = uavs
            .try_into()
            .map_err(|_| anyhow!("Failed collecting 5 prefilter UAVs"))?;

        let (ao_a_srv, ao_a_uav) = create_rw_2d(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        let (ao_b_srv, ao_b_uav) = create_rw_2d(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        let (edges_srv, edges_uav) = create_rw_2d(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        let (occ0_srv, occ0_uav) = create_rw_2d(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (occ1_srv, occ1_uav) = create_rw_2d(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let (velocity_srv, velocity_uav) =
            create_rw_2d(device, width, height, DXGI_FORMAT_R16G16_FLOAT)?;

        let prev_depth_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R24G8_TYPELESS,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut prev_depth_tex = None;
        let mut prev_depth_srv = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&prev_depth_desc, None, Some(&mut prev_depth_tex))?;
            let pd = prev_depth_tex.unwrap();
            let mut pd_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            pd_srv_desc.Anonymous.Texture2D.MipLevels = 1;
            device.CreateShaderResourceView(&pd, Some(&pd_srv_desc), Some(&mut prev_depth_srv))?;
            prev_depth_tex = Some(pd);
        }

        Ok(Self {
            width,
            height,
            prefilter_srv,
            prefilter_uavs,
            ao_a_srv,
            ao_a_uav,
            ao_b_srv,
            ao_b_uav,
            edges_srv,
            edges_uav,
            occ_srv: [occ0_srv, occ1_srv],
            occ_uav: [occ0_uav, occ1_uav],
            velocity_srv,
            velocity_uav,
            prev_depth_tex: prev_depth_tex.unwrap(),
            prev_depth_srv: prev_depth_srv.unwrap(),
        })
    }
}

fn load_cs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ComputeShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading compute ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut cs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateComputeShader(&prog.bytecode, None, Some(&mut cs))
            .with_context(|| format!("CreateComputeShader failed for {path}"))?;
    }
    cs.ok_or_else(|| anyhow!("CreateComputeShader returned null for {path}"))
}

fn create_dyn_cb(device: &ID3D11Device, byte_width: u32) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf = None;
    // SAFETY: The descriptor and output slot are valid for buffer creation; no initial CPU data is requested.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (gtao CB) returned null"))
}

fn write_dyn_cb(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, data: &[u8]) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The caller packs at most the destination constant buffer size; the successful write mapping is separate from data and is unmapped after copying.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

fn create_rw_2d(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<(ID3D11ShaderResourceView, ID3D11UnorderedAccessView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut srv = None;
    let mut uav = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        device.CreateUnorderedAccessView(&tex, None, Some(&mut uav))?;
    }
    Ok((srv.unwrap(), uav.unwrap()))
}

fn hilbert_index(mut x: u32, mut y: u32) -> u16 {
    let mut index = 0u32;
    let mut cur_level = HILBERT_WIDTH / 2;
    while cur_level > 0 {
        let region_x = u32::from((x & cur_level) > 0);
        let region_y = u32::from((y & cur_level) > 0);
        index += cur_level * cur_level * ((3 * region_x) ^ region_y);
        if region_y == 0 {
            if region_x == 1 {
                x = (HILBERT_WIDTH - 1) - x;
                y = (HILBERT_WIDTH - 1) - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        cur_level /= 2;
    }
    index as u16
}

fn create_hilbert_lut_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let mut data = vec![0u16; (HILBERT_WIDTH * HILBERT_WIDTH) as usize];
    for y in 0..HILBERT_WIDTH {
        for x in 0..HILBERT_WIDTH {
            data[(y * HILBERT_WIDTH + x) as usize] = hilbert_index(x, y);
        }
    }
    create_2d_srv(
        device,
        DXGI_FORMAT_R16_UNORM,
        HILBERT_WIDTH,
        HILBERT_WIDTH,
        &[D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: HILBERT_WIDTH * 2,
            SysMemSlicePitch: 0,
        }],
    )
}

const GTAO_PACK_CS_HLSL: &str = r#"
Texture2D<float> tAo : register(t0);
RWTexture2D<unorm float4> uOut : register(u0);

[numthreads(8, 8, 1)]
void CSMain(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    uOut.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;
    float ao = tAo.Load(int3(id.xy, 0));
    uOut[id.xy] = float4(ao, ao, 0.5, 0.0);
}
"#;
