use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11ComputeShader, ID3D11DepthStencilState,
    ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11UnorderedAccessView, ID3D11VertexShader,
};

use crate::assets::{GameAssets, SqPackReaderPool, global_worker_pool};
use crate::renderer::GtaoQuality;
use crate::renderer::camera::Camera;
use crate::renderer::d3d_helpers::{
    create_cs_from_bc, load_shcd_cs_fast, load_shcd_ps_fast, load_shcd_vs_fast,
};
use crate::renderer::shaders::compile_hlsl;

mod constants;
mod targets;

#[cfg(any(test, feature = "test-hooks"))]
#[path = "ao_probe.rs"]
mod ao_probe;

pub(crate) use constants::gtao_frame_constants;
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) use constants::gtao_half_extent;
use constants::{
    COPY_FS_TRIANGLE_VERTS, COPY_PARAM_IDENTITY, GTAO_PACK_CS_HLSL, GTAO_TAA_PARAMS, ScreenParam,
};
pub use targets::GtaoTargets;
use targets::{
    create_depth_write_always_ds, create_dyn_cb, create_hilbert_lut_srv, create_immutable_cb,
    create_immutable_vb, create_pos4_input_layout, write_dyn_cb,
};

#[derive(Clone, Copy)]
enum PreviousDepth {
    FrameEnd,
    BeforeWater,
}

struct AoFrame {
    index: u32,
    depth: PreviousDepth,
}

pub struct GtaoDispatchParams<'a> {
    pub camera: &'a Camera,
    pub cb_camera: &'a ID3D11Buffer,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub has_water: bool,
    pub normal_srv: &'a ID3D11ShaderResourceView,
    pub gbuf3_vel_srv: &'a ID3D11ShaderResourceView,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_mip0_clamp: &'a ID3D11SamplerState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub ds_disabled: &'a ID3D11DepthStencilState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub frame_index: u32,
    pub enable_taa: bool,
    pub quality: GtaoQuality,
}

/// Native FFXIV 7.58 end-to-end Half-Resolution Intel XeGTAO High/Medium +
/// full-resolution `ScreenSpaceVelocity` + half-resolution `GtaoTAA` pipeline.
pub struct GtaoPass {
    vs_copy: ID3D11VertexShader,
    copy_layout: ID3D11InputLayout,
    ps_depth_copy: ID3D11PixelShader,
    ps_downscale_normal: ID3D11PixelShader,
    copy_tri_vb: ID3D11Buffer,
    cb_copy_param: ID3D11Buffer,
    ds_depth_write_always: ID3D11DepthStencilState,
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
    bound_temporal_depth: Option<(ID3D11ShaderResourceView, bool)>,
    targets: GtaoTargets,
}

enum GtaoShaderOut {
    Vs(ID3D11VertexShader, Vec<u8>),
    Ps(ID3D11PixelShader),
    Cs(ID3D11ComputeShader),
}

enum GtaoShaderJob {
    Vs(&'static str),
    Ps(&'static str),
    Cs(&'static str),
    PackCs,
}

impl GtaoPass {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let fast = assets.fast_sqpack();
        let jobs = [
            GtaoShaderJob::Vs("shader/sm5/shcd/CopyVS.shcd"),
            GtaoShaderJob::Ps("shader/sm5/shcd/DepthCopyPS.shcd"),
            GtaoShaderJob::Ps("shader/sm5/posteffect/DownScaleGBufferNormal.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/ScreenSpaceVelocity.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoPrefilterDepth.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoMainPass_High.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoMainPass.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoDenoise.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoDenoiseLastPass.shcd"),
            GtaoShaderJob::Cs("shader/sm5/compute/GtaoTAA.shcd"),
            GtaoShaderJob::PackCs,
        ];
        let tasks: Vec<_> = jobs
            .into_iter()
            .map(|job| {
                let dev = device.clone();
                let fast_ref = fast.clone();
                move |pool: &mut SqPackReaderPool| -> Result<GtaoShaderOut> {
                    match job {
                        GtaoShaderJob::Vs(path) => {
                            let (vs, bc) = load_shcd_vs_fast(&dev, &fast_ref, pool, path)?;
                            Ok(GtaoShaderOut::Vs(vs, bc))
                        }
                        GtaoShaderJob::Ps(path) => {
                            load_shcd_ps_fast(&dev, &fast_ref, pool, path).map(GtaoShaderOut::Ps)
                        }
                        GtaoShaderJob::Cs(path) => {
                            load_shcd_cs_fast(&dev, &fast_ref, pool, path).map(GtaoShaderOut::Cs)
                        }
                        GtaoShaderJob::PackCs => {
                            let bc = compile_hlsl(GTAO_PACK_CS_HLSL, "CSMain", "cs_5_0")?;
                            create_cs_from_bc(&dev, &bc, "GTAO_PACK_CS_HLSL").map(GtaoShaderOut::Cs)
                        }
                    }
                }
            })
            .collect();
        let mut results = global_worker_pool().run_all(tasks).into_iter();
        let (vs_copy, copy_vs_bc) = match results.next().expect("gtao vs slot")? {
            GtaoShaderOut::Vs(vs, bc) => (vs, bc),
            _ => unreachable!(),
        };
        let next_ps =
            |it: &mut std::vec::IntoIter<Result<GtaoShaderOut>>| -> Result<ID3D11PixelShader> {
                match it.next().expect("gtao ps slot")? {
                    GtaoShaderOut::Ps(ps) => Ok(ps),
                    _ => unreachable!(),
                }
            };
        let next_cs =
            |it: &mut std::vec::IntoIter<Result<GtaoShaderOut>>| -> Result<ID3D11ComputeShader> {
                match it.next().expect("gtao cs slot")? {
                    GtaoShaderOut::Cs(cs) => Ok(cs),
                    _ => unreachable!(),
                }
            };
        let ps_depth_copy = next_ps(&mut results)?;
        let ps_downscale_normal = next_ps(&mut results)?;
        let cs_velocity = next_cs(&mut results)?;
        let cs_prefilter = next_cs(&mut results)?;
        let cs_main_high = next_cs(&mut results)?;
        let cs_main_med = next_cs(&mut results)?;
        let cs_denoise = next_cs(&mut results)?;
        let cs_denoise_last = next_cs(&mut results)?;
        let cs_taa = next_cs(&mut results)?;
        let cs_pack = next_cs(&mut results)?;

        let copy_layout =
            create_pos4_input_layout(device, &copy_vs_bc, "shader/sm5/shcd/CopyVS.shcd")?;
        let copy_tri_vb = create_immutable_vb(device, cast_slice(&COPY_FS_TRIANGLE_VERTS))?;
        let cb_copy_param = create_immutable_cb(device, cast_slice(&COPY_PARAM_IDENTITY))?;
        let ds_depth_write_always = create_depth_write_always_ds(device)?;

        let hilbert_srv = create_hilbert_lut_srv(device)?;
        let cb_const = create_dyn_cb(device, 96)?;
        let cb_taa = create_dyn_cb(device, 32)?;
        let cb_screen = create_dyn_cb(device, 48)?;
        let cb_vel_param = create_immutable_cb(device, cast_slice(&[1.0f32, 1.0, 0.0, 0.0]))?;

        let targets = GtaoTargets::new(device, width, height)?;
        Ok(Self {
            vs_copy,
            copy_layout,
            ps_depth_copy,
            ps_downscale_normal,
            copy_tri_vb,
            cb_copy_param,
            ds_depth_write_always,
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
            self.targets.half_width,
            self.targets.half_height,
            camera,
            frame_index,
            enable_taa,
            quality,
        );
        write_dyn_cb(ctx, &self.cb_const, cast_slice(&c_data))?;

        if self.last_taa_params != Some(GTAO_TAA_PARAMS) {
            write_dyn_cb(ctx, &self.cb_taa, cast_slice(&GTAO_TAA_PARAMS))?;
            self.last_taa_params = Some(GTAO_TAA_PARAMS);
        }
        Ok(())
    }

    pub fn dispatch(
        &mut self,
        ctx: &ID3D11DeviceContext,
        params: &GtaoDispatchParams<'_>,
    ) -> Result<()> {
        // A failed submission cannot be a temporal input, even if retried at the same index.
        let previous_depth = self
            .previous_frame
            .take()
            .filter(|frame| params.enable_taa && frame.index.wrapping_add(1) == params.frame_index)
            .map(|frame| frame.depth);
        if params.enable_taa {
            self.dispatch_velocity(
                ctx,
                params.cb_camera,
                params.depth_copy_srv,
                params.gbuf3_vel_srv,
            )?;
        }

        let prev_idx = self.curr_idx;
        let next_idx = 1 - self.curr_idx;

        self.upload_frame_constants(
            ctx,
            params.camera,
            params.frame_index,
            params.enable_taa,
            params.quality,
        )?;

        self.downsample_depth_and_normal(ctx, params, next_idx);
        self.dispatch_prefilter_and_main(ctx, params, next_idx);
        self.dispatch_denoise_passes(ctx, params.linear_mip0_clamp);
        self.dispatch_temporal_or_pack(ctx, params, previous_depth, prev_idx, next_idx);

        self.curr_idx = next_idx;
        self.previous_frame = Some(AoFrame {
            index: params.frame_index,
            depth: if params.has_water {
                PreviousDepth::BeforeWater
            } else {
                PreviousDepth::FrameEnd
            },
        });
        Ok(())
    }

    fn downsample_depth_and_normal(
        &self,
        ctx: &ID3D11DeviceContext,
        params: &GtaoDispatchParams<'_>,
        next_idx: usize,
    ) {
        let half_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.targets.half_width as f32,
            Height: self.targets.half_height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let full_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.targets.width as f32,
            Height: self.targets.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let vb_stride = 16u32;
        let vb_off = 0u32;
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];
        let mut prev_vs_cb0: [Option<ID3D11Buffer>; 1] = [None];

        // SAFETY: All bound D3D11 resources belong to `ctx`'s device and stay alive for the draw calls;
        // output views are distinct from input SRVs and unbound before returning, with full viewport and
        // caller `VS cb0` restored for the subsequent `ViewPos` pass.
        unsafe {
            ctx.VSGetConstantBuffers(0, Some(&mut prev_vs_cb0));
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.RSSetState(params.rs_cull_none);
            ctx.OMSetBlendState(params.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.IASetInputLayout(&self.copy_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.copy_tri_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs_copy, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_copy_param.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(params.linear_mip0_clamp.clone())]));

            // 1a. Retail `cmd 12` (`0x140230E80`): `CopyVS` + `DepthCopyPS` -> half-res `RTM+1528[next_idx]`.
            ctx.OMSetRenderTargets(None, Some(&self.targets.half_depth_dsv[next_idx]));
            ctx.OMSetDepthStencilState(&self.ds_depth_write_always, 0);
            ctx.PSSetShader(&self.ps_depth_copy, None);
            ctx.PSSetShaderResources(0, Some(&[Some(params.depth_copy_srv.clone())]));
            ctx.Draw(3, 0);

            // 1b. Retail `DownScaleGBufferNormal.shcd`: bilinear normal + `max(gather4)` material class.
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.half_normal_rtv.clone())]), None);
            ctx.OMSetDepthStencilState(params.ds_disabled, 0);
            ctx.PSSetShader(&self.ps_downscale_normal, None);
            ctx.PSSetShaderResources(0, Some(&[Some(params.normal_srv.clone())]));
            ctx.Draw(3, 0);

            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.VSSetConstantBuffers(0, Some(&prev_vs_cb0));
            ctx.RSSetViewports(Some(&[full_vp]));
        }
    }

    fn dispatch_prefilter_and_main(
        &self,
        ctx: &ID3D11DeviceContext,
        params: &GtaoDispatchParams<'_>,
        next_idx: usize,
    ) {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        let prefilter_uav_opts: [Option<ID3D11UnorderedAccessView>; 5] = [
            Some(self.targets.prefilter_uavs[0].clone()),
            Some(self.targets.prefilter_uavs[1].clone()),
            Some(self.targets.prefilter_uavs[2].clone()),
            Some(self.targets.prefilter_uavs[3].clone()),
            Some(self.targets.prefilter_uavs[4].clone()),
        ];

        // SAFETY: All compute shaders, SRVs, UAVs, and samplers belong to `ctx`'s device and stay live for dispatch.
        unsafe {
            // 2. Prefilter half-res depth into 5-mip R16_FLOAT hierarchy (`hw x hh`).
            ctx.CSSetShader(&self.cs_prefilter, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb_const.clone())]));
            ctx.CSSetShaderResources(
                0,
                Some(&[Some(self.targets.half_depth_srv[next_idx].clone())]),
            );
            ctx.CSSetSamplers(0, Some(&[Some(params.linear_mip0_clamp.clone())]));
            ctx.CSSetUnorderedAccessViews(0, 5, Some(prefilter_uav_opts.as_ptr()), None);
            ctx.Dispatch(
                self.targets.half_width.div_ceil(16),
                self.targets.half_height.div_ceil(16),
                1,
            );
            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));

            // 3. Main XeGTAO pass (High or Medium) -> writes half-res AO (u5) + Edge flags (u6).
            // Retail `0x140238900` binds key `0x26A` (`MIN_MAG_LINEAR_MIP_POINT`, `MinLOD=MaxLOD=0`)
            // on both `s0` (`g_PrefilterDepth`) and `s1` (`g_srcNormalmap`), clamping `sample_l` to mip 0.
            let cs_main = match params.quality {
                GtaoQuality::Medium => &self.cs_main_med,
                GtaoQuality::High | GtaoQuality::Off => &self.cs_main_high,
            };
            ctx.CSSetShader(cs_main, None);
            ctx.CSSetConstantBuffers(
                0,
                Some(&[Some(params.cb_camera.clone()), Some(self.cb_const.clone())]),
            );
            ctx.CSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.prefilter_srv.clone()),
                    Some(self.hilbert_srv.clone()),
                    Some(self.targets.half_normal_srv.clone()),
                ]),
            );
            ctx.CSSetSamplers(
                0,
                Some(&[
                    Some(params.linear_mip0_clamp.clone()),
                    Some(params.linear_mip0_clamp.clone()),
                ]),
            );
            let main_uavs = [
                Some(self.targets.ao_a_uav.clone()),
                Some(self.targets.edges_uav.clone()),
            ];
            ctx.CSSetUnorderedAccessViews(5, 2, Some(main_uavs.as_ptr()), None);
            ctx.Dispatch(
                self.targets.half_width.div_ceil(8),
                self.targets.half_height.div_ceil(8),
                1,
            );
            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
        }
    }

    fn dispatch_denoise_passes(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_mip0_clamp: &ID3D11SamplerState,
    ) {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        let gx = self.targets.half_width.div_ceil(16);
        let gy = self.targets.half_height.div_ceil(8);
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
            ctx.CSSetSamplers(0, Some(&[Some(linear_mip0_clamp.clone())]));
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
            ctx.CSSetSamplers(0, Some(&[Some(linear_mip0_clamp.clone())]));
            let denoise2_uavs = [Some(self.targets.ao_a_uav.clone())];
            ctx.CSSetUnorderedAccessViews(5, 1, Some(denoise2_uavs.as_ptr()), None);
            ctx.Dispatch(gx, gy, 1);
            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
        }
    }

    fn dispatch_temporal_or_pack(
        &mut self,
        ctx: &ID3D11DeviceContext,
        params: &GtaoDispatchParams<'_>,
        previous_depth: Option<PreviousDepth>,
        prev_idx: usize,
        next_idx: usize,
    ) {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
        let gx = self.targets.half_width.div_ceil(8);
        let gy = self.targets.half_height.div_ceil(8);

        // SAFETY: All compute views and samplers belong to this device; `next_idx` and `prev_idx` are distinct.
        unsafe {
            if let Some(previous_depth) = previous_depth {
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
                        Some(self.targets.half_depth_srv[next_idx].clone()),
                        Some(self.targets.half_depth_srv[prev_idx].clone()),
                    ]),
                );
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    let mut bound = None;
                    ctx.CSGetShaderResources(4, Some(std::slice::from_mut(&mut bound)));
                    self.bound_temporal_depth = bound
                        .map(|srv| (srv, matches!(previous_depth, PreviousDepth::BeforeWater)));
                }
                #[cfg(not(any(test, feature = "test-hooks")))]
                let _ = previous_depth;
                ctx.CSSetSamplers(
                    0,
                    Some(&[
                        Some(params.point_clamp.clone()),
                        Some(params.linear_mip0_clamp.clone()),
                        Some(params.linear_mip0_clamp.clone()),
                        Some(params.linear_mip0_clamp.clone()),
                    ]),
                );
                let taa_uav = [Some(self.targets.occ_uav[next_idx].clone())];
                ctx.CSSetUnorderedAccessViews(7, 1, Some(taa_uav.as_ptr()), None);
                ctx.Dispatch(gx, gy, 1);
            } else {
                ctx.CSSetShader(&self.cs_pack, None);
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    self.bound_temporal_depth = None;
                }
                ctx.CSSetShaderResources(0, Some(&[Some(self.targets.ao_a_srv.clone())]));
                let pack_uavs = [Some(self.targets.occ_uav[next_idx].clone())];
                ctx.CSSetUnorderedAccessViews(0, 1, Some(pack_uavs.as_ptr()), None);
                ctx.Dispatch(gx, gy, 1);
            }

            ctx.CSSetUnorderedAccessViews(0, 8, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
        }
    }
}
