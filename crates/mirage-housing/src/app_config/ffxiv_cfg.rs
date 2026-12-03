use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::scene::render_types::{
    GlareQuality, GtaoQuality, OutputLutMode, ShadowCascades, ShadowLightLimit, ShadowResolution,
    ShadowSoftness, SsrQuality, TextureAnisotropy, decode_ffxiv_gamma, encode_ffxiv_gamma,
};
use crate::settings::{DisplayModeSetting, DisplaySettings, GraphicsSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfxivCfgEdition {
    Global,
    Korea,
    Taiwan,
    China,
    Custom,
}

impl FfxivCfgEdition {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Global => "options.ffxiv_cfg.edition.global",
            Self::Korea => "options.ffxiv_cfg.edition.korea",
            Self::Taiwan => "options.ffxiv_cfg.edition.taiwan",
            Self::China => "options.ffxiv_cfg.edition.china",
            Self::Custom => "options.ffxiv_cfg.edition.custom",
        }
    }

    pub fn from_path(path: &Path) -> Self {
        let lower = path
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        if lower.contains("final fantasy xiv - korea") {
            Self::Korea
        } else if lower.contains("final fantasy xiv - tc") {
            Self::Taiwan
        } else if lower.contains("\\game\\my games\\final fantasy xiv - a realm reborn") {
            Self::China
        } else if lower.contains("final fantasy xiv - a realm reborn") {
            Self::Global
        } else {
            Self::Custom
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedFfxivCfg {
    pub edition: FfxivCfgEdition,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawFfxivCfg {
    sections: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfxivCfgNoticeKind {
    Approximate,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FfxivCfgNoticeDetail {
    FullscreenBorderless,
    FpsDivider {
        refresh: u32,
        fps: u32,
    },
    TscmaaToTaa,
    LegacySsaoToGtao,
    UpscalerNative {
        upscaler: &'static str,
        scale: u32,
        dynamic: bool,
    },
    EditorPreserved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfxivCfgNotice {
    pub kind: FfxivCfgNoticeKind,
    pub detail: FfxivCfgNoticeDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfxivCfgValue {
    DisplayMode(DisplayModeSetting),
    Resolution(u32, u32),
    Fps(u32),
    Bool(bool),
    AntiAliasing {
        taa: bool,
        fxaa: bool,
    },
    Anisotropy(TextureAnisotropy),
    Ssao {
        enable: bool,
        quality: GtaoQuality,
    },
    Ssr(SsrQuality),
    ShadowSoftness(ShadowSoftness),
    ShadowResolution(ShadowResolution),
    ShadowCascades(ShadowCascades),
    ShadowLightLimit(ShadowLightLimit),
    Glare(GlareQuality),
    Gamma {
        raw: u8,
        gamma_x100: i32,
    },
    ColorFilter {
        mode: OutputLutMode,
        strength_pct: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfxivCfgFieldChange {
    pub label_key: &'static str,
    pub before: FfxivCfgValue,
    pub after: FfxivCfgValue,
    pub is_display: bool,
    pub approximate: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FfxivCfgImportPlan {
    pub edition: FfxivCfgEdition,
    pub path: PathBuf,
    pub target_display: DisplaySettings,
    pub target_graphics: GraphicsSettings,
    pub display_changes: Vec<FfxivCfgFieldChange>,
    pub graphics_changes: Vec<FfxivCfgFieldChange>,
    pub unchanged_count: usize,
    pub notices: Vec<FfxivCfgNotice>,
}

impl RawFfxivCfg {
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections
            .get(section)
            .and_then(|s| s.get(key))
            .map(String::as_str)
    }

    fn get_u32(&self, section: &str, key: &str) -> Option<u32> {
        self.get(section, key)?.trim().parse::<u32>().ok()
    }

    fn get_dx11_u32(&self, dx11_key: &str, fallback_key: &str) -> Option<u32> {
        self.get_u32("Graphics Settings DX11", dx11_key)
            .or_else(|| self.get_u32("Graphics Settings", fallback_key))
    }

    fn get_dx11_only_u32(&self, key: &str) -> Option<u32> {
        self.get_u32("Graphics Settings DX11", key)
    }
}

pub fn discover_ffxiv_cfg_files(extra_documents_dirs: &[PathBuf]) -> Vec<DetectedFfxivCfg> {
    discover_ffxiv_cfg_files_in(extra_documents_dirs, &[])
}

pub fn discover_ffxiv_cfg_files_in(
    extra_documents_dirs: &[PathBuf],
    game_dirs: &[PathBuf],
) -> Vec<DetectedFfxivCfg> {
    let mut docs_dirs = Vec::new();
    let mut seen_docs = HashSet::new();
    let mut push_doc_dir = |dir: PathBuf| {
        if dir.as_os_str().is_empty() {
            return;
        }
        let norm = normalize_path_key(&dir);
        if seen_docs.insert(norm) {
            docs_dirs.push(dir);
        }
    };

    for dir in extra_documents_dirs {
        push_doc_dir(dir.clone());
    }
    for var in [
        "USERPROFILE",
        "OneDrive",
        "OneDriveConsumer",
        "OneDriveCommercial",
    ] {
        if let Some(root) = std::env::var_os(var) {
            push_doc_dir(PathBuf::from(root).join("Documents"));
        }
    }

    let editions = [
        (
            FfxivCfgEdition::Global,
            "FINAL FANTASY XIV - A Realm Reborn",
        ),
        (FfxivCfgEdition::Korea, "FINAL FANTASY XIV - KOREA"),
        (FfxivCfgEdition::Taiwan, "FINAL FANTASY XIV - TC"),
    ];
    let mut found = Vec::new();
    let mut seen_files = HashSet::new();
    for docs in &docs_dirs {
        for &(edition, folder) in &editions {
            let candidate = docs.join("My Games").join(folder).join("FFXIV.cfg");
            if candidate.is_file() && seen_files.insert(normalize_path_key(&candidate)) {
                found.push(DetectedFfxivCfg {
                    edition,
                    path: candidate,
                });
            }
        }
    }

    for raw_dir in game_dirs {
        if raw_dir.as_os_str().is_empty() {
            continue;
        }
        let normalized = crate::game_path::normalize_game_dir(raw_dir);
        let candidate = normalized
            .join("My Games")
            .join("FINAL FANTASY XIV - A Realm Reborn")
            .join("FFXIV.cfg");
        if candidate.is_file() && seen_files.insert(normalize_path_key(&candidate)) {
            found.push(DetectedFfxivCfg {
                edition: FfxivCfgEdition::China,
                path: candidate,
            });
        }
    }
    found
}

fn normalize_path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s.into_owned()
    }
}

pub fn load_ffxiv_cfg(path: &Path) -> Result<RawFfxivCfg> {
    let bytes = fs::read(path).with_context(|| format!("Reading {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    parse_ffxiv_cfg(&text).with_context(|| format!("Parsing {}", path.display()))
}

pub fn parse_ffxiv_cfg(text: &str) -> Result<RawFfxivCfg> {
    let trimmed_bom = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut cfg = RawFfxivCfg::default();
    let mut has_header_marker = false;
    let mut current_section: Option<String> = None;

    for raw_line in trimmed_bom.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('<') && line.ends_with('>') && line.len() > 2 {
            let name = line[1..line.len() - 1].trim();
            if name == "FINAL FANTASY XIV Config File" {
                has_header_marker = true;
                continue;
            }
            if matches!(
                name,
                "Display Settings" | "Graphics Settings" | "Graphics Settings DX11"
            ) {
                has_header_marker = true;
            }
            current_section = Some(name.to_owned());
            cfg.sections.entry(name.to_owned()).or_default();
            continue;
        }
        let Some(section) = current_section.as_deref() else {
            continue;
        };
        if let Some((key, val)) = split_cfg_pair(line) {
            cfg.sections
                .entry(section.to_owned())
                .or_default()
                .insert(key.to_owned(), val.to_owned());
        }
    }

    if !has_header_marker {
        bail!("File does not look like an FFXIV.cfg configuration file");
    }
    Ok(cfg)
}

fn split_cfg_pair(line: &str) -> Option<(&str, &str)> {
    if let Some((k, v)) = line.split_once('\t') {
        let k = k.trim();
        return (!k.is_empty()).then_some((k, v.trim()));
    }
    let idx = line.find(char::is_whitespace)?;
    let k = line[..idx].trim();
    let v = line[idx..].trim();
    (!k.is_empty()).then_some((k, v))
}

pub fn build_ffxiv_cfg_import_plan(
    path: &Path,
    edition: FfxivCfgEdition,
    cfg: &RawFfxivCfg,
    current_display: DisplaySettings,
    current_graphics: GraphicsSettings,
) -> FfxivCfgImportPlan {
    let mut notices = Vec::new();
    let mut ctx = PlanCtx {
        display_changes: Vec::new(),
        graphics_changes: Vec::new(),
        unchanged_count: 0,
        notices: &mut notices,
    };

    let target_display = map_display_settings(cfg, current_display, &mut ctx);
    let target_graphics = map_graphics_settings(cfg, current_graphics, &mut ctx);
    append_unsupported_notices(cfg, notices_from(&mut ctx));

    FfxivCfgImportPlan {
        edition,
        path: path.to_path_buf(),
        target_display,
        target_graphics,
        display_changes: ctx.display_changes,
        graphics_changes: ctx.graphics_changes,
        unchanged_count: ctx.unchanged_count,
        notices,
    }
}

struct PlanCtx<'a> {
    display_changes: Vec<FfxivCfgFieldChange>,
    graphics_changes: Vec<FfxivCfgFieldChange>,
    unchanged_count: usize,
    notices: &'a mut Vec<FfxivCfgNotice>,
}

fn notices_from<'a>(ctx: &'a mut PlanCtx<'_>) -> &'a mut Vec<FfxivCfgNotice> {
    ctx.notices
}

impl PlanCtx<'_> {
    fn record(
        &mut self,
        label_key: &'static str,
        before: FfxivCfgValue,
        after: FfxivCfgValue,
        is_display: bool,
        approximate: bool,
    ) {
        if before == after {
            self.unchanged_count += 1;
        } else {
            let entry = FfxivCfgFieldChange {
                label_key,
                before,
                after,
                is_display,
                approximate,
            };
            if is_display {
                self.display_changes.push(entry);
            } else {
                self.graphics_changes.push(entry);
            }
        }
    }

    fn notice(&mut self, kind: FfxivCfgNoticeKind, detail: FfxivCfgNoticeDetail) {
        self.notices.push(FfxivCfgNotice { kind, detail });
    }
}

fn map_display_settings(
    cfg: &RawFfxivCfg,
    current: DisplaySettings,
    ctx: &mut PlanCtx<'_>,
) -> DisplaySettings {
    let mut target = current;

    if let Some(screen_mode) = cfg.get_u32("Display Settings", "ScreenMode") {
        let (mode, approx) = match screen_mode {
            0 => (DisplayModeSetting::Windowed, false),
            1 => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    FfxivCfgNoticeDetail::FullscreenBorderless,
                );
                (DisplayModeSetting::BorderlessWindowed, true)
            }
            _ => (DisplayModeSetting::BorderlessWindowed, false),
        };
        target.mode = mode;
        ctx.record(
            "options.display.screen_mode_section",
            FfxivCfgValue::DisplayMode(current.mode),
            FfxivCfgValue::DisplayMode(target.mode),
            true,
            approx,
        );
    }

    let w = cfg
        .get_u32("Display Settings", "ScreenWidth")
        .map(|v| v.clamp(640, 7680));
    let h = cfg
        .get_u32("Display Settings", "ScreenHeight")
        .map(|v| v.clamp(480, 4320));
    if let (Some(w), Some(h)) = (w, h) {
        target.windowed_width = w;
        target.windowed_height = h;
        ctx.record(
            "options.display.resolution_presets",
            FfxivCfgValue::Resolution(current.windowed_width, current.windowed_height),
            FfxivCfgValue::Resolution(w, h),
            true,
            false,
        );
    }

    if let Some(fps_mode) = cfg.get_u32("Display Settings", "Fps") {
        let refresh = cfg
            .get_u32("Display Settings", "Refreshrate")
            .filter(|&r| r > 0)
            .unwrap_or(60);
        target.max_fps = match fps_mode {
            0 => 0,
            1 => refresh.clamp(30, 1000),
            2 => (refresh / 2).max(15),
            _ => (refresh / 4).max(15),
        };
        let approx = fps_mode != 0;
        if approx {
            ctx.notice(
                FfxivCfgNoticeKind::Approximate,
                FfxivCfgNoticeDetail::FpsDivider {
                    refresh,
                    fps: target.max_fps,
                },
            );
        }
        ctx.record(
            "options.display.frame_rate_section",
            FfxivCfgValue::Fps(current.max_fps),
            FfxivCfgValue::Fps(target.max_fps),
            true,
            approx,
        );
    }

    if let Some(inactive) = cfg.get_u32("Display Settings", "FPSInActive") {
        target.limit_inactive_fps = inactive != 0;
        ctx.record(
            "options.display.limit_inactive_fps",
            FfxivCfgValue::Bool(current.limit_inactive_fps),
            FfxivCfgValue::Bool(target.limit_inactive_fps),
            true,
            false,
        );
    }

    target
}

fn map_graphics_settings(
    cfg: &RawFfxivCfg,
    current: GraphicsSettings,
    ctx: &mut PlanCtx<'_>,
) -> GraphicsSettings {
    let mut target = current;
    map_surface_and_aa(cfg, &current, &mut target, ctx);
    map_shadows(cfg, &current, &mut target, ctx);
    map_effects_and_gamma(cfg, &current, &mut target, ctx);
    map_color_filter(cfg, &current, &mut target, ctx);
    target
}

fn map_surface_and_aa(
    cfg: &RawFfxivCfg,
    current: &GraphicsSettings,
    target: &mut GraphicsSettings,
    ctx: &mut PlanCtx<'_>,
) {
    if let Some(aa) = cfg.get_dx11_u32("AntiAliasing_DX11", "AntiAliasing") {
        let (taa, fxaa, approx) = match aa {
            0 => (false, false, false),
            1 => (false, true, false),
            _ => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    FfxivCfgNoticeDetail::TscmaaToTaa,
                );
                (true, false, true)
            }
        };
        target.enable_taa = taa;
        target.enable_fxaa = fxaa;
        ctx.record(
            "options.graphics.aa_label",
            FfxivCfgValue::AntiAliasing {
                taa: current.enable_taa,
                fxaa: current.enable_fxaa,
            },
            FfxivCfgValue::AntiAliasing {
                taa: target.enable_taa,
                fxaa: target.enable_fxaa,
            },
            false,
            approx,
        );
    }

    if let Some(aniso) = cfg.get_dx11_u32(
        "TextureAnisotropicQuality_DX11",
        "TextureAnisotropicQuality",
    ) {
        target.texture_anisotropy = match aniso {
            0 => TextureAnisotropy::X4,
            1 => TextureAnisotropy::X8,
            _ => TextureAnisotropy::X16,
        };
        ctx.record(
            "options.graphics.anisotropy_label",
            FfxivCfgValue::Anisotropy(current.texture_anisotropy),
            FfxivCfgValue::Anisotropy(target.texture_anisotropy),
            false,
            false,
        );
    }

    if let Some(ssao) = cfg.get_dx11_u32("SSAO_DX11", "SSAO") {
        let (enable, quality, approx) = match ssao {
            0 => (false, GtaoQuality::Off, false),
            1..=3 => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    FfxivCfgNoticeDetail::LegacySsaoToGtao,
                );
                (true, GtaoQuality::Medium, true)
            }
            4 => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    FfxivCfgNoticeDetail::LegacySsaoToGtao,
                );
                (true, GtaoQuality::High, true)
            }
            5 => (true, GtaoQuality::Medium, false),
            _ => (true, GtaoQuality::High, false),
        };
        target.enable_gtao = enable;
        target.gtao_quality = quality;
        ctx.record(
            "options.graphics.ssao",
            FfxivCfgValue::Ssao {
                enable: current.enable_gtao,
                quality: current.gtao_quality,
            },
            FfxivCfgValue::Ssao {
                enable: target.enable_gtao,
                quality: target.gtao_quality,
            },
            false,
            approx,
        );
    }

    if let Some(refl) = cfg.get_dx11_u32("ReflectionType_DX11", "ReflectionType") {
        let (ssr, approx) = match refl {
            0 => (SsrQuality::Off, false),
            1 => (SsrQuality::Low, false),
            2 => (SsrQuality::High, false),
            _ => (SsrQuality::High, true),
        };
        target.ssr_quality = ssr;
        ctx.record(
            "options.graphics.ssr",
            FfxivCfgValue::Ssr(current.ssr_quality),
            FfxivCfgValue::Ssr(target.ssr_quality),
            false,
            approx,
        );
    }

    if let Some(wet) = cfg
        .get_dx11_only_u32("WaterWet_DX11")
        .or_else(|| cfg.get_u32("GamePad Settings", "WaterWet"))
    {
        target.enable_wet_surfaces = wet != 0;
        ctx.record(
            "options.graphics.wet_surfaces",
            FfxivCfgValue::Bool(current.enable_wet_surfaces),
            FfxivCfgValue::Bool(target.enable_wet_surfaces),
            false,
            false,
        );
    }
}

fn map_shadows(
    cfg: &RawFfxivCfg,
    current: &GraphicsSettings,
    target: &mut GraphicsSettings,
    ctx: &mut PlanCtx<'_>,
) {
    if let Some(soft) = cfg.get_dx11_u32("ShadowSoftShadowType_DX11", "ShadowSoftShadowType") {
        target.shadow_softness = match soft {
            0 => ShadowSoftness::Weak,
            1 => ShadowSoftness::Strong,
            _ => ShadowSoftness::Strongest,
        };
        ctx.record(
            "options.graphics.shadow_softness",
            FfxivCfgValue::ShadowSoftness(current.shadow_softness),
            FfxivCfgValue::ShadowSoftness(target.shadow_softness),
            false,
            false,
        );
    }
    if let Some(tex) = cfg.get_dx11_u32("ShadowTextureSizeType_DX11", "ShadowTextureSizeType") {
        target.shadow_resolution = match tex {
            0 => ShadowResolution::Low,
            1 => ShadowResolution::Normal,
            _ => ShadowResolution::High,
        };
        ctx.record(
            "options.graphics.shadow_resolution",
            FfxivCfgValue::ShadowResolution(current.shadow_resolution),
            FfxivCfgValue::ShadowResolution(target.shadow_resolution),
            false,
            false,
        );
    }
    if let Some(cascades) =
        cfg.get_dx11_u32("ShadowCascadeCountType_DX11", "ShadowCascadeCountType")
    {
        target.shadow_cascades = match cascades {
            0 => ShadowCascades::Off,
            1 => ShadowCascades::Normal,
            _ => ShadowCascades::Best,
        };
        ctx.record(
            "options.graphics.shadow_cascades",
            FfxivCfgValue::ShadowCascades(current.shadow_cascades),
            FfxivCfgValue::ShadowCascades(target.shadow_cascades),
            false,
            false,
        );
    }
    if let Some(limit) = cfg.get_dx11_only_u32("ShadowLightValidType") {
        target.shadow_light_limit = match limit {
            0 => ShadowLightLimit::Low,
            1 => ShadowLightLimit::Normal,
            _ => ShadowLightLimit::Maximum,
        };
        ctx.record(
            "options.graphics.shadow_light_limit",
            FfxivCfgValue::ShadowLightLimit(current.shadow_light_limit),
            FfxivCfgValue::ShadowLightLimit(target.shadow_light_limit),
            false,
            false,
        );
    }
}

fn map_effects_and_gamma(
    cfg: &RawFfxivCfg,
    current: &GraphicsSettings,
    target: &mut GraphicsSettings,
    ctx: &mut PlanCtx<'_>,
) {
    if let Some(glare) = cfg.get_dx11_u32("Glare_DX11", "Glare") {
        let (enable, quality) = match glare {
            0 => (false, GlareQuality::Off),
            1 => (true, GlareQuality::Normal),
            _ => (true, GlareQuality::High),
        };
        target.enable_bloom = enable;
        target.glare_quality = quality;
        ctx.record(
            "options.graphics.glare_label",
            FfxivCfgValue::Glare(current.effective_glare_for_label()),
            FfxivCfgValue::Glare(target.effective_glare_for_label()),
            false,
            false,
        );
    }
    if let Some(dof) = cfg.get_dx11_u32("DepthOfField_DX11", "DepthOfField") {
        target.enable_dof = dof != 0;
        ctx.record(
            "panels.fx.dof",
            FfxivCfgValue::Bool(current.enable_dof),
            FfxivCfgValue::Bool(target.enable_dof),
            false,
            false,
        );
    }
    if let Some(rb) = cfg.get_dx11_u32("RadialBlur_DX11", "RadialBlur") {
        target.enable_godrays = rb != 0;
        ctx.record(
            "panels.fx.godrays",
            FfxivCfgValue::Bool(current.enable_godrays),
            FfxivCfgValue::Bool(target.enable_godrays),
            false,
            false,
        );
    }
    if let Some(vig) = cfg.get_dx11_u32("Vignetting_DX11", "Vignetting") {
        target.enable_vignette = vig != 0;
        ctx.record(
            "options.graphics.vignette",
            FfxivCfgValue::Bool(current.enable_vignette),
            FfxivCfgValue::Bool(target.enable_vignette),
            false,
            false,
        );
    }
    if let Some(gamma_raw) = cfg.get_u32("Display Settings", "Gamma") {
        let clamped_raw = gamma_raw.min(100) as u8;
        target.gamma = decode_ffxiv_gamma(clamped_raw);
        let before_raw = encode_ffxiv_gamma(current.gamma);
        ctx.record(
            "options.display.gamma",
            FfxivCfgValue::Gamma {
                raw: before_raw,
                gamma_x100: (current.gamma * 100.0).round() as i32,
            },
            FfxivCfgValue::Gamma {
                raw: clamped_raw,
                gamma_x100: (target.gamma * 100.0).round() as i32,
            },
            false,
            false,
        );
    }
}

fn map_color_filter(
    cfg: &RawFfxivCfg,
    current: &GraphicsSettings,
    target: &mut GraphicsSettings,
    ctx: &mut PlanCtx<'_>,
) {
    let enable = cfg.get_dx11_only_u32("AccessibilityColorBlindFilterEnable");
    let kind = cfg.get_dx11_only_u32("AccessibilityColorBlindFilterType");
    let strength = cfg.get_dx11_only_u32("AccessibilityColorBlindFilterStrength");

    if enable.is_none() && kind.is_none() && strength.is_none() {
        return;
    }
    let enabled = enable.unwrap_or(u32::from(current.output_lut_mode != OutputLutMode::Off)) != 0;
    target.output_lut_mode = if !enabled {
        OutputLutMode::Off
    } else {
        match kind.unwrap_or(0) {
            0 => OutputLutMode::Protanopia,
            1 => OutputLutMode::Deuteranopia,
            2 => OutputLutMode::Tritanopia,
            _ => OutputLutMode::Protanopia,
        }
    };
    if let Some(s) = strength {
        target.output_lut_strength = (s.min(100) as f32) / 100.0;
    }

    let make_val = |mode: OutputLutMode, str_val: f32| FfxivCfgValue::ColorFilter {
        mode,
        strength_pct: if mode == OutputLutMode::Off {
            0
        } else {
            (str_val * 100.0).round().clamp(0.0, 100.0) as u8
        },
    };
    ctx.record(
        "panels.color_filter.label",
        make_val(current.output_lut_mode, current.output_lut_strength),
        make_val(target.output_lut_mode, target.output_lut_strength),
        false,
        false,
    );
}

fn append_unsupported_notices(cfg: &RawFfxivCfg, notices: &mut Vec<FfxivCfgNotice>) {
    if let Some(up_type) = cfg.get_dx11_only_u32("GraphicsRezoUpscaleType") {
        let upscaler = match up_type {
            0 => "AMD FSR",
            1 => "NVIDIA DLSS",
            _ => "Upscaler",
        };
        let scale = cfg
            .get_dx11_only_u32("GraphicsRezoScale")
            .unwrap_or(100)
            .clamp(50, 100);
        let dynamic = cfg
            .get_u32("UI Settings", "DynamicRezoType")
            .is_some_and(|v| v != 0);
        notices.push(FfxivCfgNotice {
            kind: FfxivCfgNoticeKind::Unsupported,
            detail: FfxivCfgNoticeDetail::UpscalerNative {
                upscaler,
                scale,
                dynamic,
            },
        });
    }
    notices.push(FfxivCfgNotice {
        kind: FfxivCfgNoticeKind::Unsupported,
        detail: FfxivCfgNoticeDetail::EditorPreserved,
    });
}

trait EffectiveGlareExt {
    fn effective_glare_for_label(&self) -> GlareQuality;
}

impl EffectiveGlareExt for GraphicsSettings {
    fn effective_glare_for_label(&self) -> GlareQuality {
        if self.enable_bloom {
            self.glare_quality
        } else {
            GlareQuality::Off
        }
    }
}
