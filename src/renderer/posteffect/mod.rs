mod cinematic;
mod resources;
mod shaders;

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_COLOR_WRITE_ENABLE_GREEN,
    D3D11_COLOR_WRITE_ENABLE_RED, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

pub use self::cinematic::DOF_COC_LUT_RANGE;
#[cfg(test)]
pub use self::cinematic::{
    CINEMATIC_SHCD_PATHS, DOF_SHCD_PATHS, dof_disc_offsets_16, dof_upscale_offsets_4,
    pack_dof_weight_param, pack_halo_param, pack_radial_blur_param,
};
use self::cinematic::CinematicPasses;
use self::resources::{
    BlurStepParam, LumTarget, OUTPUT_LUT_PATHS, PostTargets, build_color_filter_dark_cb,
    create_1x1_rgba32f_srv, create_1x1_rgba16f_staging, create_1x1x1_r8_3d_srv, create_blend,
    create_blend_separate, create_disabled_ds, create_dyn_cb, create_dynamic_a8_lut_ring,
    create_dynamic_fog_lut, create_dynamic_rgba16f_tex, create_identity_3d_lut_16, create_ps,
    create_rt, create_vs, generate_color_filter_lut, is_color_filter_active,
    load_output_lut_3d_srv, load_shcd_ps, pack_chromatic_aberration_params, pack_glare_source_param,
    pack_view_depth_factor, pack_vignetting_param, step_hdr_scale_ema, update_a8_lut,
    update_fog_lut, write_cb,
};
#[cfg(test)]
pub use self::resources::{
    OUTPUT_LUT_PATHS as OUTPUT_LUT_PATHS_TEST, build_color_filter_matrix, build_dark_filter_matrix,
    generate_color_filter_lut as generate_cf_lut_test, is_color_filter_active as is_cf_active_test,
    pack_chromatic_aberration_params as pack_chromatic_aberration_params_test,
    pack_glare_source_param as pack_glare_source_param_test,
    pack_view_depth_factor as pack_view_depth_factor_test,
    pack_vignetting_param as pack_vignetting_param_test, parse_output_lut_3d_bgrx,
    step_hdr_scale_ema as step_hdr_scale_ema_test,
};
use self::shaders::{
    BLOOM_BLUR_VS_HLSL, GAUSS_5X5_VS_HLSL, GLARE_DOWNSAMPLE_VS_HLSL, LUM_VS_HLSL, POST_VS_HLSL,
    TAA_RESOLVE_PS_HLSL, VIGNETTE_VS_HLSL,
};
use crate::assets::GameAssets;
use crate::assets::env::{EvaluatedEnv, ZoneEnvironment};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::types::OutputLutMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOutputSlot {
    PostA,
    PostB,
}

/// Native FFXIV 7.58 post-processing chain:
/// Eye Adaptation -> Bloom (`ViewDepth` + temporal `GlareSource.shcd` + `BrightPassFilterUpdate` +
/// `GaussBlur5x5_Linear` + `DownScale2x2_Linear` + `GaussBlur5x5_Linear` + `BloomBlur_Linear` H+V +
/// `GlareMerge` + `MergeTextures1` + `GlareComposite` onto `hdr_rtv`) -> `ToneMapLut` (`1024x1`) ->
/// `ToneMapping` -> `ColorFilter_DarkBlend` -> `TAA` + `FXAALuma` + `FXAA` + optional `Vignetting` ->
/// View 31 `ToneAdjust`; plus Pass 10 `Fog_GU`.
pub struct PostEffectPipeline {
    post_vs: ID3D11VertexShader,
    bloom_vs: ID3D11VertexShader,
    gauss5x5_vs: ID3D11VertexShader,
    lum_vs: ID3D11VertexShader,
    glare_vs: ID3D11VertexShader,
    vignette_vs: ID3D11VertexShader,
    taa_ps: ID3D11PixelShader,
    view_depth_ps: ID3D11PixelShader,
    ps_glare_source: ID3D11PixelShader,
    ps_gauss5x5: ID3D11PixelShader,
    ps_downscale2x2: ID3D11PixelShader,
    ps_merge_tex1: ID3D11PixelShader,
    ps_glare_merge: ID3D11PixelShader,
    ps_soft_focus: ID3D11PixelShader,
    ps_measure_lum_init: ID3D11PixelShader,
    ps_measure_lum_iter: ID3D11PixelShader,
    ps_measure_lum_final: ID3D11PixelShader,
    ps_adapt_lum: ID3D11PixelShader,
    ps_tonemap_lut: ID3D11PixelShader,
    ps_tonemapping: ID3D11PixelShader,
    ps_brightpass: ID3D11PixelShader,
    ps_bloom_blur: ID3D11PixelShader,
    ps_glare_comp: ID3D11PixelShader,
    ps_color_filter: ID3D11PixelShader,
    ps_fog_gu: ID3D11PixelShader,
    ps_fxaa_luma: ID3D11PixelShader,
    ps_fxaa: ID3D11PixelShader,
    ps_vignetting: ID3D11PixelShader,
    ps_chromatic_aberration: ID3D11PixelShader,
    ps_tone_adjust: ID3D11PixelShader,

    tonemap_lut_rtv: ID3D11RenderTargetView,
    tonemap_lut_srv: ID3D11ShaderResourceView,
    adapted_lum_tex: ID3D11Texture2D,
    adapted_lum_srv: ID3D11ShaderResourceView,
    lum_chain: [LumTarget; 4],
    adapted_auto: [LumTarget; 2],
    adapt_readback_ring: [ID3D11Texture2D; 3],
    adapt_readback_pending: [bool; 3],
    adapt_readback_write_idx: usize,
    hdr_lum_ema: f32,
    hdr_lum_ema_valid: bool,
    frame_hdr_scale: f32,
    frame_max_lum: f32,
    adapt_idx: usize,
    adapt_valid: bool,
    color_lut_ring: [(ID3D11Texture2D, ID3D11ShaderResourceView); 3],
    color_lut_ring_idx: usize,
    last_lut_curve: [f32; 4],
    fog_lut_tex: ID3D11Texture2D,
    fog_lut_srv: ID3D11ShaderResourceView,
    dummy_vol_shadow_srv: ID3D11ShaderResourceView,
    dummy_depth_normal_z_srv: ID3D11ShaderResourceView,
    tone_adjust_luts: [ID3D11ShaderResourceView; 4],
    cinematic: CinematicPasses,

    cb_common_tex: ID3D11Buffer,
    cb_lum_step: ID3D11Buffer,
    cb_lum_mul: ID3D11Buffer,
    cb_adapt: ID3D11Buffer,
    cb_tonemap: ID3D11Buffer,
    cb_tone_adjust: ID3D11Buffer,
    cb_view_depth: ID3D11Buffer,
    cb_glare_step: ID3D11Buffer,
    cb_glare_source: ID3D11Buffer,
    cb_glare_merge: ID3D11Buffer,
    cb_brightpass: ID3D11Buffer,
    cb_blur_step: ID3D11Buffer,
    cb_glare: ID3D11Buffer,
    cb_cf_mat: ID3D11Buffer,
    cb_cf_dark_mat: ID3D11Buffer,
    cb_cf_lut: ID3D11Buffer,
    cb_cf_dark_param: ID3D11Buffer,
    cb_fog_drs: ID3D11Buffer,
    cb_fog_param: ID3D11Buffer,
    cb_exp_height_fog: ID3D11Buffer,
    cb_fog_c2w: ID3D11Buffer,
    cb_taa: ID3D11Buffer,
    cb_fxaa_res: ID3D11Buffer,
    cb_fxaa_param: ID3D11Buffer,
    cb_vignette: ID3D11Buffer,
    cb_ca_param: ID3D11Buffer,
    cb_ca_colors: ID3D11Buffer,

    bs_opaque: ID3D11BlendState,
    bs_glare_add: ID3D11BlendState,
    bs_glare_comp: ID3D11BlendState,
    bs_fog_blend: ID3D11BlendState,
    bs_rgb_only: ID3D11BlendState,
    ds_disabled: ID3D11DepthStencilState,
    last_exposure_lum: f32,
    glare_curr: usize,
    glare_history_valid: bool,
    depth_prev_valid: bool,
    taa_curr: usize,
    taa_history_valid: bool,
    targets: PostTargets,
}

impl PostEffectPipeline {
    #[expect(clippy::too_many_lines, reason = "remediation: split postprocess resource initialization by lifetime and shader stage")]
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        _env: &ZoneEnvironment,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let post_vs = create_vs(device, POST_VS_HLSL, "VSMain")?;
        let bloom_vs = create_vs(device, BLOOM_BLUR_VS_HLSL, "VSMain")?;
        let gauss5x5_vs = create_vs(device, GAUSS_5X5_VS_HLSL, "VSMain")?;
        let lum_vs = create_vs(device, LUM_VS_HLSL, "VSMain")?;
        let glare_vs = create_vs(device, GLARE_DOWNSAMPLE_VS_HLSL, "VSMain")?;
        let vignette_vs = create_vs(device, VIGNETTE_VS_HLSL, "VSMain")?;
        let taa_ps = create_ps(device, TAA_RESOLVE_PS_HLSL, "PSMain")?;
        let view_depth_ps = load_shcd_ps(device, assets, "shader/sm5/posteffect/ViewDepth.shcd")?;

        let ps_glare_source = load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareSource.shcd")?;
        let ps_gauss5x5 =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/GaussBlur5x5_Linear.shcd")?;
        let ps_downscale2x2 =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/DownScale2x2_Linear.shcd")?;
        let ps_merge_tex1 =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/MergeTextures1.shcd")?;
        let ps_glare_merge = load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareMerge.shcd")?;
        let ps_soft_focus = load_shcd_ps(device, assets, "shader/sm5/posteffect/SoftFocus.shcd")?;
        let ps_measure_lum_init =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/MeasureLumInitial.shcd")?;
        let ps_measure_lum_iter = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/MeasureLumIterative.shcd",
        )?;
        let ps_measure_lum_final =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/MeasureLumFinal.shcd")?;
        let ps_adapt_lum = load_shcd_ps(device, assets, "shader/sm5/posteffect/AdaptLum.shcd")?;
        let ps_tonemap_lut = load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapLut.shcd")?;
        let ps_tonemapping = load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapping.shcd")?;
        let ps_brightpass =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/BrightPassFilterUpdate.shcd")?;
        let ps_bloom_blur =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/BloomBlur_Linear.shcd")?;
        let ps_glare_comp =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareComposite.shcd")?;
        let ps_color_filter = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/ColorFilter_DarkBlend.shcd",
        )?;
        let ps_fog_gu = load_shcd_ps(device, assets, "shader/sm5/posteffect/Fog_GU.shcd")?;
        let ps_fxaa_luma = load_shcd_ps(device, assets, "shader/sm5/posteffect/FXAALuma.shcd")?;
        let ps_fxaa = load_shcd_ps(device, assets, "shader/sm5/posteffect/FXAA.shcd")?;
        let ps_vignetting = load_shcd_ps(device, assets, "shader/sm5/posteffect/Vignetting.shcd")?;
        let ps_chromatic_aberration =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/ChromaticAberration.shcd")?;
        let ps_tone_adjust = load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneAdjust.shcd")?;

        let (_, tonemap_lut_rtv, tonemap_lut_srv) =
            create_rt(device, 1024, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

        let (adapted_lum_tex, adapted_lum_srv) = create_dynamic_rgba16f_tex(device, 1, 1)?;
        let lum_chain = [
            LumTarget::new(device, 64)?,
            LumTarget::new(device, 16)?,
            LumTarget::new(device, 4)?,
            LumTarget::new(device, 1)?,
        ];
        let adapted_auto = [LumTarget::new(device, 1)?, LumTarget::new(device, 1)?];
        let adapt_readback_ring = [
            create_1x1_rgba16f_staging(device)?,
            create_1x1_rgba16f_staging(device)?,
            create_1x1_rgba16f_staging(device)?,
        ];

        let color_lut_ring = create_dynamic_a8_lut_ring(device)?;
        let (fog_lut_tex, fog_lut_srv) = create_dynamic_fog_lut(device)?;
        let dummy_vol_shadow_srv = create_1x1x1_r8_3d_srv(device, 255)?;
        let dummy_depth_normal_z_srv = create_1x1_rgba32f_srv(device, [6502.5, 6502.5, 6502.5, 1.0])?;
        let identity_lut = create_identity_3d_lut_16(device)?;
        let load_lut_or_id = |assets: &mut GameAssets, path: &str| -> ID3D11ShaderResourceView {
            match load_output_lut_3d_srv(device, assets, path) {
                Ok(srv) => srv,
                Err(err) => {
                    eprintln!("[posteffect] warning: failed to load 3D LUT {path}: {err:#}");
                    identity_lut.clone()
                }
            }
        };
        let lut_d = load_lut_or_id(assets, OUTPUT_LUT_PATHS[0]);
        let lut_p = load_lut_or_id(assets, OUTPUT_LUT_PATHS[1]);
        let lut_t = load_lut_or_id(assets, OUTPUT_LUT_PATHS[2]);
        let tone_adjust_luts = [identity_lut, lut_d, lut_p, lut_t];
        let cinematic = CinematicPasses::new(device, assets, width, height)?;

        let cb_common_tex = create_dyn_cb(device, 16)?;
        let cb_lum_step = create_dyn_cb(device, 16)?;
        let cb_lum_mul = create_dyn_cb(device, 16)?;
        let cb_adapt = create_dyn_cb(device, 16)?;
        let cb_tonemap = create_dyn_cb(device, 32)?;
        let cb_tone_adjust = create_dyn_cb(device, 32)?;
        let cb_view_depth = create_dyn_cb(device, 16)?;
        let cb_glare_step = create_dyn_cb(device, 16)?;
        let cb_glare_source = create_dyn_cb(device, 96)?;
        let cb_glare_merge = create_dyn_cb(device, 16)?;
        let cb_brightpass = create_dyn_cb(device, 16)?;
        let cb_blur_step = create_dyn_cb(device, 16)?;
        let cb_glare = create_dyn_cb(device, 16)?;
        let cb_cf_mat = create_dyn_cb(device, 48)?;
        let cb_cf_dark_mat = create_dyn_cb(device, 48)?;
        let cb_cf_lut = create_dyn_cb(device, 16)?;
        let cb_cf_dark_param = create_dyn_cb(device, 16)?;
        let cb_fog_drs = create_dyn_cb(device, 32)?;
        let cb_fog_param = create_dyn_cb(device, 128)?;
        let cb_exp_height_fog = create_dyn_cb(device, 48)?;
        let cb_fog_c2w = create_dyn_cb(device, 64)?;
        let cb_taa = create_dyn_cb(device, 32)?;
        let cb_fxaa_res = create_dyn_cb(device, 32)?;
        let cb_fxaa_param = create_dyn_cb(device, 16)?;
        let cb_vignette = create_dyn_cb(device, 32)?;
        let cb_ca_param = create_dyn_cb(device, 48)?;
        let cb_ca_colors = create_dyn_cb(device, 96)?;

        let bs_opaque = create_blend(
            device,
            false,
            D3D11_BLEND_ONE,
            D3D11_BLEND_ZERO,
            D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        )?;
        let bs_glare_add = create_blend_separate(
            device,
            true,
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
            D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        )?;
        let bs_glare_comp = create_blend_separate(
            device,
            true,
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
            D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        )?;
        let rgb_mask = (D3D11_COLOR_WRITE_ENABLE_RED.0
            | D3D11_COLOR_WRITE_ENABLE_GREEN.0
            | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8;
        let bs_fog_blend = create_blend_separate(
            device,
            true,
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
            rgb_mask,
        )?;
        let bs_rgb_only =
            create_blend(device, false, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, rgb_mask)?;

        let ds_disabled = create_disabled_ds(device)?;
        let targets = PostTargets::new(device, width, height)?;

        Ok(Self {
            post_vs,
            bloom_vs,
            gauss5x5_vs,
            lum_vs,
            glare_vs,
            vignette_vs,
            taa_ps,
            view_depth_ps,
            ps_glare_source,
            ps_gauss5x5,
            ps_downscale2x2,
            ps_merge_tex1,
            ps_glare_merge,
            ps_soft_focus,
            ps_measure_lum_init,
            ps_measure_lum_iter,
            ps_measure_lum_final,
            ps_adapt_lum,
            ps_tonemap_lut,
            ps_tonemapping,
            ps_brightpass,
            ps_bloom_blur,
            ps_glare_comp,
            ps_color_filter,
            ps_fog_gu,
            ps_fxaa_luma,
            ps_fxaa,
            ps_vignetting,
            ps_chromatic_aberration,
            ps_tone_adjust,
            tonemap_lut_rtv,
            tonemap_lut_srv,
            adapted_lum_tex,
            adapted_lum_srv,
            lum_chain,
            adapted_auto,
            adapt_readback_ring,
            adapt_readback_pending: [false; 3],
            adapt_readback_write_idx: 0,
            hdr_lum_ema: 1.0,
            hdr_lum_ema_valid: false,
            frame_hdr_scale: 1.0,
            frame_max_lum: 4.0,
            adapt_idx: 0,
            adapt_valid: false,
            color_lut_ring,
            color_lut_ring_idx: 0,
            last_lut_curve: [0.0, 1.0, 0.0, 0.0],
            fog_lut_tex,
            fog_lut_srv,
            dummy_vol_shadow_srv,
            dummy_depth_normal_z_srv,
            tone_adjust_luts,
            cinematic,
            cb_common_tex,
            cb_lum_step,
            cb_lum_mul,
            cb_adapt,
            cb_tonemap,
            cb_tone_adjust,
            cb_view_depth,
            cb_glare_step,
            cb_glare_source,
            cb_glare_merge,
            cb_brightpass,
            cb_blur_step,
            cb_glare,
            cb_cf_mat,
            cb_cf_dark_mat,
            cb_cf_lut,
            cb_cf_dark_param,
            cb_fog_drs,
            cb_fog_param,
            cb_exp_height_fog,
            cb_fog_c2w,
            cb_taa,
            cb_fxaa_res,
            cb_fxaa_param,
            cb_vignette,
            cb_ca_param,
            cb_ca_colors,
            bs_opaque,
            bs_glare_add,
            bs_glare_comp,
            bs_fog_blend,
            bs_rgb_only,
            ds_disabled,
            last_exposure_lum: -1.0,
            glare_curr: 0,
            glare_history_valid: false,
            depth_prev_valid: false,
            taa_curr: 0,
            taa_history_valid: false,
            targets,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        if self.targets.width == width && self.targets.height == height {
            return Ok(());
        }
        self.targets = PostTargets::new(device, width, height)?;
        self.cinematic.resize(device, width, height)?;
        self.glare_curr = 0;
        self.glare_history_valid = false;
        self.depth_prev_valid = false;
        self.taa_curr = 0;
        self.taa_history_valid = false;
        Ok(())
    }

    pub fn reset_history(&mut self) {
        self.glare_history_valid = false;
        self.depth_prev_valid = false;
        self.taa_history_valid = false;
        self.cinematic.reset_history();
    }

    pub fn mark_depth_prev_valid(&mut self) {
        self.depth_prev_valid = true;
    }

    /// Consumes oldest non-blocking 1x1 staging luminance readback to compute the 1-frame-delayed
    /// retail `hdrScale` EMA (`avgLumEma = 0.9*prev + 0.1*curLum`, `hdrScale = clamp(sqrt(ema)*0.7, 0.1, 2.0)`).
    /// When `enable_auto_exposure == false`, returns `(hdrScale = 1.0, max_lum = 4.0)` with zero GPU work.
    pub fn begin_frame_hdr_scale(
        &mut self,
        ctx: &ID3D11DeviceContext,
        enable_auto_exposure: bool,
    ) -> f32 {
        if !enable_auto_exposure {
            self.hdr_lum_ema_valid = false;
            self.adapt_readback_pending = [false; 3];
            self.frame_hdr_scale = 1.0;
            self.frame_max_lum = 4.0;
            return 1.0;
        }
        for step in 0..3 {
            let idx = (self.adapt_readback_write_idx + step) % 3;
            if !self.adapt_readback_pending[idx] {
                continue;
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: The pending readback slot owns a staging texture; pData is used only after a successful read mapping.
            let ok = unsafe {
                ctx.Map(
                    &self.adapt_readback_ring[idx],
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            if ok.is_ok() {
                // SAFETY: Successful Map exposes the first aligned half-float component of the 1x1 RGBA16F texture until Unmap.
                let r_u16 = unsafe { *mapped.pData.cast::<u16>() };
                // SAFETY: This readback slot is still mapped and the local component has been copied.
                unsafe {
                    ctx.Unmap(&self.adapt_readback_ring[idx], 0);
                }
                self.adapt_readback_pending[idx] = false;
                let adapted_lum = half::f16::from_bits(r_u16).to_f32();
                if adapted_lum.is_finite() {
                    let prev = self.hdr_lum_ema_valid.then_some(self.hdr_lum_ema);
                    let (ema, hs, ml) = step_hdr_scale_ema(prev, adapted_lum);
                    self.hdr_lum_ema = ema;
                    self.hdr_lum_ema_valid = true;
                    self.frame_hdr_scale = hs;
                    self.frame_max_lum = ml;
                }
            }
        }
        self.frame_hdr_scale
    }

    pub fn current_hdr_scale(&self) -> f32 {
        self.frame_hdr_scale
    }

    pub fn dof_coc_lut_srv(&self) -> &ID3D11ShaderResourceView {
        self.cinematic.dof_coc_lut_srv()
    }

    pub fn update_dof_coc_lut(
        &self,
        ctx: &ID3D11DeviceContext,
        rs_cull_none: &ID3D11RasterizerState,
        cam_near: f32,
        cam_far: f32,
        focus_dist: f32,
        aperture_fstop: f32,
    ) -> Result<()> {
        // SAFETY: The depth/stencil state belongs to the context device and remains borrowed through binding.
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.RSSetState(rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        self.cinematic.update_dof_coc_lut(
            ctx,
            &self.post_vs,
            &self.bs_opaque,
            cam_near,
            cam_far,
            focus_dist,
            aperture_fstop,
        )
    }

    pub fn current_adapted_lum_srv(&self, enable_auto_exposure: bool) -> &ID3D11ShaderResourceView {
        if enable_auto_exposure && self.adapt_valid {
            &self.adapted_auto[self.adapt_idx].srv
        } else {
            &self.adapted_lum_srv
        }
    }

    pub fn post_a_rtv(&self) -> &ID3D11RenderTargetView {
        &self.targets.post_a_rtv
    }

    pub fn slot_rtv(&self, slot: PostOutputSlot) -> &ID3D11RenderTargetView {
        match slot {
            PostOutputSlot::PostA => &self.targets.post_a_rtv,
            PostOutputSlot::PostB => &self.targets.post_b_rtv,
        }
    }

    fn reset_fullscreen_state(
        &self,
        ctx: &ID3D11DeviceContext,
        rs_cull_none: &ID3D11RasterizerState,
        w: f32,
        h: f32,
    ) {
        // SAFETY: The viewport is borrowed for the call and each bound pipeline state belongs to the context device.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.RSSetState(rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group the HDR, depth and temporal pass inputs")]
    pub fn execute_pre_tonemap(
        &mut self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        hdr_srv: &ID3D11ShaderResourceView,
        view_pos_srv: &ID3D11ShaderResourceView,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        dof_mask_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        rs_cull_none: &ID3D11RasterizerState,
        env: &EvaluatedEnv,
        view: Mat4,
        proj: Mat4,
        prev_proj_inv: Mat4,
        cam_near: f32,
        cam_far: f32,
        exposure: f32,
        dt_sec: f32,
        enable_auto_exposure: bool,
        enable_dof: bool,
        dof_focus_dist: f32,
        dof_aperture: f32,
        enable_bloom: bool,
        enable_godrays: bool,
        enable_taa: bool,
    ) -> Result<()> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        self.reset_fullscreen_state(ctx, rs_cull_none, w, h);

        let hs = self.frame_hdr_scale;
        write_cb(
            ctx,
            &self.cb_common_tex,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;

        let active_lum_srv = self.run_eye_adaptation(
            ctx,
            hdr_srv,
            linear_clamp,
            point_clamp,
            env,
            w,
            h,
            exposure,
            dt_sec,
            enable_auto_exposure,
        )?;

        if enable_dof {
            self.cinematic.run_dof(
                ctx,
                &self.post_vs,
                &self.cb_common_tex,
                hdr_rtv,
                hdr_srv,
                view_pos_srv,
                depth_copy_srv,
                depth_prev_srv,
                velocity_srv,
                dof_mask_srv,
                linear_clamp,
                point_clamp,
                &self.bs_opaque,
                &self.bs_rgb_only,
                prev_proj_inv,
                cam_near,
                cam_far,
                dof_focus_dist,
                dof_aperture,
                self.depth_prev_valid,
                enable_taa,
            )?;
            self.reset_fullscreen_state(ctx, rs_cull_none, w, h);
        } else {
            self.cinematic.reset_history();
        }

        if enable_bloom || enable_godrays {
            self.run_view_depth(ctx, depth_copy_srv, point_clamp, cam_near, cam_far)?;
            self.run_bloom(
                ctx,
                hdr_rtv,
                hdr_srv,
                view_pos_srv,
                depth_prev_srv,
                velocity_srv,
                linear_clamp,
                point_clamp,
                prev_proj_inv,
                w,
                h,
                enable_taa,
                enable_bloom,
            )?;
            if enable_godrays {
                self.cinematic.run_godrays(
                    ctx,
                    &self.post_vs,
                    &self.cb_common_tex,
                    hdr_rtv,
                    &self.targets.bloom_a_srv[0],
                    &self.targets.view_depth_srv,
                    linear_clamp,
                    point_clamp,
                    &self.bs_opaque,
                    env,
                    view,
                    proj,
                )?;
                self.reset_fullscreen_state(ctx, rs_cull_none, w, h);
            }
        } else {
            self.glare_history_valid = false;
        }

        self.run_tonemapping(ctx, hdr_srv, &active_lum_srv, linear_clamp, point_clamp, env, w, h)
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group the post-tonemap targets and effect settings")]
    pub fn execute_post_tonemap(
        &mut self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        rs_cull_none: &ID3D11RasterizerState,
        env: &EvaluatedEnv,
        cam_vel_mat: Mat4,
        soft_focus: f32,
        chromatic_aberration: f32,
        enable_taa: bool,
        enable_fxaa: bool,
        enable_vignette: bool,
        enable_motion_blur: bool,
        motion_blur_strength: f32,
    ) -> Result<PostOutputSlot> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        self.reset_fullscreen_state(ctx, rs_cull_none, w, h);

        if soft_focus > 0.001 {
            self.run_soft_focus(ctx, linear_clamp, w, h, soft_focus)?;
        }

        let use_cf = self.run_color_filter(ctx, linear_clamp, env)?;
        let mut slot = self.run_taa_and_fxaa(
            ctx,
            depth_copy_srv,
            depth_prev_srv,
            velocity_srv,
            linear_clamp,
            point_clamp,
            w,
            h,
            use_cf,
            enable_taa,
            enable_fxaa,
            enable_vignette,
            chromatic_aberration,
        )?;
        if enable_motion_blur && motion_blur_strength > 0.001 {
            let (src_srv, dst_rtv, next_slot) = match slot {
                PostOutputSlot::PostA => (
                    &self.targets.post_a_srv,
                    &self.targets.post_b_rtv,
                    PostOutputSlot::PostB,
                ),
                PostOutputSlot::PostB => (
                    &self.targets.post_b_srv,
                    &self.targets.post_a_rtv,
                    PostOutputSlot::PostA,
                ),
            };
            self.cinematic.run_motion_blur(
                ctx,
                &self.post_vs,
                depth_copy_srv,
                src_srv,
                dst_rtv,
                linear_clamp,
                point_clamp,
                &self.bs_opaque,
                cam_vel_mat,
                motion_blur_strength,
            )?;
            slot = next_slot;
        }
        Ok(slot)
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group output LUT and fullscreen presentation inputs")]
    pub fn execute_tone_adjust(
        &self,
        ctx: &ID3D11DeviceContext,
        input_slot: PostOutputSlot,
        present_rtv: &ID3D11RenderTargetView,
        linear_clamp: &ID3D11SamplerState,
        rs_cull_none: &ID3D11RasterizerState,
        gamma: f32,
        lut_mode: OutputLutMode,
        lut_strength: f32,
    ) -> Result<()> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        self.reset_fullscreen_state(ctx, rs_cull_none, w, h);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let tone_adjust_in_srv = match input_slot {
            PostOutputSlot::PostA => &self.targets.post_a_srv,
            PostOutputSlot::PostB => &self.targets.post_b_srv,
        };

        // View 31 (`0xCFFFFFFF`): retail `ToneAdjust.shcd` into SwapChain backbuffer
        let gamma_power = gamma.clamp(0.5, 2.0);
        let lut_blend = if lut_mode == OutputLutMode::Off {
            0.0
        } else {
            lut_strength.clamp(0.0, 1.0)
        };
        let ta_param: [[f32; 4]; 2] = [[0.0, 0.0, lut_blend, gamma_power], [0.0; 4]];
        write_cb(ctx, &self.cb_tone_adjust, cast_slice(&ta_param))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.ClearRenderTargetView(present_rtv, &[0.0, 0.0, 0.0, 1.0]);
            ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_tone_adjust, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_tone_adjust.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(tone_adjust_in_srv.clone()),
                    Some(self.tone_adjust_luts[lut_mode as usize].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: retain the combined postprocessing pass signature pending pass extraction")]
    #[expect(dead_code, reason = "remediation: retain the combined postprocessing entry point while the frame driver dispatches phases")]
    pub fn execute(
        &mut self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        hdr_srv: &ID3D11ShaderResourceView,
        view_pos_srv: &ID3D11ShaderResourceView,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        dof_mask_srv: &ID3D11ShaderResourceView,
        present_rtv: &ID3D11RenderTargetView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        rs_cull_none: &ID3D11RasterizerState,
        env: &EvaluatedEnv,
        view: Mat4,
        proj: Mat4,
        prev_proj_inv: Mat4,
        cam_vel_mat: Mat4,
        cam_near: f32,
        cam_far: f32,
        exposure: f32,
        gamma: f32,
        soft_focus: f32,
        chromatic_aberration: f32,
        dt_sec: f32,
        enable_auto_exposure: bool,
        enable_bloom: bool,
        enable_taa: bool,
        enable_fxaa: bool,
        enable_vignette: bool,
    ) -> Result<()> {
        self.execute_pre_tonemap(
            ctx,
            hdr_rtv,
            hdr_srv,
            view_pos_srv,
            depth_copy_srv,
            depth_prev_srv,
            velocity_srv,
            dof_mask_srv,
            linear_clamp,
            point_clamp,
            rs_cull_none,
            env,
            view,
            proj,
            prev_proj_inv,
            cam_near,
            cam_far,
            exposure,
            dt_sec,
            enable_auto_exposure,
            false,
            5.0,
            2.8,
            enable_bloom,
            false,
            enable_taa,
        )?;
        let slot = self.execute_post_tonemap(
            ctx,
            depth_copy_srv,
            depth_prev_srv,
            velocity_srv,
            linear_clamp,
            point_clamp,
            rs_cull_none,
            env,
            cam_vel_mat,
            soft_focus,
            chromatic_aberration,
            enable_taa,
            enable_fxaa,
            enable_vignette,
            false,
            0.0,
        )?;
        self.execute_tone_adjust(
            ctx,
            slot,
            present_rtv,
            linear_clamp,
            rs_cull_none,
            gamma,
            OutputLutMode::Off,
            1.0,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group exposure settings with the luminance reduction targets")]
    fn run_eye_adaptation(
        &mut self,
        ctx: &ID3D11DeviceContext,
        hdr_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        env: &EvaluatedEnv,
        w: f32,
        h: f32,
        exposure: f32,
        dt_sec: f32,
        enable_auto_exposure: bool,
    ) -> Result<ID3D11ShaderResourceView> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        if !enable_auto_exposure {
            self.adapt_valid = false;
            let adapted = (exposure * env.tonemap_exposure).clamp(0.05, 8.0);
            if (adapted - self.last_exposure_lum).abs() > 1e-4 {
                let half_vals = [
                    half::f16::from_f32(adapted).to_bits(),
                    half::f16::from_f32(adapted).to_bits(),
                    half::f16::from_f32(adapted).to_bits(),
                    half::f16::from_f32(1.0).to_bits(),
                ];
                // SAFETY: The four half-float channels supply eight readable bytes for the single RGBA16F texel.
                unsafe {
                    ctx.UpdateSubresource(
                        &self.adapted_lum_tex,
                        0,
                        None,
                        half_vals.as_ptr().cast(),
                        8,
                        0,
                    );
                }
                self.last_exposure_lum = adapted;
            }
            return Ok(self.adapted_lum_srv.clone());
        }

        let stages: [(&ID3D11PixelShader, &ID3D11ShaderResourceView, f32, f32, usize); 4] = [
            (&self.ps_measure_lum_init, hdr_srv, w, h, 0),
            (&self.ps_measure_lum_iter, &self.lum_chain[0].srv, 64.0, 64.0, 1),
            (&self.ps_measure_lum_iter, &self.lum_chain[1].srv, 16.0, 16.0, 2),
            (&self.ps_measure_lum_final, &self.lum_chain[2].srv, 4.0, 4.0, 3),
        ];
        let hs = self.frame_hdr_scale;
        write_cb(
            ctx,
            &self.cb_lum_mul,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;
        for (idx, (ps, src_srv, sw, sh, dst_idx)) in stages.into_iter().enumerate() {
            let dst = &self.lum_chain[dst_idx];
            write_cb(ctx, &self.cb_lum_step, cast_slice(&[1.0 / sw, 1.0 / sh, 0.0, 0.0]))?;
            let sz = dst.size as f32;
            // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
            unsafe {
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: sz,
                    Height: sz,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                ctx.OMSetRenderTargets(Some(&[Some(dst.rtv.clone())]), None);
                ctx.VSSetShader(&self.lum_vs, None);
                ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_lum_step.clone())]));
                ctx.PSSetShader(ps, None);
                if idx == 0 {
                    ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_lum_mul.clone())]));
                }
                ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
        }

        let prev_idx = self.adapt_idx;
        let next_idx = 1 - prev_idx;
        let adapt_speed = 10.0f32.powf(env.tonemap_adapt_rate - 1.0);
        let z = if !self.adapt_valid {
            1.0
        } else {
            (1.0 - 0.98f32.powf(dt_sec * adapt_speed * 30.0)).clamp(0.01, 1.0)
        };
        let key_sq = (env.tonemap_key_lum * env.tonemap_key_lum) * exposure;
        let adapt_cb = [env.tonemap_min_exp, env.tonemap_max_exp, z, key_sq];
        write_cb(ctx, &self.cb_adapt, cast_slice(&adapt_cb))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: 1.0,
                Height: 1.0,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.adapted_auto[next_idx].rtv.clone())]), None);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_adapt_lum, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_adapt.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.lum_chain[3].srv.clone()),
                    Some(self.adapted_auto[prev_idx].srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
            ctx.CopyResource(
                &self.adapt_readback_ring[self.adapt_readback_write_idx],
                &self.adapted_auto[next_idx].tex,
            );
        }
        self.adapt_readback_pending[self.adapt_readback_write_idx] = true;
        self.adapt_readback_write_idx = (self.adapt_readback_write_idx + 1) % 3;
        self.adapt_idx = next_idx;
        self.adapt_valid = true;
        Ok(self.adapted_auto[next_idx].srv.clone())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: group the tone curve and HDR/LUT resources")]
    fn run_tonemapping(
        &self,
        ctx: &ID3D11DeviceContext,
        hdr_srv: &ID3D11ShaderResourceView,
        active_lum_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        env: &EvaluatedEnv,
        w: f32,
        h: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        // Retail cToneMapParam (`0x140365BB0`): max_lum = 1/hdrScale when auto-exposure ON, else 4.0
        let max_lum = self.frame_max_lum;
        let hs = self.frame_hdr_scale;
        let lut_w = 1024.0f32;
        let tm_params: [[f32; 4]; 2] = [
            [
                env.tonemap_blend.clamp(0.0, 1.0),
                env.tonemap_curve_blend.clamp(0.0, 1.0),
                1.0 / max_lum,
                0.0,
            ],
            [
                0.5 / lut_w,
                1.0 - 0.5 / lut_w,
                lut_w * max_lum / (lut_w - 1.0),
                0.5 * max_lum / (lut_w - 1.0),
            ],
        ];
        write_cb(ctx, &self.cb_tonemap, cast_slice(&tm_params))?;
        write_cb(
            ctx,
            &self.cb_common_tex,
            cast_slice(&[hs, 1.0 / hs, 0.0, 0.0]),
        )?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            // 1. ToneMapLut.shcd -> 1024x1 R16G16B16A16_FLOAT LUT
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: lut_w,
                Height: 1.0,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.tonemap_lut_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_tonemap_lut, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_tonemap.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(active_lum_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 2. ToneMapping.shcd (scales by 1/hdrScale -> squares sqrt HDR -> applies LUT -> sqrt)
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_a_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_tonemapping, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_common_tex.clone()), Some(self.cb_tonemap.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[Some(hdr_srv.clone()), Some(self.tonemap_lut_srv.clone())]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn run_view_depth(
        &self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
        cam_near: f32,
        cam_far: f32,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let (hw, hh) = (
            self.targets.half_dims.0 as f32,
            self.targets.half_dims.1 as f32,
        );
        let factor = pack_view_depth_factor(cam_near, cam_far);
        write_cb(ctx, &self.cb_view_depth, cast_slice(&factor))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: hw,
                Height: hh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.VSSetShader(&self.post_vs, None);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.view_depth_rtv.clone())]), None);
            ctx.PSSetShader(&self.view_depth_ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_view_depth.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(self.dummy_depth_normal_z_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: separate bright-pass history and mip-chain compositing")]
    #[expect(clippy::too_many_lines, reason = "remediation: extract glare history, mip blur and composite passes")]
    fn run_bloom(
        &mut self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        hdr_srv: &ID3D11ShaderResourceView,
        view_pos_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        prev_proj_inv: Mat4,
        w: f32,
        h: f32,
        enable_taa: bool,
        composite_bloom: bool,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let (hw, hh) = (
            self.targets.half_dims.0 as f32,
            self.targets.half_dims.1 as f32,
        );
        let bloom_dims = self.targets.bloom_dims;
        let (bw0, bh0) = (bloom_dims[0].0 as f32, bloom_dims[0].1 as f32);
        let (bw1, bh1) = (bloom_dims[1].0 as f32, bloom_dims[1].1 as f32);
        write_cb(ctx, &self.cb_brightpass, cast_slice(&[0.009803922f32, 0.0, 0.0, 0.0]))?;

        let prev_idx = self.glare_curr;
        let next_idx = 1 - self.glare_curr;
        let prev_weight = if self.glare_history_valid && self.depth_prev_valid && enable_taa {
            0.80
        } else {
            0.0
        };
        let glare_step = [0.5 / w.max(1.0), 0.5 / h.max(1.0), 0.0, 0.0];
        let glare_src_cb = pack_glare_source_param(prev_proj_inv, prev_weight, 0.10, w, h);
        write_cb(ctx, &self.cb_glare_step, cast_slice(&glare_step))?;
        write_cb(ctx, &self.cb_glare_source, &glare_src_cb)?;

        let mk_vp = |vw: f32, vh: f32| D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: vw,
            Height: vh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[mk_vp(hw, hh)]));
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);

            // 3b. Native temporal GlareSource.shcd -> half-res linear RGB + HDR.a
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.glare_src_rtv[next_idx].clone())]),
                None,
            );
            ctx.VSSetShader(&self.glare_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_glare_step.clone())]));
            ctx.PSSetShader(&self.ps_glare_source, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare_source.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(hdr_srv.clone()),
                    Some(view_pos_srv.clone()),
                    Some(depth_prev_srv.clone()),
                    Some(velocity_srv.clone()),
                    Some(self.targets.glare_src_srv[prev_idx].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(linear_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        self.glare_curr = next_idx;
        self.glare_history_valid = true;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            // 3c. BrightPassFilterUpdate (half -> quarter bloom_a[0], threshold = 2.5/255 = 0.009803922)
            ctx.RSSetViewports(Some(&[mk_vp(bw0, bh0)]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_a_rtv[0].clone())]),
                None,
            );
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_brightpass, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_brightpass.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.glare_src_srv[next_idx].clone()),
                    Some(self.targets.view_depth_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(point_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            if !composite_bloom {
                return Ok(());
            }

            // Retail ffxiv_dx11.exe PostEffectManager::RenderGlare (PEM+0x228, active=0x5a):
            // bloom_a[0] is preserved untouched for godrays.
            // 3d. GaussBlur5x5_Linear quarter-res: bloom_a[0] -> bloom_b[0]
            let step_q = BlurStepParam {
                step: [1.0 / bw0, 1.0 / bh0],
                pad: [0.0; 2],
            };
            write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_q))?;
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_b_rtv[0].clone())]),
                None,
            );
            ctx.VSSetShader(&self.gauss5x5_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.ps_gauss5x5, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3e. DownScale2x2_Linear quarter -> eighth: bloom_b[0] -> bloom_a[1]
            ctx.RSSetViewports(Some(&[mk_vp(bw1, bh1)]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_a_rtv[1].clone())]),
                None,
            );
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_downscale2x2, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[0].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3f. GaussBlur5x5_Linear eighth-res: bloom_a[1] -> bloom_b[1]
            let step_e = BlurStepParam {
                step: [1.0 / bw1, 1.0 / bh1],
                pad: [0.0; 2],
            };
            write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_e))?;
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_b_rtv[1].clone())]),
                None,
            );
            ctx.VSSetShader(&self.gauss5x5_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.ps_gauss5x5, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3g. BloomBlur_Linear H eighth-res (2.99692x gain): bloom_b[1] -> bloom_a[1]
            let step_eh = BlurStepParam {
                step: [1.0 / bw1, 0.0],
                pad: [0.0; 2],
            };
            write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_eh))?;
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_a_rtv[1].clone())]),
                None,
            );
            ctx.VSSetShader(&self.bloom_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShader(&self.ps_bloom_blur, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3h. BloomBlur_Linear V eighth-res (2.99692x gain -> 8.9815x cumulative): bloom_a[1] -> bloom_b[1]
            let step_ev = BlurStepParam {
                step: [0.0, 1.0 / bh1],
                pad: [0.0; 2],
            };
            write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_ev))?;
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_b_rtv[1].clone())]),
                None,
            );
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[1].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3i. GlareMerge.shcd eighth -> quarter (cMergeWeight=[1.0, 0.0, 10.0, 0.0]): bloom_b[1] -> bloom_b[0]
            write_cb(
                ctx,
                &self.cb_glare_merge,
                cast_slice(&[1.0f32, 0.0, 10.0, 0.0]),
            )?;
            ctx.RSSetViewports(Some(&[mk_vp(bw0, bh0)]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_b_rtv[0].clone())]),
                None,
            );
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_glare_merge, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare_merge.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.bloom_b_srv[1].clone()),
                    Some(self.targets.bloom_b_srv[1].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3j. MergeTextures1.shcd quarter -> half (cMergeWeight=[1.0, 0.0, 0.0, 0.0]): bloom_b[0] -> glare_up
            write_cb(
                ctx,
                &self.cb_glare_merge,
                cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
            )?;
            ctx.RSSetViewports(Some(&[mk_vp(hw, hh)]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.glare_up_rtv.clone())]), None);
            ctx.PSSetShader(&self.ps_merge_tex1, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare_merge.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));

            // 3k. GlareComposite.shcd half -> full onto hdr_rtv (ONE, INV_SRC_ALPHA, cSoftFocusParam.w = 0.0)
            write_cb(ctx, &self.cb_glare, cast_slice(&[0.0f32, 0.0, 0.0, 0.0]))?;
            ctx.RSSetViewports(Some(&[mk_vp(w, h)]));
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_glare_comp, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.PSSetShader(&self.ps_glare_comp, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.glare_up_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn run_bloom_blur_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        mip: usize,
        src_srv: &ID3D11ShaderResourceView,
        dim_w: u32,
        dim_h: u32,
        linear_clamp: &ID3D11SamplerState,
    ) -> Result<()> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let (mw, mh) = (dim_w as f32, dim_h as f32);
        let step_h = BlurStepParam {
            step: [1.0 / mw, 0.0],
            pad: [0.0; 2],
        };
        write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_h))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: mw,
                Height: mh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.VSSetShader(&self.bloom_vs, None);
            ctx.PSSetShader(&self.ps_bloom_blur, None);
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_b_rtv[mip].clone())]),
                None,
            );
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        let step_v = BlurStepParam {
            step: [0.0, 1.0 / mh],
            pad: [0.0; 2],
        };
        write_cb(ctx, &self.cb_blur_step, bytemuck::bytes_of(&step_v))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.bloom_a_rtv[mip].clone())]),
                None,
            );
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_blur_step.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_b_srv[mip].clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(())
    }

    fn run_soft_focus(
        &self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        w: f32,
        h: f32,
        strength: f32,
    ) -> Result<()> {
        let sf = strength.clamp(0.0, 1.0);
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let (dim_w, dim_h) = self.targets.bloom_dims[0];
        let glare_step = [1.0 / w.max(1.0), 1.0 / h.max(1.0), 0.0, 0.0];
        let sf_param = [1.0 - 0.5 / w.max(1.0), 1.0 - 0.5 / h.max(1.0), sf, sf / 9.0];
        write_cb(ctx, &self.cb_glare_step, cast_slice(&glare_step))?;
        write_cb(ctx, &self.cb_glare, cast_slice(&sf_param))?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: dim_w as f32,
                Height: dim_h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.bloom_a_rtv[0].clone())]), None);
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.glare_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_glare_step.clone())]));
            ctx.PSSetShader(&self.ps_soft_focus, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.post_a_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        self.run_bloom_blur_pass(
            ctx,
            0,
            &self.targets.bloom_a_srv[0],
            dim_w,
            dim_h,
            linear_clamp,
        )?;

        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_a_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_glare_add, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_glare_comp, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_glare.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.bloom_a_srv[0].clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// Pass 10 `Fog_GU.shcd`: exponential height + distance LUT fog (`!env.fog_enabled` is zero-cost no-op).
    #[expect(clippy::too_many_arguments, reason = "remediation: group the volume inputs and fog composition resources")]
    pub fn run_fog_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        hdr_rtv: &ID3D11RenderTargetView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        depth_copy_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        rs_cull_none: &ID3D11RasterizerState,
        env: &EvaluatedEnv,
        cam_pos: Vec3,
        view: Mat4,
        proj: Mat4,
        cam_near: f32,
        cam_far: f32,
        _is_indoor: bool,
    ) -> Result<()> {
        if !env.fog_enabled {
            return Ok(());
        }
        let fog = &env.fog;
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let max_d = fog.fog_fade_distance.max(fog.fog_start_distance + 10.0).max(50.0);
        update_fog_lut(ctx, &self.fog_lut_tex, fog, max_d)?;

        let drs_cb: [[f32; 4]; 2] = [[1.0; 4], [1.0; 4]];
        write_cb(ctx, &self.cb_fog_drs, cast_slice(&drs_cb))?;

        let near = cam_near.max(0.01);
        let far = cam_far.max(near + 1.0);
        let proj_a = 1.0 / far;
        let proj_b = (far - near) / (near * far);
        let hs = self.frame_hdr_scale;
        let fog_param: [[f32; 4]; 8] = [
            [
                fog.fog_color[0] * hs,
                fog.fog_color[1] * hs,
                fog.fog_color[2] * hs,
                0.0,
            ],
            [
                fog.inscatter_color[0] * hs,
                fog.inscatter_color[1] * hs,
                fog.inscatter_color[2] * hs,
                1.0,
            ],
            [env.sun_dir.x, env.sun_dir.y, env.sun_dir.z, 1.0],
            [0.0, 0.0, 0.0, 0.5 / 256.0],
            [cam_pos.x, cam_pos.y, cam_pos.z, 255.0 / (256.0 * max_d)],
            [proj_a, proj_b, 1.0 / max_d, 1e-5],
            [0.0; 4],
            [0.0; 4],
        ];
        write_cb(ctx, &self.cb_fog_param, cast_slice(&fog_param))?;

        let min_trans = (1.0 - fog.fog_min_opacity).clamp(0.0, 1.0);
        let exp_fog: [[f32; 4]; 3] = [
            [
                fog.start_distance,
                fog.fog_height_falloff,
                fog.fog_density,
                fog.exp_fog_height,
            ],
            [
                min_trans,
                fog.fog_height_falloff_2,
                fog.fog_density_2,
                fog.exp_fog_height + fog.exp_fog_height_2_delta,
            ],
            [
                if fog.is_dawntrail { 1.0 } else { 0.0 },
                fog.inscatter_intensity,
                fog.inscatter_exponent,
                fog.inscatter_start,
            ],
        ];
        write_cb(ctx, &self.cb_exp_height_fog, cast_slice(&exp_fog))?;

        let c2w = (proj * view).inverse();
        let mut c2w_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut c2w_rows, 0, c2w, 4);
        write_cb(ctx, &self.cb_fog_c2w, cast_slice(&c2w_rows))?;

        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w,
                Height: h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.RSSetState(rs_cull_none);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.OMSetBlendState(&self.bs_fog_blend, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_fog_gu, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_fog_drs.clone()),
                    Some(self.cb_fog_param.clone()),
                    Some(self.cb_exp_height_fog.clone()),
                    Some(self.cb_fog_c2w.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(hdr_copy_srv.clone()),
                    Some(self.fog_lut_srv.clone()),
                    Some(self.dummy_vol_shadow_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(linear_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn run_color_filter(
        &mut self,
        ctx: &ID3D11DeviceContext,
        linear_clamp: &ID3D11SamplerState,
        env: &EvaluatedEnv,
    ) -> Result<bool> {
        if !is_color_filter_active(&env.color_filter) {
            return Ok(false);
        }
        let curve = [
            env.color_filter.black_point,
            env.color_filter.white_point,
            env.color_filter.curve_mid,
            env.color_filter.curve_s,
        ];
        if (0..4).any(|i| (curve[i] - self.last_lut_curve[i]).abs() > 1e-4) {
            self.color_lut_ring_idx = (self.color_lut_ring_idx + 1) % 3;
            let lut = generate_color_filter_lut(curve[0], curve[1], curve[2], curve[3]);
            update_a8_lut(ctx, &self.color_lut_ring[self.color_lut_ring_idx].0, &lut)?;
            self.last_lut_curve = curve;
        }
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
        let cf_cb = build_color_filter_dark_cb(&env.color_filter);
        write_cb(ctx, &self.cb_cf_mat, cast_slice(&cf_cb.main_matrix))?;
        write_cb(ctx, &self.cb_cf_dark_mat, cast_slice(&cf_cb.dark_matrix))?;
        write_cb(ctx, &self.cb_cf_lut, cast_slice(&cf_cb.lut_param))?;
        write_cb(ctx, &self.cb_cf_dark_param, cast_slice(&cf_cb.dark_param))?;
        // SAFETY: The fullscreen pass borrows live same-device views and shader handles; the slot arrays outlive each binding call.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.post_b_rtv.clone())]), None);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_color_filter, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.cb_cf_mat.clone()),
                    Some(self.cb_cf_dark_mat.clone()),
                    Some(self.cb_cf_lut.clone()),
                    Some(self.cb_cf_dark_param.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.post_a_srv.clone()),
                    Some(self.color_lut_ring[self.color_lut_ring_idx].1.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }
        Ok(true)
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: separate temporal resolve from final antialiasing")]
    #[expect(clippy::too_many_lines, reason = "remediation: separate temporal resolve and output postprocessing")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting run_taa_and_fxaa into draw stages")]
    fn run_taa_and_fxaa(
        &mut self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        depth_prev_srv: &ID3D11ShaderResourceView,
        velocity_srv: &ID3D11ShaderResourceView,
        linear_clamp: &ID3D11SamplerState,
        point_clamp: &ID3D11SamplerState,
        w: f32,
        h: f32,
        use_cf: bool,
        enable_taa: bool,
        enable_fxaa: bool,
        enable_vignette: bool,
        chromatic_aberration: f32,
    ) -> Result<PostOutputSlot> {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        let current_color_srv = if use_cf {
            &self.targets.post_b_srv
        } else {
            &self.targets.post_a_srv
        };

        let resolved_color_srv: &ID3D11ShaderResourceView = if enable_taa {
            let prev_idx = self.taa_curr;
            let next_idx = 1 - self.taa_curr;
            self.taa_curr = next_idx;
            let reset_flag = if self.taa_history_valid { 0.0f32 } else { 1.0f32 };
            let depth_prev_flag = if self.depth_prev_valid { 1.0f32 } else { 0.0f32 };
            let taa_cb: [[f32; 4]; 2] = [
                [w, h, 1.0 / w, 1.0 / h],
                [reset_flag, 0.16, 1.25, depth_prev_flag],
            ];
            write_cb(ctx, &self.cb_taa, cast_slice(&taa_cb))?;
            unsafe {
                ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.taa_rtv[next_idx].clone())]),
                    None,
                );
                ctx.VSSetShader(&self.post_vs, None);
                ctx.PSSetShader(&self.taa_ps, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_taa.clone())]));
                ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(current_color_srv.clone()),
                        Some(self.targets.taa_srv[prev_idx].clone()),
                        Some(velocity_srv.clone()),
                        Some(depth_copy_srv.clone()),
                        Some(depth_prev_srv.clone()),
                    ]),
                );
                ctx.PSSetSamplers(
                    0,
                    Some(&[Some(linear_clamp.clone()), Some(point_clamp.clone())]),
                );
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
            }
            self.taa_history_valid = true;
            &self.targets.taa_srv[next_idx]
        } else {
            self.taa_history_valid = false;
            current_color_srv
        };

        // Pick non-aliasing intermediate targets for FXAALuma -> FXAA -> View 31 ToneAdjust
        let luma_in_a = use_cf && !enable_taa;
        let (luma_dst_rtv, fxaa_input_srv, fxaa_dst_rtv, fxaa_dst_srv) = if luma_in_a {
            (
                &self.targets.post_a_rtv,
                &self.targets.post_a_srv,
                &self.targets.post_b_rtv,
                &self.targets.post_b_srv,
            )
        } else {
            (
                &self.targets.post_b_rtv,
                &self.targets.post_b_srv,
                &self.targets.post_a_rtv,
                &self.targets.post_a_srv,
            )
        };
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(luma_dst_rtv.clone())]), None);
            ctx.VSSetShader(&self.post_vs, None);
            ctx.PSSetShader(&self.ps_fxaa_luma, None);
            ctx.PSSetShaderResources(0, Some(&[Some(resolved_color_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
        }

        let tone_adjust_in_srv = if enable_fxaa {
            let res_cb: [[f32; 4]; 2] = [
                [1.0 / w, 1.0 / h, 1.0 - 0.5 / w, 1.0 - 0.5 / h],
                [0.0; 4],
            ];
            let fxaa_param: [f32; 4] = [1.0 / w, 1.0 / h, 0.25, 0.166];
            write_cb(ctx, &self.cb_fxaa_res, cast_slice(&res_cb))?;
            write_cb(ctx, &self.cb_fxaa_param, cast_slice(&fxaa_param))?;
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(fxaa_dst_rtv.clone())]), None);
                ctx.OMSetBlendState(&self.bs_rgb_only, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.VSSetShader(&self.post_vs, None);
                ctx.PSSetShader(&self.ps_fxaa, None);
                ctx.PSSetConstantBuffers(
                    0,
                    Some(&[Some(self.cb_fxaa_res.clone()), Some(self.cb_fxaa_param.clone())]),
                );
                ctx.PSSetShaderResources(0, Some(&[Some(fxaa_input_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
                ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
            fxaa_dst_srv
        } else {
            fxaa_input_srv
        };

        if enable_vignette {
            let active_rtv = if enable_fxaa {
                fxaa_dst_rtv
            } else {
                luma_dst_rtv
            };
            let vig_cb = pack_vignetting_param(w, h, 1.0);
            write_cb(ctx, &self.cb_vignette, cast_slice(&vig_cb))?;
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(active_rtv.clone())]), None);
                ctx.OMSetBlendState(&self.bs_fog_blend, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.VSSetShader(&self.vignette_vs, None);
                ctx.PSSetShader(&self.ps_vignetting, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_vignette.clone())]));
                ctx.Draw(3, 0);
                ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.OMSetRenderTargets(None, None);
            }
        }

        if chromatic_aberration > 0.001 {
            let (ca_dst_rtv, _ca_dst_srv) = if enable_fxaa {
                (luma_dst_rtv, fxaa_input_srv)
            } else {
                (fxaa_dst_rtv, fxaa_dst_srv)
            };
            let (ca0, ca1) = pack_chromatic_aberration_params(chromatic_aberration);
            write_cb(ctx, &self.cb_ca_param, &ca0)?;
            write_cb(ctx, &self.cb_ca_colors, &ca1)?;
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(ca_dst_rtv.clone())]), None);
                ctx.OMSetBlendState(&self.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
                ctx.VSSetShader(&self.post_vs, None);
                ctx.PSSetShader(&self.ps_chromatic_aberration, None);
                ctx.PSSetConstantBuffers(
                    0,
                    Some(&[Some(self.cb_ca_param.clone()), Some(self.cb_ca_colors.clone())]),
                );
                ctx.PSSetShaderResources(0, Some(&[Some(tone_adjust_in_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&empty_srvs));
                ctx.OMSetRenderTargets(None, None);
            }
        }

        let ca_in_a = if enable_fxaa { !luma_in_a } else { luma_in_a };
        let out_is_a = if chromatic_aberration > 0.001 {
            !ca_in_a
        } else {
            ca_in_a
        };
        Ok(if out_is_a {
            PostOutputSlot::PostA
        } else {
            PostOutputSlot::PostB
        })
    }
}
