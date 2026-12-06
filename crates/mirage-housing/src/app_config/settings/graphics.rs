use serde::{Deserialize, Serialize};

use crate::i18n::UiLanguage;
use crate::scene::render_types::{
    GlareQuality, GtaoQuality, OutputLutMode, RenderOptions, ShadowCascades, ShadowLightLimit,
    ShadowResolution, ShadowSoftness, SsrQuality, TextureAnisotropy,
};

const MIN_SGB_ANIM_SPEED: f32 = 0.0;
const MAX_SGB_ANIM_SPEED: f32 = 3.0;
const MIN_GAMMA_POWER: f32 = 0.8;
const MAX_GAMMA_POWER: f32 = 1.2;

macro_rules! string_enum_serde {
    ($mod_name:ident, $ty:path, { $($variant:ident => $str_val:literal),+ $(,)? }) => {
        mod $mod_name {
            use serde::{Deserialize, Deserializer, Serializer};
            use $ty as EnumTy;

            pub fn serialize<S: Serializer>(val: &EnumTy, s: S) -> Result<S::Ok, S::Error> {
                let tag = match val {
                    $(EnumTy::$variant => $str_val,)+
                };
                s.serialize_str(tag)
            }

            pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<EnumTy, D::Error> {
                let raw = String::deserialize(d)?;
                Ok(match raw.to_ascii_lowercase().as_str() {
                    $($str_val => EnumTy::$variant,)+
                    _ => EnumTy::default(),
                })
            }
        }
    };
}

string_enum_serde!(gtao_quality_serde, crate::scene::render_types::GtaoQuality, {
    High => "high",
    Medium => "medium",
    Off => "off",
});

string_enum_serde!(ssr_quality_serde, crate::scene::render_types::SsrQuality, {
    Off => "off",
    Low => "low",
    High => "high",
});

string_enum_serde!(shadow_softness_serde, crate::scene::render_types::ShadowSoftness, {
    Weak => "weak",
    Strong => "strong",
    Strongest => "strongest",
});

string_enum_serde!(shadow_resolution_serde, crate::scene::render_types::ShadowResolution, {
    Low => "low",
    Normal => "normal",
    High => "high",
});

string_enum_serde!(shadow_cascades_serde, crate::scene::render_types::ShadowCascades, {
    Off => "off",
    Normal => "normal",
    Best => "best",
});

string_enum_serde!(shadow_light_limit_serde, crate::scene::render_types::ShadowLightLimit, {
    Low => "low",
    Normal => "normal",
    Maximum => "maximum",
});

string_enum_serde!(glare_quality_serde, crate::scene::render_types::GlareQuality, {
    Off => "off",
    Normal => "normal",
    High => "high",
});

string_enum_serde!(texture_anisotropy_serde, crate::scene::render_types::TextureAnisotropy, {
    X4 => "x4",
    X8 => "x8",
    X16 => "x16",
});

string_enum_serde!(output_lut_mode_serde, crate::scene::render_types::OutputLutMode, {
    Off => "off",
    Deuteranopia => "deuteranopia",
    Protanopia => "protanopia",
    Tritanopia => "tritanopia",
});

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsSettings {
    pub show_furniture: bool,
    pub enable_point_lights: bool,
    pub enable_omni_shadows: bool,
    pub enable_shadows: bool,
    #[serde(with = "shadow_softness_serde")]
    pub shadow_softness: ShadowSoftness,
    #[serde(with = "shadow_resolution_serde")]
    pub shadow_resolution: ShadowResolution,
    #[serde(with = "shadow_cascades_serde")]
    pub shadow_cascades: ShadowCascades,
    #[serde(with = "shadow_light_limit_serde")]
    pub shadow_light_limit: ShadowLightLimit,
    pub enable_gtao: bool,
    #[serde(with = "gtao_quality_serde")]
    pub gtao_quality: GtaoQuality,
    #[serde(with = "ssr_quality_serde")]
    pub ssr_quality: SsrQuality,
    pub enable_taa: bool,
    pub enable_fxaa: bool,
    pub enable_bloom: bool,
    #[serde(with = "glare_quality_serde")]
    pub glare_quality: GlareQuality,
    #[serde(with = "texture_anisotropy_serde")]
    pub texture_anisotropy: TextureAnisotropy,
    pub enable_housing_ssao: bool,
    pub enable_wet_surfaces: bool,
    pub enable_vignette: bool,
    pub enable_dof: bool,
    pub enable_godrays: bool,
    pub gamma: f32,
    #[serde(with = "output_lut_mode_serde")]
    pub output_lut_mode: OutputLutMode,
    pub output_lut_strength: f32,
    pub enable_vfx: bool,
    pub enable_lightshafts: bool,
    pub enable_sgb_anim: bool,
    pub sgb_anim_speed: f32,
    pub enable_light_flicker: bool,
    pub legacy_vfx_hlsl: bool,
}

impl Default for GraphicsSettings {
    fn default() -> Self {
        Self::from_render_options(&RenderOptions::default())
    }
}

/// Retail FFXIV Dawntrail graphics quality presets matching client `Addon` presets (`4060`, `16300..16311`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsPreset {
    Maximum,
    HighDesktop,
    HighLaptop,
    StandardDesktop,
    StandardLaptop,
}

impl GraphicsPreset {
    pub const ALL: [Self; 5] = [
        Self::Maximum,
        Self::HighDesktop,
        Self::HighLaptop,
        Self::StandardDesktop,
        Self::StandardLaptop,
    ];

    pub fn label(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::Maximum => "settings.graphics_preset.maximum",
            Self::HighDesktop => "settings.graphics_preset.high_desktop",
            Self::HighLaptop => "settings.graphics_preset.high_laptop",
            Self::StandardDesktop => "settings.graphics_preset.standard_desktop",
            Self::StandardLaptop => "settings.graphics_preset.standard_laptop",
        };
        lang.t(key)
    }

    pub fn description(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::Maximum => "settings.graphics_preset.maximum_desc",
            Self::HighDesktop => "settings.graphics_preset.high_desktop_desc",
            Self::HighLaptop => "settings.graphics_preset.high_laptop_desc",
            Self::StandardDesktop => "settings.graphics_preset.standard_desktop_desc",
            Self::StandardLaptop => "settings.graphics_preset.standard_laptop_desc",
        };
        lang.t(key)
    }

    pub fn custom_label(lang: UiLanguage) -> &'static str {
        lang.t("settings.graphics_preset.custom")
    }

    pub fn custom_description(lang: UiLanguage) -> &'static str {
        lang.t("settings.graphics_preset.custom_desc")
    }

    /// Exact retail `SystemGraphicPreset` Row 2 (`ClientPlatform == 3` Windows DX11) mapping,
    /// except `dof` stays off across presets because Mirage Prism renders live editor viewports
    /// rather than retail cutscene/gpose-only DoF.
    ///
    /// Note: Presets intentionally leave `gamma`, `output_lut_mode`, and `output_lut_strength`
    /// untouched, matching the retail client's preset apply behavior.
    fn target_profile(self) -> PresetProfile {
        match self {
            Self::Maximum => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                shadow_softness: ShadowSoftness::Strongest,
                shadow_resolution: ShadowResolution::High,
                shadow_cascades: ShadowCascades::Best,
                shadow_light_limit: ShadowLightLimit::Normal,
                gtao: true,
                gtao_quality: GtaoQuality::High,
                ssr: SsrQuality::High,
                taa: true,
                fxaa: false,
                bloom: true,
                glare: GlareQuality::High,
                anisotropy: TextureAnisotropy::X16,
                housing_ssao: true,
                wet_surfaces: true,
                vignette: true,
                dof: false,
                godrays: true,
                lightshafts: true,
                vfx: true,
                sgb_anim: true,
            },
            Self::HighDesktop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                shadow_softness: ShadowSoftness::Strong,
                shadow_resolution: ShadowResolution::High,
                shadow_cascades: ShadowCascades::Best,
                shadow_light_limit: ShadowLightLimit::Normal,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::High,
                taa: true,
                fxaa: false,
                bloom: true,
                glare: GlareQuality::High,
                anisotropy: TextureAnisotropy::X8,
                housing_ssao: true,
                wet_surfaces: true,
                vignette: true,
                dof: false,
                godrays: true,
                lightshafts: true,
                vfx: true,
                sgb_anim: true,
            },
            Self::HighLaptop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                shadow_softness: ShadowSoftness::Weak,
                shadow_resolution: ShadowResolution::High,
                shadow_cascades: ShadowCascades::Best,
                shadow_light_limit: ShadowLightLimit::Normal,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: true,
                bloom: true,
                glare: GlareQuality::High,
                anisotropy: TextureAnisotropy::X8,
                housing_ssao: true,
                wet_surfaces: true,
                vignette: true,
                dof: false,
                godrays: true,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
            Self::StandardDesktop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                shadow_softness: ShadowSoftness::Weak,
                shadow_resolution: ShadowResolution::Normal,
                shadow_cascades: ShadowCascades::Normal,
                shadow_light_limit: ShadowLightLimit::Low,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: true,
                bloom: true,
                glare: GlareQuality::Normal,
                anisotropy: TextureAnisotropy::X4,
                housing_ssao: true,
                wet_surfaces: true,
                vignette: false,
                dof: false,
                godrays: false,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
            Self::StandardLaptop => PresetProfile {
                point_lights: true,
                shadows: true,
                omni_shadows: true,
                shadow_softness: ShadowSoftness::Weak,
                shadow_resolution: ShadowResolution::Low,
                shadow_cascades: ShadowCascades::Off,
                shadow_light_limit: ShadowLightLimit::Low,
                gtao: true,
                gtao_quality: GtaoQuality::Medium,
                ssr: SsrQuality::Off,
                taa: false,
                fxaa: false,
                bloom: true,
                glare: GlareQuality::Normal,
                anisotropy: TextureAnisotropy::X4,
                housing_ssao: true,
                wet_surfaces: false,
                vignette: false,
                dof: false,
                godrays: false,
                lightshafts: false,
                vfx: true,
                sgb_anim: true,
            },
        }
    }

    pub fn apply_to_render_options(self, opts: &mut RenderOptions, lock_housing_ssao: bool) {
        let p = self.target_profile();
        opts.scene.enable_point_lights = p.point_lights;
        opts.shadow.enabled = p.shadows;
        opts.shadow.omni_enabled = p.omni_shadows;
        opts.shadow.softness = p.shadow_softness;
        opts.shadow.resolution = p.shadow_resolution;
        opts.shadow.cascades = p.shadow_cascades;
        opts.shadow.light_limit = p.shadow_light_limit;
        opts.postfx.enable_gtao = p.gtao;
        opts.postfx.gtao_quality = p.gtao_quality;
        opts.postfx.ssr_quality = p.ssr;
        opts.postfx.enable_taa = p.taa;
        opts.postfx.enable_fxaa = p.fxaa;
        opts.postfx.enable_bloom = p.bloom;
        opts.postfx.glare_quality = p.glare;
        opts.scene.texture_anisotropy = p.anisotropy;
        if !lock_housing_ssao {
            opts.postfx.enable_housing_ssao = p.housing_ssao;
        }
        opts.atmosphere.enable_wet_surfaces = p.wet_surfaces;
        opts.postfx.enable_vignette = p.vignette;
        opts.postfx.enable_dof = p.dof;
        opts.postfx.enable_godrays = p.godrays;
        opts.scene.enable_lightshafts = p.lightshafts;
        opts.scene.enable_vfx = p.vfx;
        opts.scene.enable_sgb_anim = p.sgb_anim;
    }

    pub fn apply_to_settings(self, g: &mut GraphicsSettings) {
        let p = self.target_profile();
        g.enable_point_lights = p.point_lights;
        g.enable_shadows = p.shadows;
        g.enable_omni_shadows = p.omni_shadows;
        g.shadow_softness = p.shadow_softness;
        g.shadow_resolution = p.shadow_resolution;
        g.shadow_cascades = p.shadow_cascades;
        g.shadow_light_limit = p.shadow_light_limit;
        g.enable_gtao = p.gtao;
        g.gtao_quality = p.gtao_quality;
        g.ssr_quality = p.ssr;
        g.enable_taa = p.taa;
        g.enable_fxaa = p.fxaa;
        g.enable_bloom = p.bloom;
        g.glare_quality = p.glare;
        g.texture_anisotropy = p.anisotropy;
        g.enable_housing_ssao = p.housing_ssao;
        g.enable_wet_surfaces = p.wet_surfaces;
        g.enable_vignette = p.vignette;
        g.enable_dof = p.dof;
        g.enable_godrays = p.godrays;
        g.enable_lightshafts = p.lightshafts;
        g.enable_vfx = p.vfx;
        g.enable_sgb_anim = p.sgb_anim;
    }

    pub fn detect(opts: &RenderOptions) -> Option<Self> {
        Self::ALL.into_iter().find(|&preset| {
            let p = preset.target_profile();
            let gtao_quality_matches = !p.gtao || opts.postfx.gtao_quality == p.gtao_quality;
            opts.scene.enable_point_lights == p.point_lights
                && opts.shadow.enabled == p.shadows
                && opts.shadow.omni_enabled == p.omni_shadows
                && opts.shadow.softness == p.shadow_softness
                && opts.shadow.resolution == p.shadow_resolution
                && opts.shadow.cascades == p.shadow_cascades
                && opts.shadow.light_limit == p.shadow_light_limit
                && opts.postfx.enable_gtao == p.gtao
                && gtao_quality_matches
                && opts.postfx.ssr_quality == p.ssr
                && opts.postfx.enable_taa == p.taa
                && opts.postfx.enable_fxaa == p.fxaa
                && opts.postfx.enable_bloom == p.bloom
                && opts.postfx.glare_quality == p.glare
                && opts.scene.texture_anisotropy == p.anisotropy
                && opts.postfx.enable_housing_ssao == p.housing_ssao
                && opts.atmosphere.enable_wet_surfaces == p.wet_surfaces
                && opts.postfx.enable_vignette == p.vignette
                && opts.postfx.enable_dof == p.dof
                && opts.postfx.enable_godrays == p.godrays
                && opts.scene.enable_lightshafts == p.lightshafts
                && opts.scene.enable_vfx == p.vfx
                && opts.scene.enable_sgb_anim == p.sgb_anim
        })
    }

    pub fn detect_settings(g: &GraphicsSettings) -> Option<Self> {
        let mut opts = RenderOptions::default();
        g.apply_to_render_options(&mut opts);
        Self::detect(&opts)
    }
}

#[derive(Clone, Copy)]
struct PresetProfile {
    point_lights: bool,
    shadows: bool,
    omni_shadows: bool,
    shadow_softness: ShadowSoftness,
    shadow_resolution: ShadowResolution,
    shadow_cascades: ShadowCascades,
    shadow_light_limit: ShadowLightLimit,
    gtao: bool,
    gtao_quality: GtaoQuality,
    ssr: SsrQuality,
    taa: bool,
    fxaa: bool,
    bloom: bool,
    glare: GlareQuality,
    anisotropy: TextureAnisotropy,
    housing_ssao: bool,
    wet_surfaces: bool,
    vignette: bool,
    dof: bool,
    godrays: bool,
    lightshafts: bool,
    vfx: bool,
    sgb_anim: bool,
}

impl GraphicsSettings {
    pub fn from_render_options(opts: &RenderOptions) -> Self {
        Self {
            show_furniture: opts.scene.show_furniture,
            enable_point_lights: opts.scene.enable_point_lights,
            enable_omni_shadows: opts.shadow.omni_enabled,
            enable_shadows: opts.shadow.enabled,
            shadow_softness: opts.shadow.softness,
            shadow_resolution: opts.shadow.resolution,
            shadow_cascades: opts.shadow.cascades,
            shadow_light_limit: opts.shadow.light_limit,
            enable_gtao: opts.postfx.enable_gtao,
            gtao_quality: opts.postfx.gtao_quality,
            ssr_quality: opts.postfx.ssr_quality,
            enable_taa: opts.postfx.enable_taa,
            enable_fxaa: opts.postfx.enable_fxaa,
            enable_bloom: opts.postfx.enable_bloom,
            glare_quality: opts.postfx.glare_quality,
            texture_anisotropy: opts.scene.texture_anisotropy,
            enable_housing_ssao: opts.postfx.enable_housing_ssao,
            enable_wet_surfaces: opts.atmosphere.enable_wet_surfaces,
            enable_vignette: opts.postfx.enable_vignette,
            enable_dof: opts.postfx.enable_dof,
            enable_godrays: opts.postfx.enable_godrays,
            gamma: opts.postfx.gamma,
            output_lut_mode: opts.postfx.output_lut_mode,
            output_lut_strength: opts.postfx.output_lut_strength,
            enable_vfx: opts.scene.enable_vfx,
            enable_lightshafts: opts.scene.enable_lightshafts,
            enable_sgb_anim: opts.scene.enable_sgb_anim,
            sgb_anim_speed: opts.scene.sgb_anim_speed,
            enable_light_flicker: opts.scene.enable_light_flicker,
            legacy_vfx_hlsl: opts.scene.legacy_vfx_hlsl,
        }
        .sanitized()
    }

    pub fn apply_to_render_options(&self, opts: &mut RenderOptions) {
        let clean = self.sanitized();
        opts.scene.show_furniture = clean.show_furniture;
        opts.scene.enable_point_lights = clean.enable_point_lights;
        opts.shadow.omni_enabled = clean.enable_omni_shadows;
        opts.shadow.enabled = clean.enable_shadows;
        opts.shadow.softness = clean.shadow_softness;
        opts.shadow.resolution = clean.shadow_resolution;
        opts.shadow.cascades = clean.shadow_cascades;
        opts.shadow.light_limit = clean.shadow_light_limit;
        opts.postfx.enable_gtao = clean.enable_gtao;
        opts.postfx.gtao_quality = clean.gtao_quality;
        opts.postfx.ssr_quality = clean.ssr_quality;
        opts.postfx.enable_taa = clean.enable_taa;
        opts.postfx.enable_fxaa = clean.enable_fxaa;
        opts.postfx.enable_bloom = clean.enable_bloom;
        opts.postfx.glare_quality = clean.glare_quality;
        opts.scene.texture_anisotropy = clean.texture_anisotropy;
        opts.postfx.enable_housing_ssao = clean.enable_housing_ssao;
        opts.atmosphere.enable_wet_surfaces = clean.enable_wet_surfaces;
        opts.postfx.enable_vignette = clean.enable_vignette;
        opts.postfx.enable_dof = clean.enable_dof;
        opts.postfx.enable_godrays = clean.enable_godrays;
        opts.postfx.gamma = clean.gamma;
        opts.postfx.output_lut_mode = clean.output_lut_mode;
        opts.postfx.output_lut_strength = clean.output_lut_strength;
        opts.scene.enable_vfx = clean.enable_vfx;
        opts.scene.enable_lightshafts = clean.enable_lightshafts;
        opts.scene.enable_sgb_anim = clean.enable_sgb_anim;
        opts.scene.sgb_anim_speed = clean.sgb_anim_speed;
        opts.scene.enable_light_flicker = clean.enable_light_flicker;
        opts.scene.legacy_vfx_hlsl = clean.legacy_vfx_hlsl;
    }

    pub fn sanitized(mut self) -> Self {
        self.sgb_anim_speed = if self.sgb_anim_speed.is_finite() {
            self.sgb_anim_speed
                .clamp(MIN_SGB_ANIM_SPEED, MAX_SGB_ANIM_SPEED)
        } else {
            1.0
        };
        self.gamma = if self.gamma.is_finite() {
            self.gamma.clamp(MIN_GAMMA_POWER, MAX_GAMMA_POWER)
        } else {
            1.0
        };
        self.output_lut_strength = if self.output_lut_strength.is_finite() {
            self.output_lut_strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if self.gtao_quality == GtaoQuality::Off {
            self.enable_gtao = false;
        }
        if !self.enable_bloom {
            self.glare_quality = GlareQuality::Off;
        } else if self.glare_quality == GlareQuality::Off {
            self.enable_bloom = false;
        }
        self
    }
}
