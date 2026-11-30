use super::PostEffectPipeline;
use super::resources::{
    LumTarget, OUTPUT_LUT_PATHS, PostTargets, create_1x1_r32f_staging, create_1x1_rgba32f_srv,
    create_1x1x1_r8_3d_srv, create_blend, create_blend_separate, create_disabled_ds, create_dyn_cb,
    create_dynamic_a8_lut_ring, create_dynamic_fog_lut, create_dynamic_rgba16f_tex,
    create_identity_3d_lut_16, create_ps, create_rt, create_vs, load_output_lut_3d_srv,
    load_shcd_ps,
};
use super::shaders::{
    BLOOM_BLUR_VS_HLSL, GAUSS_5X5_VS_HLSL, GLARE_DOWNSAMPLE_VS_HLSL, LUM_VS_HLSL, POST_VS_HLSL,
    TAA_RESOLVE_PS_HLSL, VIGNETTE_VS_HLSL,
};
use crate::assets::GameAssets;
use crate::assets::env::ZoneEnvironment;
use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_COLOR_WRITE_ENABLE_GREEN,
    D3D11_COLOR_WRITE_ENABLE_RED, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11Device, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

impl PostEffectPipeline {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        _env: &ZoneEnvironment,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let shaders = PostShaders::create(device, assets)?;
        let luminance = LuminanceResources::create(device)?;
        let color = ColorResources::create(device, assets)?;
        let fast_sqpack = assets.fast_sqpack();

        let buffers = PostConstantBuffers::create(device)?;
        let states = PostStates::create(device)?;
        let targets = PostTargets::new(device, width, height)?;

        Ok(Self {
            device: device.clone(),
            fast_sqpack,
            post_vs: shaders.post_vs,
            bloom_vs: shaders.bloom_vs,
            gauss5x5_vs: shaders.gauss5x5_vs,
            lum_vs: shaders.lum_vs,
            glare_vs: shaders.glare_vs,
            vignette_vs: shaders.vignette_vs,
            taa_ps: shaders.taa_ps,
            view_depth_ps: shaders.view_depth_ps,
            ps_glare_source: shaders.ps_glare_source,
            ps_gauss5x5: shaders.ps_gauss5x5,
            ps_downscale2x2: shaders.ps_downscale2x2,
            ps_merge_tex1: shaders.ps_merge_tex1,
            ps_glare_merge: shaders.ps_glare_merge,
            ps_soft_focus: shaders.ps_soft_focus,
            ps_measure_lum_init: shaders.ps_measure_lum_init,
            ps_measure_lum_iter: shaders.ps_measure_lum_iter,
            ps_measure_lum_final: shaders.ps_measure_lum_final,
            ps_adapt_lum: shaders.ps_adapt_lum,
            ps_tonemap_lut: shaders.ps_tonemap_lut,
            ps_tonemapping: shaders.ps_tonemapping,
            ps_brightpass: shaders.ps_brightpass,
            ps_bloom_blur: shaders.ps_bloom_blur,
            ps_glare_comp: shaders.ps_glare_comp,
            ps_color_filter: shaders.ps_color_filter,
            ps_fog_gu: shaders.ps_fog_gu,
            ps_fxaa_luma: shaders.ps_fxaa_luma,
            ps_fxaa: shaders.ps_fxaa,
            ps_vignetting: shaders.ps_vignetting,
            ps_chromatic_aberration: shaders.ps_chromatic_aberration,
            ps_tone_adjust: shaders.ps_tone_adjust,
            tonemap_lut_rtv: luminance.tonemap_lut_rtv,
            tonemap_lut_srv: luminance.tonemap_lut_srv,
            adapted_lum_tex: luminance.adapted_lum_tex,
            adapted_lum_srv: luminance.adapted_lum_srv,
            lum_chain: luminance.lum_chain,
            adapted_auto: luminance.adapted_auto,
            adapt_readback_ring: luminance.adapt_readback_ring,
            adapt_readback_pending: [false; 3],
            adapt_readback_write_idx: 0,
            hdr_lum_ema: 1.0,
            hdr_lum_ema_valid: false,
            frame_hdr_scale: 1.0,
            frame_max_lum: 4.0,
            adapt_idx: 0,
            adapt_valid: false,
            color_lut_ring: color.color_lut_ring,
            color_lut_ring_idx: 0,
            last_lut_curve: [0.0, 1.0, 0.0, 0.0],
            fog_lut_tex: color.fog_lut_tex,
            fog_lut_srv: color.fog_lut_srv,
            dummy_vol_shadow_srv: color.dummy_vol_shadow_srv,
            dummy_depth_normal_z_srv: color.dummy_depth_normal_z_srv,
            tone_adjust_luts: color.tone_adjust_luts,
            cinematic: None,
            cb_common_tex: buffers.cb_common_tex,
            cb_lum_step: buffers.cb_lum_step,
            cb_lum_mul: buffers.cb_lum_mul,
            cb_adapt: buffers.cb_adapt,
            cb_tonemap: buffers.cb_tonemap,
            cb_tone_adjust: buffers.cb_tone_adjust,
            cb_view_depth: buffers.cb_view_depth,
            cb_glare_step: buffers.cb_glare_step,
            cb_glare_source: buffers.cb_glare_source,
            cb_glare_merge: buffers.cb_glare_merge,
            cb_brightpass: buffers.cb_brightpass,
            cb_blur_step: buffers.cb_blur_step,
            cb_glare: buffers.cb_glare,
            cb_cf_mat: buffers.cb_cf_mat,
            cb_cf_dark_mat: buffers.cb_cf_dark_mat,
            cb_cf_lut: buffers.cb_cf_lut,
            cb_cf_dark_param: buffers.cb_cf_dark_param,
            cb_fog_drs: buffers.cb_fog_drs,
            cb_fog_param: buffers.cb_fog_param,
            cb_exp_height_fog: buffers.cb_exp_height_fog,
            cb_fog_c2w: buffers.cb_fog_c2w,
            cb_taa: buffers.cb_taa,
            cb_fxaa_res: buffers.cb_fxaa_res,
            cb_fxaa_param: buffers.cb_fxaa_param,
            cb_vignette: buffers.cb_vignette,
            cb_ca_param: buffers.cb_ca_param,
            cb_ca_colors: buffers.cb_ca_colors,
            bs_opaque: states.bs_opaque,
            bs_glare_add: states.bs_glare_add,
            bs_glare_comp: states.bs_glare_comp,
            bs_fog_blend: states.bs_fog_blend,
            bs_rgb_only: states.bs_rgb_only,
            ds_disabled: states.ds_disabled,
            last_exposure_lum: -1.0,
            glare_curr: 0,
            glare_history_valid: false,
            depth_prev_valid: false,
            taa_curr: 0,
            taa_history_valid: false,
            targets,
        })
    }
}

struct PostShaders {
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
}

impl PostShaders {
    fn create(device: &ID3D11Device, assets: &mut GameAssets) -> Result<Self> {
        Ok(Self {
            post_vs: create_vs(device, POST_VS_HLSL, "VSMain")?,
            bloom_vs: create_vs(device, BLOOM_BLUR_VS_HLSL, "VSMain")?,
            gauss5x5_vs: create_vs(device, GAUSS_5X5_VS_HLSL, "VSMain")?,
            lum_vs: create_vs(device, LUM_VS_HLSL, "VSMain")?,
            glare_vs: create_vs(device, GLARE_DOWNSAMPLE_VS_HLSL, "VSMain")?,
            vignette_vs: create_vs(device, VIGNETTE_VS_HLSL, "VSMain")?,
            taa_ps: create_ps(device, TAA_RESOLVE_PS_HLSL, "PSMain")?,
            view_depth_ps: load_shcd_ps(device, assets, "shader/sm5/posteffect/ViewDepth.shcd")?,
            ps_glare_source: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/GlareSource.shcd",
            )?,
            ps_gauss5x5: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/GaussBlur5x5_Linear.shcd",
            )?,
            ps_downscale2x2: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
            )?,
            ps_merge_tex1: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/MergeTextures1.shcd",
            )?,
            ps_glare_merge: load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareMerge.shcd")?,
            ps_soft_focus: load_shcd_ps(device, assets, "shader/sm5/posteffect/SoftFocus.shcd")?,
            ps_measure_lum_init: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/MeasureLumInitial.shcd",
            )?,
            ps_measure_lum_iter: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/MeasureLumIterative.shcd",
            )?,
            ps_measure_lum_final: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/MeasureLumFinal.shcd",
            )?,
            ps_adapt_lum: load_shcd_ps(device, assets, "shader/sm5/posteffect/AdaptLum.shcd")?,
            ps_tonemap_lut: load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapLut.shcd")?,
            ps_tonemapping: load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapping.shcd")?,
            ps_brightpass: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/BrightPassFilterUpdate.shcd",
            )?,
            ps_bloom_blur: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/BloomBlur_Linear.shcd",
            )?,
            ps_glare_comp: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/GlareComposite.shcd",
            )?,
            ps_color_filter: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/ColorFilter_DarkBlend.shcd",
            )?,
            ps_fog_gu: load_shcd_ps(device, assets, "shader/sm5/posteffect/Fog_GU.shcd")?,
            ps_fxaa_luma: load_shcd_ps(device, assets, "shader/sm5/posteffect/FXAALuma.shcd")?,
            ps_fxaa: load_shcd_ps(device, assets, "shader/sm5/posteffect/FXAA.shcd")?,
            ps_vignetting: load_shcd_ps(device, assets, "shader/sm5/posteffect/Vignetting.shcd")?,
            ps_chromatic_aberration: load_shcd_ps(
                device,
                assets,
                "shader/sm5/posteffect/ChromaticAberration.shcd",
            )?,
            ps_tone_adjust: load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneAdjust.shcd")?,
        })
    }
}

struct LuminanceResources {
    tonemap_lut_rtv: ID3D11RenderTargetView,
    tonemap_lut_srv: ID3D11ShaderResourceView,
    adapted_lum_tex: ID3D11Texture2D,
    adapted_lum_srv: ID3D11ShaderResourceView,
    lum_chain: [LumTarget; 4],
    adapted_auto: [LumTarget; 2],
    adapt_readback_ring: [ID3D11Texture2D; 3],
}

impl LuminanceResources {
    fn create(device: &ID3D11Device) -> Result<Self> {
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
            create_1x1_r32f_staging(device)?,
            create_1x1_r32f_staging(device)?,
            create_1x1_r32f_staging(device)?,
        ];
        Ok(Self {
            tonemap_lut_rtv,
            tonemap_lut_srv,
            adapted_lum_tex,
            adapted_lum_srv,
            lum_chain,
            adapted_auto,
            adapt_readback_ring,
        })
    }
}

struct ColorResources {
    color_lut_ring: [(ID3D11Texture2D, ID3D11ShaderResourceView); 3],
    fog_lut_tex: ID3D11Texture2D,
    fog_lut_srv: ID3D11ShaderResourceView,
    dummy_vol_shadow_srv: ID3D11ShaderResourceView,
    dummy_depth_normal_z_srv: ID3D11ShaderResourceView,
    tone_adjust_luts: [ID3D11ShaderResourceView; 4],
}

impl ColorResources {
    fn create(device: &ID3D11Device, assets: &mut GameAssets) -> Result<Self> {
        let color_lut_ring = create_dynamic_a8_lut_ring(device)?;
        let (fog_lut_tex, fog_lut_srv) = create_dynamic_fog_lut(device)?;
        let dummy_vol_shadow_srv = create_1x1x1_r8_3d_srv(device, 255)?;
        let dummy_depth_normal_z_srv =
            create_1x1_rgba32f_srv(device, [6502.5, 6502.5, 6502.5, 1.0])?;
        let identity_lut = create_identity_3d_lut_16(device)?;
        let load_lut_or_id = |assets: &mut GameAssets, path: &str| -> ID3D11ShaderResourceView {
            match load_output_lut_3d_srv(device, assets, path) {
                Ok(srv) => srv,
                Err(err) => {
                    tracing::warn!(target: "mirage_prism::renderer::d3d11",
                        error_kind = crate::diag::classify_core_error(&err), "Using identity colour lookup table");
                    identity_lut.clone()
                }
            }
        };
        let lut_d = load_lut_or_id(assets, OUTPUT_LUT_PATHS[0]);
        let lut_p = load_lut_or_id(assets, OUTPUT_LUT_PATHS[1]);
        let lut_t = load_lut_or_id(assets, OUTPUT_LUT_PATHS[2]);
        let tone_adjust_luts = [identity_lut, lut_d, lut_p, lut_t];
        Ok(Self {
            color_lut_ring,
            fog_lut_tex,
            fog_lut_srv,
            dummy_vol_shadow_srv,
            dummy_depth_normal_z_srv,
            tone_adjust_luts,
        })
    }
}

struct PostConstantBuffers {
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
}

impl PostConstantBuffers {
    fn create(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            cb_common_tex: create_dyn_cb(device, 16)?,
            cb_lum_step: create_dyn_cb(device, 16)?,
            cb_lum_mul: create_dyn_cb(device, 16)?,
            cb_adapt: create_dyn_cb(device, 16)?,
            cb_tonemap: create_dyn_cb(device, 32)?,
            cb_tone_adjust: create_dyn_cb(device, 32)?,
            cb_view_depth: create_dyn_cb(device, 16)?,
            cb_glare_step: create_dyn_cb(device, 16)?,
            cb_glare_source: create_dyn_cb(device, 96)?,
            cb_glare_merge: create_dyn_cb(device, 16)?,
            cb_brightpass: create_dyn_cb(device, 16)?,
            cb_blur_step: create_dyn_cb(device, 16)?,
            cb_glare: create_dyn_cb(device, 16)?,
            cb_cf_mat: create_dyn_cb(device, 48)?,
            cb_cf_dark_mat: create_dyn_cb(device, 48)?,
            cb_cf_lut: create_dyn_cb(device, 16)?,
            cb_cf_dark_param: create_dyn_cb(device, 16)?,
            cb_fog_drs: create_dyn_cb(device, 32)?,
            cb_fog_param: create_dyn_cb(device, 128)?,
            cb_exp_height_fog: create_dyn_cb(device, 48)?,
            cb_fog_c2w: create_dyn_cb(device, 64)?,
            cb_taa: create_dyn_cb(device, 32)?,
            cb_fxaa_res: create_dyn_cb(device, 32)?,
            cb_fxaa_param: create_dyn_cb(device, 16)?,
            cb_vignette: create_dyn_cb(device, 32)?,
            cb_ca_param: create_dyn_cb(device, 48)?,
            cb_ca_colors: create_dyn_cb(device, 96)?,
        })
    }
}

struct PostStates {
    bs_opaque: ID3D11BlendState,
    bs_glare_add: ID3D11BlendState,
    bs_glare_comp: ID3D11BlendState,
    bs_fog_blend: ID3D11BlendState,
    bs_rgb_only: ID3D11BlendState,
    ds_disabled: ID3D11DepthStencilState,
}

impl PostStates {
    fn create(device: &ID3D11Device) -> Result<Self> {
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
        let rgb_mask = (D3D11_COLOR_WRITE_ENABLE_RED.0
            | D3D11_COLOR_WRITE_ENABLE_GREEN.0
            | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8;
        let bs_glare_comp = create_blend_separate(
            device,
            true,
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
            rgb_mask,
        )?;
        let bs_fog_blend = create_blend_separate(
            device,
            true,
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
            rgb_mask,
        )?;
        let bs_rgb_only = create_blend(device, false, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, rgb_mask)?;

        let ds_disabled = create_disabled_ds(device)?;
        Ok(Self {
            bs_opaque,
            bs_glare_add,
            bs_glare_comp,
            bs_fog_blend,
            bs_rgb_only,
            ds_disabled,
        })
    }
}
