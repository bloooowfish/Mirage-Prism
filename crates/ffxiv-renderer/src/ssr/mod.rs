mod general;
mod params;
mod targets;
mod water;

pub use self::params::{
    GeneralSsrFrame, pack_general_reflection_param, pack_screen_param, pack_water_instance_matrix,
    pack_water_reflection_param,
};
pub use self::water::WaterSsrFrame;

use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VERTEX_BUFFER, D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_EQUAL,
    D3D11_COMPARISON_GREATER_EQUAL, D3D11_VIEWPORT, ID3D11Buffer, ID3D11ComputeShader,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11UnorderedAccessView, ID3D11VertexShader,
};

use self::targets::{
    SsrTargets, SsrWaterTargets, create_ssr_targets, create_ssr_water_targets,
    create_stencil_equal_ds, create_stencil_write_ds,
};
use crate::assets::GameAssets;
use crate::renderer::d3d_helpers::{
    create_disabled_ds, create_dynamic_cb, load_shcd_cs, load_shcd_ps, load_shcd_vs_with_bc,
};
use crate::renderer::gpu_cache::create_immutable_buffer;

pub struct SsrPipeline {
    cs_hiz: ID3D11ComputeShader,
    refl_vs: ID3D11VertexShader,
    refl_normal_ps: ID3D11PixelShader,
    refl_mask_ps: ID3D11PixelShader,
    refl_raytrace_ps: ID3D11PixelShader,
    refl_blur_x_ps: ID3D11PixelShader,
    refl_blur_y_ps: ID3D11PixelShader,
    refl_distortion_ps: ID3D11PixelShader,
    refl_merge_vs: ID3D11VertexShader,
    refl_merge_ps: ID3D11PixelShader,

    pub water_refl_vs_bytecode: Vec<u8>,
    water_refl_vs: ID3D11VertexShader,
    water_mask_low_ps: ID3D11PixelShader,
    water_mask_high_ps: ID3D11PixelShader,
    water_ray_low_ps: ID3D11PixelShader,
    water_ray_high_ps: ID3D11PixelShader,
    water_blur1_x_vs: ID3D11VertexShader,
    water_blur1_y_vs: ID3D11VertexShader,
    water_blur1_ps: ID3D11PixelShader,
    water_blur_merge_vs: ID3D11VertexShader,
    water_blur_merge_ps: ID3D11PixelShader,

    cb_refl: ID3D11Buffer,
    cb_water_refl: ID3D11Buffer,
    cb_screen: ID3D11Buffer,
    cb_water_inst: ID3D11Buffer,
    water_fs_vb: ID3D11Buffer,

    ds_disabled: ID3D11DepthStencilState,
    ds_ssr_mask: ID3D11DepthStencilState,
    ds_ssr_raytrace: ID3D11DepthStencilState,
    ds_water_refl_mask: ID3D11DepthStencilState,
    ds_water_refl_ray: ID3D11DepthStencilState,

    targets: SsrTargets,
    /// Water reflection chain; `None` until the first water SSR frame (and after resize).
    water_targets: Option<SsrWaterTargets>,
}

impl SsrPipeline {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let cs_hiz = load_shcd_cs(
            device,
            assets,
            "shader/sm5/compute/CreateHierarchicalZ.shcd",
        )?;
        let refl_vs = load_shcd_vs_with_bc(device, assets, "shader/sm5/shcd/ReflectionVS.shcd")?.0;
        let refl_normal_ps =
            load_shcd_ps(device, assets, "shader/sm5/shcd/ReflectionNormalPS.shcd")?;
        let refl_mask_ps = load_shcd_ps(device, assets, "shader/sm5/shcd/ReflectionMaskPS.shcd")?;
        let refl_raytrace_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/ReflectionRaytracingPS.shcd",
        )?;
        let refl_blur_x_ps =
            load_shcd_ps(device, assets, "shader/sm5/shcd/ReflectionBlurXPS.shcd")?;
        let refl_blur_y_ps =
            load_shcd_ps(device, assets, "shader/sm5/shcd/ReflectionBlurYPS.shcd")?;
        let refl_distortion_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/ReflectionDistortionPS.shcd",
        )?;
        let refl_merge_vs =
            load_shcd_vs_with_bc(device, assets, "shader/sm5/shcd/ReflectionMergeVS.shcd")?.0;
        let refl_merge_ps = load_shcd_ps(device, assets, "shader/sm5/shcd/ReflectionMergePS.shcd")?;

        let (water_refl_vs, water_refl_vs_bytecode) =
            load_shcd_vs_with_bc(device, assets, "shader/sm5/shcd/WaterReflectionVS.shcd")?;
        let water_mask_low_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionMaskLowPS.shcd",
        )?;
        let water_mask_high_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionMaskHighPS.shcd",
        )?;
        let water_ray_low_ps =
            load_shcd_ps(device, assets, "shader/sm5/shcd/WaterRaytracingLowPS.shcd")?;
        let water_ray_high_ps =
            load_shcd_ps(device, assets, "shader/sm5/shcd/WaterRaytracingHighPS.shcd")?;
        let water_blur1_x_vs = load_shcd_vs_with_bc(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurXVS.shcd",
        )?
        .0;
        let water_blur1_y_vs = load_shcd_vs_with_bc(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurYVS.shcd",
        )?
        .0;
        let water_blur1_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurPS.shcd",
        )?;
        let water_blur_merge_vs = load_shcd_vs_with_bc(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionBlurMergeVS.shcd",
        )?
        .0;
        let water_blur_merge_ps = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionBlurMergePS.shcd",
        )?;

        let cb_refl = create_dynamic_cb(device, 80)?;
        let cb_water_refl = create_dynamic_cb(device, 144)?;
        let cb_screen = create_dynamic_cb(device, 48)?;
        let cb_water_inst = create_dynamic_cb(device, 64)?;
        let water_fs_vb = create_immutable_buffer(
            device,
            cast_slice(&params::WATER_FS_TRIANGLE_VERTS),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let ds_disabled = create_disabled_ds(device)?;
        let ds_ssr_mask = create_stencil_write_ds(device, false, D3D11_COMPARISON_ALWAYS)?;
        let ds_ssr_raytrace = create_stencil_equal_ds(device, false, D3D11_COMPARISON_ALWAYS)?;
        let ds_water_refl_mask =
            create_stencil_write_ds(device, true, D3D11_COMPARISON_GREATER_EQUAL)?;
        let ds_water_refl_ray = create_stencil_equal_ds(device, true, D3D11_COMPARISON_EQUAL)?;

        let targets = create_ssr_targets(device, width, height)?;

        Ok(Self {
            cs_hiz,
            refl_vs,
            refl_normal_ps,
            refl_mask_ps,
            refl_raytrace_ps,
            refl_blur_x_ps,
            refl_blur_y_ps,
            refl_distortion_ps,
            refl_merge_vs,
            refl_merge_ps,
            water_refl_vs_bytecode,
            water_refl_vs,
            water_mask_low_ps,
            water_mask_high_ps,
            water_ray_low_ps,
            water_ray_high_ps,
            water_blur1_x_vs,
            water_blur1_y_vs,
            water_blur1_ps,
            water_blur_merge_vs,
            water_blur_merge_ps,
            cb_refl,
            cb_water_refl,
            cb_screen,
            cb_water_inst,
            water_fs_vb,
            ds_disabled,
            ds_ssr_mask,
            ds_ssr_raytrace,
            ds_water_refl_mask,
            ds_water_refl_ray,
            targets,
            water_targets: None,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.water_targets = None;
        self.targets = create_ssr_targets(device, width, height)?;
        Ok(())
    }

    /// Creates the water reflection chain before the first water SSR frame.
    pub fn ensure_water_targets(&mut self, device: &ID3D11Device) -> Result<()> {
        if self.water_targets.is_none() {
            self.water_targets = Some(create_ssr_water_targets(
                device,
                self.targets.half_w,
                self.targets.half_h,
            )?);
        }
        Ok(())
    }

    /// Water reflection result; `None` (sample as zero) until water SSR has run.
    pub fn water_reflection_srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.water_targets.as_ref().map(|t| &t.water_tmp_srv)
    }

    /// Generates half-res 4-mip min/max Hi-Z pyramid via `CreateHierarchicalZ.shcd` (`u1..u4`).
    pub fn dispatch_hiz(
        &self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
    ) {
        let uavs = [
            Some(self.targets.hiz_uavs[0].clone()),
            Some(self.targets.hiz_uavs[1].clone()),
            Some(self.targets.hiz_uavs[2].clone()),
            Some(self.targets.hiz_uavs[3].clone()),
        ];
        let srvs = [Some(depth_copy_srv.clone())];
        let samplers = [Some(point_clamp.clone())];
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 4] = Default::default();
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];

        // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
        unsafe {
            ctx.CSSetShader(&self.cs_hiz, None);
            ctx.CSSetShaderResources(0, Some(&srvs));
            ctx.CSSetSamplers(0, Some(&samplers));
            ctx.CSSetUnorderedAccessViews(1, 4, Some(uavs.as_ptr()), None);
            ctx.Dispatch(
                self.targets.half_w.div_ceil(8),
                self.targets.half_h.div_ceil(8),
                1,
            );
            ctx.CSSetUnorderedAccessViews(1, 4, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
            ctx.CSSetShader(None, None);
        }
    }
}

pub(super) fn viewport(width: f32, height: f32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: width,
        Height: height,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}
