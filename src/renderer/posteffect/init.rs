use super::PostEffectPipeline;
use super::cinematic::CinematicPasses;
use super::resources::{
    LumTarget, OUTPUT_LUT_PATHS, PostTargets, create_1x1_rgba16f_staging, create_1x1_rgba32f_srv,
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
    D3D11_COLOR_WRITE_ENABLE_RED, ID3D11Device, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

impl PostEffectPipeline {
    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split postprocess resource initialization by lifetime and shader stage"
    )]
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

        let ps_glare_source =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareSource.shcd")?;
        let ps_gauss5x5 = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/GaussBlur5x5_Linear.shcd",
        )?;
        let ps_downscale2x2 = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
        )?;
        let ps_merge_tex1 =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/MergeTextures1.shcd")?;
        let ps_glare_merge = load_shcd_ps(device, assets, "shader/sm5/posteffect/GlareMerge.shcd")?;
        let ps_soft_focus = load_shcd_ps(device, assets, "shader/sm5/posteffect/SoftFocus.shcd")?;
        let ps_measure_lum_init = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/MeasureLumInitial.shcd",
        )?;
        let ps_measure_lum_iter = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/MeasureLumIterative.shcd",
        )?;
        let ps_measure_lum_final =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/MeasureLumFinal.shcd")?;
        let ps_adapt_lum = load_shcd_ps(device, assets, "shader/sm5/posteffect/AdaptLum.shcd")?;
        let ps_tonemap_lut = load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapLut.shcd")?;
        let ps_tonemapping =
            load_shcd_ps(device, assets, "shader/sm5/posteffect/ToneMapping.shcd")?;
        let ps_brightpass = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/BrightPassFilterUpdate.shcd",
        )?;
        let ps_bloom_blur = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/BloomBlur_Linear.shcd",
        )?;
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
        let ps_chromatic_aberration = load_shcd_ps(
            device,
            assets,
            "shader/sm5/posteffect/ChromaticAberration.shcd",
        )?;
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
        let dummy_depth_normal_z_srv =
            create_1x1_rgba32f_srv(device, [6502.5, 6502.5, 6502.5, 1.0])?;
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
        let bs_rgb_only = create_blend(device, false, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, rgb_mask)?;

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
}
