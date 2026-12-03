/// Retail `ShadowManager` (`0x1402C3633` + `0x1402D3AB0`): `g_ShadowBiasParameter = [0.0, 0.05, 1.0, 0.0]`.
pub const RETAIL_SHADOW_BIAS_PARAM: [f32; 4] = [0.0, 0.05, 1.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GtaoQuality {
    #[default]
    High,
    Medium,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SsrQuality {
    Off,
    Low,
    #[default]
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OutputLutMode {
    #[default]
    Off,
    Deuteranopia,
    Protanopia,
    Tritanopia,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ShadowSoftness {
    Weak,
    #[default]
    Strong,
    Strongest,
}

impl ShadowSoftness {
    pub const fn index(self) -> usize {
        match self {
            Self::Weak => 0,
            Self::Strong => 1,
            Self::Strongest => 2,
        }
    }

    pub const fn pcf_uv_inset_texels(self) -> f32 {
        match self {
            Self::Weak => 0.5,
            Self::Strong => 1.5,
            Self::Strongest => 2.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ShadowResolution {
    Low,
    Normal,
    #[default]
    High,
}

impl ShadowResolution {
    pub const fn dir_map_size(self) -> u32 {
        match self {
            Self::Low => 512,
            Self::Normal => 1024,
            Self::High => 2048,
        }
    }

    pub const fn local_primary_size(self) -> u32 {
        match self {
            Self::Low => 512,
            Self::Normal => 1024,
            Self::High => 2048,
        }
    }

    pub const fn local_secondary_size(self) -> u32 {
        match self {
            Self::Low => 256,
            Self::Normal => 512,
            Self::High => 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ShadowCascades {
    Off,
    Normal,
    #[default]
    Best,
}

impl ShadowCascades {
    pub const fn cascade_count(self) -> usize {
        match self {
            Self::Off => 1,
            Self::Normal => 2,
            Self::Best => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ShadowLightLimit {
    Low,
    Normal,
    #[default]
    Maximum,
}

impl ShadowLightLimit {
    pub const fn max_dynamic_shadows(self) -> usize {
        match self {
            Self::Low => 8,
            Self::Normal => 14,
            Self::Maximum => 20,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GlareQuality {
    Off,
    Normal,
    #[default]
    High,
}

impl GlareQuality {
    pub const fn merge_scale(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Normal => 0.55,
            Self::High => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextureAnisotropy {
    X4,
    X8,
    #[default]
    X16,
}

impl TextureAnisotropy {
    pub const fn max_anisotropy(self) -> u32 {
        match self {
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::X4 => 0,
            Self::X8 => 1,
            Self::X16 => 2,
        }
    }
}

/// Retail 7.58 `GraphicsConfig` Gamma callback (`0x14025eea0`):
/// converts `Gamma` (`0..=100`, default `50`) to `ToneAdjust.shcd`
/// `gamma_power = clamp((1.0 - raw / 100.0) * 0.4 + 0.8, 0.8, 1.2)`.
pub fn decode_ffxiv_gamma(raw: u8) -> f32 {
    let clamped = f32::from(raw.min(100));
    ((1.0 - clamped / 100.0) * 0.4 + 0.8).clamp(0.8, 1.2)
}

/// Inverse of [`decode_ffxiv_gamma`] mapping `gamma_power` (`0.8..=1.2`) back to `0..=100`.
pub fn encode_ffxiv_gamma(gamma: f32) -> u8 {
    let clamped = if gamma.is_finite() {
        gamma.clamp(0.8, 1.2)
    } else {
        1.0
    };
    ((1.0 - (clamped - 0.8) / 0.4) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowOptions {
    pub enabled: bool,
    pub omni_enabled: bool,
    pub softness: ShadowSoftness,
    pub resolution: ShadowResolution,
    pub cascades: ShadowCascades,
    pub light_limit: ShadowLightLimit,
}

impl Default for ShadowOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            omni_enabled: true,
            softness: ShadowSoftness::Strong,
            resolution: ShadowResolution::High,
            cascades: ShadowCascades::Best,
            light_limit: ShadowLightLimit::Maximum,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostFxOptions {
    pub enable_gtao: bool,
    pub gtao_quality: GtaoQuality,
    pub enable_housing_ssao: bool,
    pub ssr_quality: SsrQuality,
    pub enable_bloom: bool,
    pub glare_quality: GlareQuality,
    pub enable_taa: bool,
    pub enable_fxaa: bool,
    pub enable_vignette: bool,
    pub enable_auto_exposure: bool,
    pub enable_dof: bool,
    pub dof_focus_dist: f32,
    pub dof_aperture: f32,
    pub enable_motion_blur: bool,
    pub motion_blur_strength: f32,
    pub enable_godrays: bool,
    pub output_lut_mode: OutputLutMode,
    pub output_lut_strength: f32,
    pub exposure: f32,
    pub gamma: f32,
    pub soft_focus: f32,
    pub chromatic_aberration: f32,
}

impl Default for PostFxOptions {
    fn default() -> Self {
        Self {
            enable_gtao: true,
            gtao_quality: GtaoQuality::High,
            enable_housing_ssao: true,
            ssr_quality: SsrQuality::High,
            enable_bloom: true,
            glare_quality: GlareQuality::High,
            enable_taa: true,
            enable_fxaa: true,
            enable_vignette: false,
            enable_auto_exposure: true,
            enable_dof: false,
            dof_focus_dist: 5.0,
            dof_aperture: 2.8,
            enable_motion_blur: false,
            motion_blur_strength: 0.5,
            enable_godrays: false,
            output_lut_mode: OutputLutMode::Off,
            output_lut_strength: 1.0,
            exposure: 1.0,
            gamma: 1.0,
            soft_focus: 0.0,
            chromatic_aberration: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereOptions {
    pub is_indoor: bool,
    pub light_level: u8,
    pub eorzea_hour: f32,
    pub weather_id: u16,
    pub enable_wet_surfaces: bool,
}

impl Default for AtmosphereOptions {
    fn default() -> Self {
        Self {
            is_indoor: true,
            light_level: 0,
            eorzea_hour: 12.0,
            weather_id: 0,
            enable_wet_surfaces: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneFilterOptions {
    pub debug_mode: u32,
    pub show_furniture: bool,
    pub enable_point_lights: bool,
    pub enable_vfx: bool,
    pub legacy_vfx_hlsl: bool,
    pub enable_lightshafts: bool,
    pub enable_light_flicker: bool,
    pub enable_sgb_anim: bool,
    pub sgb_anim_speed: f32,
    pub texture_anisotropy: TextureAnisotropy,
    pub max_fps: u32,
}

impl Default for SceneFilterOptions {
    fn default() -> Self {
        Self {
            debug_mode: 1,
            show_furniture: true,
            enable_point_lights: true,
            enable_vfx: true,
            legacy_vfx_hlsl: false,
            enable_lightshafts: true,
            enable_light_flicker: false,
            enable_sgb_anim: true,
            sgb_anim_speed: 1.0,
            texture_anisotropy: TextureAnisotropy::X16,
            max_fps: 60,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RenderOptions {
    pub shadow: ShadowOptions,
    pub postfx: PostFxOptions,
    pub atmosphere: AtmosphereOptions,
    pub scene: SceneFilterOptions,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    pub unique_mdls: usize,
    pub unique_mtrls: usize,
    pub unique_texs: usize,
    pub total_tex_bytes: usize,
    pub shpk_count: usize,
    pub vs_count: usize,
    pub ps_count: usize,
    pub skipped_materials: usize,
    pub draw_calls: usize,
    pub triangles: usize,
    pub has_cubemap: bool,
}

pub fn light_level_scale(light_level: u8) -> f32 {
    match light_level {
        0 => 1.0,
        1 => 0.8,
        2 => 0.6,
        3 => 0.4,
        4 => 0.2,
        _ => 0.0,
    }
}

/// Retail `EnvManager + 0x88C` (`0x140073650`): never reaches 0.0 (floor 0.1 at level 5).
#[cfg(any(test, feature = "test-hooks"))]
pub fn env_light_level_scale(light_level: u8) -> f32 {
    0.1 + 0.9 * light_level_scale(light_level)
}

/// Retail `BgObject + 0xCB` (`0x1406F931C`): `clamp(lightLevel, 0.01, 1.0)`.
pub fn sky_visibility_scale(light_level: u8) -> f32 {
    light_level_scale(light_level).clamp(0.01, 1.0)
}

/// Retail `HousingSSAOEnable == 0` (`0x14028B481..0x14028BD7E`) + `bg.shpk PS[3]`:
/// negates `m_SkyVisibility` sign bit on furniture instances so `GB3.w = 0.0`, suppressing SSAO
/// only on housing furniture while preserving room SSAO.
pub fn encode_instance_sky_vis(
    room_sky_vis: Option<f32>,
    is_furniture: bool,
    enable_housing_ssao: bool,
) -> f32 {
    // BGObject::ctor (0x140450FF5) initializes the sky-visibility byte to 255.
    let base = room_sky_vis.unwrap_or(1.0).abs();
    if is_furniture && !enable_housing_ssao {
        -base
    } else {
        base
    }
}
