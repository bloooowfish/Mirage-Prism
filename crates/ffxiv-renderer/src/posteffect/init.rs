use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_COLOR_WRITE_ENABLE_GREEN,
    D3D11_COLOR_WRITE_ENABLE_RED, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11Device, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

use super::PostEffectPipeline;
use super::color_lut::OUTPUT_LUT_PATHS;
use super::eye_adaptation::EyeAdaptationState;
use super::shaders::{
    BLOOM_BLUR_VS_HLSL, GAUSS_5X5_VS_HLSL, GLARE_DOWNSAMPLE_VS_HLSL, LUM_VS_HLSL, POST_VS_HLSL,
    TAA_RESOLVE_PS_HLSL, VIGNETTE_VS_HLSL,
};
use super::taa_fxaa::TemporalHistoryState;
use super::targets::{
    LumTarget, PostTargets, create_1x1_r32f_staging, create_1x1_rgba32f_srv,
    create_1x1x1_r8_3d_srv, create_dynamic_a8_lut_ring, create_dynamic_fog_lut,
    create_dynamic_rgba16f_tex, create_identity_3d_lut_16, load_output_lut_3d_srv,
};
use crate::assets::GameAssets;
use crate::assets::env::ZoneEnvironment;
use crate::renderer::d3d_helpers::{
    BlendSeparateSpec, compile_ps, compile_vs, create_blend_separate, create_disabled_ds,
    create_dynamic_cb, create_rt_target, load_shcd_ps,
};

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
            shaders,
            luminance,
            color,
            buffers,
            states,
            eye: EyeAdaptationState::default(),
            history: TemporalHistoryState::default(),
            cinematic: None,
            last_fog_lut_key: None,
            fog_drs_written: false,
            targets,
        })
    }
}

pub(super) struct PostShaders {
    pub(super) post_vs: ID3D11VertexShader,
    pub(super) bloom_vs: ID3D11VertexShader,
    pub(super) gauss5x5_vs: ID3D11VertexShader,
    pub(super) lum_vs: ID3D11VertexShader,
    pub(super) glare_vs: ID3D11VertexShader,
    pub(super) vignette_vs: ID3D11VertexShader,
    pub(super) taa_ps: ID3D11PixelShader,
    pub(super) view_depth_ps: ID3D11PixelShader,
    pub(super) ps_glare_source: ID3D11PixelShader,
    pub(super) ps_gauss5x5: ID3D11PixelShader,
    pub(super) ps_downscale2x2: ID3D11PixelShader,
    pub(super) ps_merge_tex1: ID3D11PixelShader,
    pub(super) ps_glare_merge: ID3D11PixelShader,
    pub(super) ps_soft_focus: ID3D11PixelShader,
    pub(super) ps_measure_lum_init: ID3D11PixelShader,
    pub(super) ps_measure_lum_iter: ID3D11PixelShader,
    pub(super) ps_measure_lum_final: ID3D11PixelShader,
    pub(super) ps_adapt_lum: ID3D11PixelShader,
    pub(super) ps_tonemap_lut: ID3D11PixelShader,
    pub(super) ps_tonemapping: ID3D11PixelShader,
    pub(super) ps_brightpass: ID3D11PixelShader,
    pub(super) ps_bloom_blur: ID3D11PixelShader,
    pub(super) ps_glare_comp: ID3D11PixelShader,
    pub(super) ps_color_filter: ID3D11PixelShader,
    pub(super) ps_fog_gu: ID3D11PixelShader,
    pub(super) ps_fxaa_luma: ID3D11PixelShader,
    pub(super) ps_fxaa: ID3D11PixelShader,
    pub(super) ps_vignetting: ID3D11PixelShader,
    pub(super) ps_chromatic_aberration: ID3D11PixelShader,
    pub(super) ps_tone_adjust: ID3D11PixelShader,
}

impl PostShaders {
    fn create(device: &ID3D11Device, assets: &mut GameAssets) -> Result<Self> {
        Ok(Self {
            post_vs: compile_vs(device, POST_VS_HLSL, "VSMain")?,
            bloom_vs: compile_vs(device, BLOOM_BLUR_VS_HLSL, "VSMain")?,
            gauss5x5_vs: compile_vs(device, GAUSS_5X5_VS_HLSL, "VSMain")?,
            lum_vs: compile_vs(device, LUM_VS_HLSL, "VSMain")?,
            glare_vs: compile_vs(device, GLARE_DOWNSAMPLE_VS_HLSL, "VSMain")?,
            vignette_vs: compile_vs(device, VIGNETTE_VS_HLSL, "VSMain")?,
            taa_ps: compile_ps(device, TAA_RESOLVE_PS_HLSL, "PSMain")?,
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

pub(super) struct LuminanceResources {
    pub(super) tonemap_lut_rtv: ID3D11RenderTargetView,
    pub(super) tonemap_lut_srv: ID3D11ShaderResourceView,
    pub(super) adapted_lum_tex: ID3D11Texture2D,
    pub(super) adapted_lum_srv: ID3D11ShaderResourceView,
    pub(super) lum_chain: [LumTarget; 4],
    pub(super) adapted_auto: [LumTarget; 2],
    pub(super) adapt_readback_ring: [ID3D11Texture2D; 3],
}

impl LuminanceResources {
    fn create(device: &ID3D11Device) -> Result<Self> {
        let (_, tonemap_lut_rtv, tonemap_lut_srv) =
            create_rt_target(device, 1024, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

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

pub(super) struct ColorResources {
    pub(super) color_lut_ring: [(ID3D11Texture2D, ID3D11ShaderResourceView); 3],
    pub(super) fog_lut_tex: ID3D11Texture2D,
    pub(super) fog_lut_srv: ID3D11ShaderResourceView,
    pub(super) dummy_vol_shadow_srv: ID3D11ShaderResourceView,
    pub(super) dummy_depth_normal_z_srv: ID3D11ShaderResourceView,
    pub(super) tone_adjust_luts: [ID3D11ShaderResourceView; 4],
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

pub(super) struct PostConstantBuffers {
    pub(super) cb_common_tex: ID3D11Buffer,
    pub(super) cb_lum_step: ID3D11Buffer,
    pub(super) cb_lum_mul: ID3D11Buffer,
    pub(super) cb_adapt: ID3D11Buffer,
    pub(super) cb_tonemap: ID3D11Buffer,
    pub(super) cb_tone_adjust: ID3D11Buffer,
    pub(super) cb_view_depth: ID3D11Buffer,
    pub(super) cb_glare_step: ID3D11Buffer,
    pub(super) cb_glare_source: ID3D11Buffer,
    pub(super) cb_glare_merge: ID3D11Buffer,
    pub(super) cb_brightpass: ID3D11Buffer,
    pub(super) cb_blur_step: ID3D11Buffer,
    pub(super) cb_glare: ID3D11Buffer,
    pub(super) cb_cf_mat: ID3D11Buffer,
    pub(super) cb_cf_dark_mat: ID3D11Buffer,
    pub(super) cb_cf_lut: ID3D11Buffer,
    pub(super) cb_cf_dark_param: ID3D11Buffer,
    pub(super) cb_fog_drs: ID3D11Buffer,
    pub(super) cb_fog_param: ID3D11Buffer,
    pub(super) cb_exp_height_fog: ID3D11Buffer,
    pub(super) cb_fog_c2w: ID3D11Buffer,
    pub(super) cb_taa: ID3D11Buffer,
    pub(super) cb_fxaa_res: ID3D11Buffer,
    pub(super) cb_fxaa_param: ID3D11Buffer,
    pub(super) cb_vignette: ID3D11Buffer,
    pub(super) cb_ca_param: ID3D11Buffer,
    pub(super) cb_ca_colors: ID3D11Buffer,
}

impl PostConstantBuffers {
    fn create(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            cb_common_tex: create_dynamic_cb(device, 16)?,
            cb_lum_step: create_dynamic_cb(device, 16)?,
            cb_lum_mul: create_dynamic_cb(device, 16)?,
            cb_adapt: create_dynamic_cb(device, 16)?,
            cb_tonemap: create_dynamic_cb(device, 32)?,
            cb_tone_adjust: create_dynamic_cb(device, 32)?,
            cb_view_depth: create_dynamic_cb(device, 16)?,
            cb_glare_step: create_dynamic_cb(device, 16)?,
            cb_glare_source: create_dynamic_cb(device, 96)?,
            cb_glare_merge: create_dynamic_cb(device, 16)?,
            cb_brightpass: create_dynamic_cb(device, 16)?,
            cb_blur_step: create_dynamic_cb(device, 16)?,
            cb_glare: create_dynamic_cb(device, 16)?,
            cb_cf_mat: create_dynamic_cb(device, 48)?,
            cb_cf_dark_mat: create_dynamic_cb(device, 48)?,
            cb_cf_lut: create_dynamic_cb(device, 16)?,
            cb_cf_dark_param: create_dynamic_cb(device, 16)?,
            cb_fog_drs: create_dynamic_cb(device, 32)?,
            cb_fog_param: create_dynamic_cb(device, 128)?,
            cb_exp_height_fog: create_dynamic_cb(device, 48)?,
            cb_fog_c2w: create_dynamic_cb(device, 64)?,
            cb_taa: create_dynamic_cb(device, 32)?,
            cb_fxaa_res: create_dynamic_cb(device, 32)?,
            cb_fxaa_param: create_dynamic_cb(device, 16)?,
            cb_vignette: create_dynamic_cb(device, 32)?,
            cb_ca_param: create_dynamic_cb(device, 48)?,
            cb_ca_colors: create_dynamic_cb(device, 96)?,
        })
    }
}

pub(super) struct PostStates {
    pub(super) bs_opaque: ID3D11BlendState,
    pub(super) bs_glare_add: ID3D11BlendState,
    pub(super) bs_glare_comp: ID3D11BlendState,
    pub(super) bs_fog_blend: ID3D11BlendState,
    pub(super) bs_rgb_only: ID3D11BlendState,
    pub(super) ds_disabled: ID3D11DepthStencilState,
}

impl PostStates {
    fn create(device: &ID3D11Device) -> Result<Self> {
        let all_mask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let rgb_mask = (D3D11_COLOR_WRITE_ENABLE_RED.0
            | D3D11_COLOR_WRITE_ENABLE_GREEN.0
            | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8;
        let bs_opaque = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: false,
                src_blend: D3D11_BLEND_ONE,
                dest_blend: D3D11_BLEND_ZERO,
                src_blend_alpha: D3D11_BLEND_ONE,
                dest_blend_alpha: D3D11_BLEND_ZERO,
                write_mask: all_mask,
            },
        )?;
        let bs_glare_add = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: true,
                src_blend: D3D11_BLEND_SRC_ALPHA,
                dest_blend: D3D11_BLEND_ONE,
                src_blend_alpha: D3D11_BLEND_ZERO,
                dest_blend_alpha: D3D11_BLEND_ONE,
                write_mask: all_mask,
            },
        )?;
        let bs_glare_comp = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: true,
                src_blend: D3D11_BLEND_ONE,
                dest_blend: D3D11_BLEND_INV_SRC_ALPHA,
                src_blend_alpha: D3D11_BLEND_ZERO,
                dest_blend_alpha: D3D11_BLEND_ONE,
                write_mask: rgb_mask,
            },
        )?;
        let bs_fog_blend = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: true,
                src_blend: D3D11_BLEND_SRC_ALPHA,
                dest_blend: D3D11_BLEND_INV_SRC_ALPHA,
                src_blend_alpha: D3D11_BLEND_ZERO,
                dest_blend_alpha: D3D11_BLEND_ONE,
                write_mask: rgb_mask,
            },
        )?;
        let bs_rgb_only = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: false,
                src_blend: D3D11_BLEND_ONE,
                dest_blend: D3D11_BLEND_ZERO,
                src_blend_alpha: D3D11_BLEND_ONE,
                dest_blend_alpha: D3D11_BLEND_ZERO,
                write_mask: rgb_mask,
            },
        )?;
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
