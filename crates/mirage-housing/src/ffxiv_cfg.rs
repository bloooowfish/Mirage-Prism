use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::i18n::UiLanguage;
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
    pub fn label(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::Global => "options.ffxiv_cfg.edition.global",
            Self::Korea => "options.ffxiv_cfg.edition.korea",
            Self::Taiwan => "options.ffxiv_cfg.edition.taiwan",
            Self::China => "options.ffxiv_cfg.edition.china",
            Self::Custom => "options.ffxiv_cfg.edition.custom",
        };
        lang.t(key)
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
pub struct FfxivCfgNotice {
    pub kind: FfxivCfgNoticeKind,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfxivCfgFieldChange {
    pub label: String,
    pub before: String,
    pub after: String,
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
    lang: UiLanguage,
) -> FfxivCfgImportPlan {
    let mut notices = Vec::new();
    let mut ctx = PlanCtx {
        display_changes: Vec::new(),
        graphics_changes: Vec::new(),
        unchanged_count: 0,
        notices: &mut notices,
        lang,
    };

    let target_display = map_display_settings(cfg, current_display, &mut ctx);
    let target_graphics = map_graphics_settings(cfg, current_graphics, &mut ctx);
    append_unsupported_notices(cfg, notices_from(&mut ctx), lang);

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
    lang: UiLanguage,
}

fn notices_from<'a>(ctx: &'a mut PlanCtx<'_>) -> &'a mut Vec<FfxivCfgNotice> {
    ctx.notices
}

impl PlanCtx<'_> {
    fn record(
        &mut self,
        label_key: &'static str,
        before: String,
        after: String,
        is_display: bool,
        approximate: bool,
    ) {
        if before == after {
            self.unchanged_count += 1;
        } else {
            let entry = FfxivCfgFieldChange {
                label: self.lang.t(label_key).to_owned(),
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

    fn notice(&mut self, kind: FfxivCfgNoticeKind, message: String) {
        self.notices.push(FfxivCfgNotice { kind, message });
    }
}

fn map_display_settings(
    cfg: &RawFfxivCfg,
    current: DisplaySettings,
    ctx: &mut PlanCtx<'_>,
) -> DisplaySettings {
    let mut target = current;
    let lang = ctx.lang;

    if let Some(screen_mode) = cfg.get_u32("Display Settings", "ScreenMode") {
        let (mode, approx) = match screen_mode {
            0 => (DisplayModeSetting::Windowed, false),
            1 => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    lang.t("options.ffxiv_cfg.notice.fullscreen_borderless")
                        .to_owned(),
                );
                (DisplayModeSetting::BorderlessWindowed, true)
            }
            _ => (DisplayModeSetting::BorderlessWindowed, false),
        };
        target.mode = mode;
        ctx.record(
            "options.display.screen_mode_section",
            display_mode_label(current.mode, lang).to_owned(),
            display_mode_label(target.mode, lang).to_owned(),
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
            format!("{} × {}", current.windowed_width, current.windowed_height),
            format!("{w} × {h}"),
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
                lang.tf(
                    "options.ffxiv_cfg.notice.fps_divider",
                    &[
                        ("refresh", &refresh.to_string()),
                        ("fps", &target.max_fps.to_string()),
                    ],
                ),
            );
        }
        ctx.record(
            "options.display.frame_rate_section",
            fps_label(current.max_fps, lang),
            fps_label(target.max_fps, lang),
            true,
            approx,
        );
    }

    if let Some(inactive) = cfg.get_u32("Display Settings", "FPSInActive") {
        target.limit_inactive_fps = inactive != 0;
        ctx.record(
            "options.display.limit_inactive_fps",
            bool_label(current.limit_inactive_fps, lang).to_owned(),
            bool_label(target.limit_inactive_fps, lang).to_owned(),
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
    let lang = ctx.lang;
    if let Some(aa) = cfg.get_dx11_u32("AntiAliasing_DX11", "AntiAliasing") {
        let (taa, fxaa, approx) = match aa {
            0 => (false, false, false),
            1 => (false, true, false),
            _ => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    lang.t("options.ffxiv_cfg.notice.tscmaa_to_taa").to_owned(),
                );
                (true, false, true)
            }
        };
        target.enable_taa = taa;
        target.enable_fxaa = fxaa;
        ctx.record(
            "options.graphics.aa_label",
            aa_label(current.enable_taa, current.enable_fxaa, lang).to_owned(),
            aa_label(target.enable_taa, target.enable_fxaa, lang).to_owned(),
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
            aniso_label(current.texture_anisotropy, lang).to_owned(),
            aniso_label(target.texture_anisotropy, lang).to_owned(),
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
                    lang.t("options.ffxiv_cfg.notice.legacy_ssao_to_gtao")
                        .to_owned(),
                );
                (true, GtaoQuality::Medium, true)
            }
            4 => {
                ctx.notice(
                    FfxivCfgNoticeKind::Approximate,
                    lang.t("options.ffxiv_cfg.notice.legacy_ssao_to_gtao")
                        .to_owned(),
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
            ssao_label(current.enable_gtao, current.gtao_quality, lang).to_owned(),
            ssao_label(target.enable_gtao, target.gtao_quality, lang).to_owned(),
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
            ssr_label(current.ssr_quality, lang).to_owned(),
            ssr_label(target.ssr_quality, lang).to_owned(),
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
            bool_label(current.enable_wet_surfaces, lang).to_owned(),
            bool_label(target.enable_wet_surfaces, lang).to_owned(),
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
    let lang = ctx.lang;
    if let Some(soft) = cfg.get_dx11_u32("ShadowSoftShadowType_DX11", "ShadowSoftShadowType") {
        target.shadow_softness = match soft {
            0 => ShadowSoftness::Weak,
            1 => ShadowSoftness::Strong,
            _ => ShadowSoftness::Strongest,
        };
        ctx.record(
            "options.graphics.shadow_softness",
            shadow_softness_label(current.shadow_softness, lang).to_owned(),
            shadow_softness_label(target.shadow_softness, lang).to_owned(),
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
            shadow_res_label(current.shadow_resolution, lang).to_owned(),
            shadow_res_label(target.shadow_resolution, lang).to_owned(),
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
            shadow_cascades_label(current.shadow_cascades, lang).to_owned(),
            shadow_cascades_label(target.shadow_cascades, lang).to_owned(),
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
            shadow_limit_label(current.shadow_light_limit, lang).to_owned(),
            shadow_limit_label(target.shadow_light_limit, lang).to_owned(),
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
    let lang = ctx.lang;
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
            glare_label(current.effective_glare_for_label(), lang).to_owned(),
            glare_label(target.effective_glare_for_label(), lang).to_owned(),
            false,
            false,
        );
    }
    if let Some(dof) = cfg.get_dx11_u32("DepthOfField_DX11", "DepthOfField") {
        target.enable_dof = dof != 0;
        ctx.record(
            "panels.fx.dof",
            bool_label(current.enable_dof, lang).to_owned(),
            bool_label(target.enable_dof, lang).to_owned(),
            false,
            false,
        );
    }
    if let Some(rb) = cfg.get_dx11_u32("RadialBlur_DX11", "RadialBlur") {
        target.enable_godrays = rb != 0;
        ctx.record(
            "panels.fx.godrays",
            bool_label(current.enable_godrays, lang).to_owned(),
            bool_label(target.enable_godrays, lang).to_owned(),
            false,
            false,
        );
    }
    if let Some(vig) = cfg.get_dx11_u32("Vignetting_DX11", "Vignetting") {
        target.enable_vignette = vig != 0;
        ctx.record(
            "options.graphics.vignette",
            bool_label(current.enable_vignette, lang).to_owned(),
            bool_label(target.enable_vignette, lang).to_owned(),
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
            format!("{before_raw} ({:.2})", current.gamma),
            format!("{clamped_raw} ({:.2})", target.gamma),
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
    let lang = ctx.lang;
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

    let fmt_filter = |mode: OutputLutMode, str_val: f32| -> String {
        if mode == OutputLutMode::Off {
            color_filter_label(mode, lang).to_owned()
        } else {
            format!(
                "{} ({:.0}%)",
                color_filter_label(mode, lang),
                str_val * 100.0
            )
        }
    };
    ctx.record(
        "panels.color_filter.label",
        fmt_filter(current.output_lut_mode, current.output_lut_strength),
        fmt_filter(target.output_lut_mode, target.output_lut_strength),
        false,
        false,
    );
}

fn append_unsupported_notices(
    cfg: &RawFfxivCfg,
    notices: &mut Vec<FfxivCfgNotice>,
    lang: UiLanguage,
) {
    if let Some(up_type) = cfg.get_dx11_only_u32("GraphicsRezoUpscaleType") {
        let name = match up_type {
            0 => "AMD FSR",
            1 => "NVIDIA DLSS",
            _ => "Upscaler",
        };
        let scale = cfg
            .get_dx11_only_u32("GraphicsRezoScale")
            .unwrap_or(100)
            .clamp(50, 100);
        let dyn_on = cfg
            .get_u32("UI Settings", "DynamicRezoType")
            .is_some_and(|v| v != 0);
        let state_note = if dyn_on {
            format!("{name} ({scale}%, Dynamic)")
        } else {
            format!("{name} ({scale}%)")
        };
        notices.push(FfxivCfgNotice {
            kind: FfxivCfgNoticeKind::Unsupported,
            message: lang.tf(
                "options.ffxiv_cfg.notice.upscaler_native",
                &[("upscaler", &state_note)],
            ),
        });
    }
    notices.push(FfxivCfgNotice {
        kind: FfxivCfgNoticeKind::Unsupported,
        message: lang
            .t("options.ffxiv_cfg.notice.editor_preserved")
            .to_owned(),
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

fn display_mode_label(mode: DisplayModeSetting, lang: UiLanguage) -> &'static str {
    match mode {
        DisplayModeSetting::Windowed => lang.t("options.display.windowed"),
        DisplayModeSetting::BorderlessWindowed => lang.t("options.display.borderless"),
    }
}

fn fps_label(max_fps: u32, lang: UiLanguage) -> String {
    if max_fps == 0 {
        lang.t("options.display.unlimited").to_owned()
    } else {
        format!("{max_fps} FPS")
    }
}

fn bool_label(v: bool, lang: UiLanguage) -> &'static str {
    if v {
        lang.t("options.common.on")
    } else {
        lang.t("options.common.off")
    }
}

fn aa_label(taa: bool, fxaa: bool, lang: UiLanguage) -> &'static str {
    if taa {
        lang.t("options.graphics.aa_tscmaa")
    } else if fxaa {
        lang.t("options.graphics.aa_fxaa")
    } else {
        lang.t("options.graphics.aa_off")
    }
}

fn aniso_label(aniso: TextureAnisotropy, lang: UiLanguage) -> &'static str {
    match aniso {
        TextureAnisotropy::X4 => lang.t("options.graphics.aniso_4x"),
        TextureAnisotropy::X8 => lang.t("options.graphics.aniso_8x"),
        TextureAnisotropy::X16 => lang.t("options.graphics.aniso_16x"),
    }
}

fn ssao_label(enable: bool, q: GtaoQuality, lang: UiLanguage) -> &'static str {
    if !enable || q == GtaoQuality::Off {
        lang.t("options.graphics.ssao_off")
    } else if q == GtaoQuality::Medium {
        lang.t("options.graphics.gtao_medium")
    } else {
        lang.t("options.graphics.gtao_high")
    }
}

fn ssr_label(q: SsrQuality, lang: UiLanguage) -> &'static str {
    match q {
        SsrQuality::Off => lang.t("options.graphics.ssr_off"),
        SsrQuality::Low => lang.t("options.graphics.ssr_low"),
        SsrQuality::High => lang.t("options.graphics.ssr_high"),
    }
}

fn shadow_softness_label(s: ShadowSoftness, lang: UiLanguage) -> &'static str {
    match s {
        ShadowSoftness::Weak => lang.t("options.graphics.shadow_softness_weak"),
        ShadowSoftness::Strong => lang.t("options.graphics.shadow_softness_strong"),
        ShadowSoftness::Strongest => lang.t("options.graphics.shadow_softness_strongest"),
    }
}

fn shadow_res_label(r: ShadowResolution, lang: UiLanguage) -> &'static str {
    match r {
        ShadowResolution::Low => lang.t("options.graphics.shadow_res_low"),
        ShadowResolution::Normal => lang.t("options.graphics.shadow_res_normal"),
        ShadowResolution::High => lang.t("options.graphics.shadow_res_high"),
    }
}

fn shadow_cascades_label(c: ShadowCascades, lang: UiLanguage) -> &'static str {
    match c {
        ShadowCascades::Off => lang.t("options.graphics.shadow_cascades_off"),
        ShadowCascades::Normal => lang.t("options.graphics.shadow_cascades_normal"),
        ShadowCascades::Best => lang.t("options.graphics.shadow_cascades_best"),
    }
}

fn shadow_limit_label(l: ShadowLightLimit, lang: UiLanguage) -> &'static str {
    match l {
        ShadowLightLimit::Low => lang.t("options.graphics.shadow_limit_low"),
        ShadowLightLimit::Normal => lang.t("options.graphics.shadow_limit_normal"),
        ShadowLightLimit::Maximum => lang.t("options.graphics.shadow_limit_max"),
    }
}

fn glare_label(g: GlareQuality, lang: UiLanguage) -> &'static str {
    match g {
        GlareQuality::Off => lang.t("options.graphics.glare_off"),
        GlareQuality::Normal => lang.t("options.graphics.glare_normal"),
        GlareQuality::High => lang.t("options.graphics.glare_high"),
    }
}

fn color_filter_label(mode: OutputLutMode, lang: UiLanguage) -> &'static str {
    let key = match mode {
        OutputLutMode::Off => "panels.color_filter.off",
        OutputLutMode::Protanopia => "panels.color_filter.protanopia",
        OutputLutMode::Deuteranopia => "panels.color_filter.deuteranopia",
        OutputLutMode::Tritanopia => "panels.color_filter.tritanopia",
    };
    lang.t(key)
}
