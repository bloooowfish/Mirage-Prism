use crate::assets::env::WeatherCatalog;
use crate::renderer::{GlareQuality, GtaoQuality, RenderOptions, SsrQuality};

pub use crate::renderer::decode_ffxiv_gamma;

use super::decode::{ClientGraphicsSample, ClientUpscalerInfo, SyncedCameraSample};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionParityState {
    Matched,
    Diff,
    InfoOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionParityRow {
    pub label: &'static str,
    pub client_value: String,
    pub app_value: String,
    pub state: OptionParityState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionParityReport {
    pub rows: Vec<OptionParityRow>,
    pub upscaler_summary: Option<String>,
    pub diff_count: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MatchApplyReport {
    pub applied_count: usize,
    pub weather_skipped_unsupported: Option<u16>,
}

// Deduplicated retail 7.58 `GraphicsConfig` Gamma helper is re-exported above.

pub fn map_ffxiv_ssao(ssao: u8) -> (bool, GtaoQuality) {
    match ssao {
        0 => (false, GtaoQuality::Off),
        1 | 2 | 3 | 5 => (true, GtaoQuality::Medium),
        _ => (true, GtaoQuality::High),
    }
}

pub fn map_ffxiv_reflection(reflection_type: u8) -> SsrQuality {
    match reflection_type {
        0 => SsrQuality::Off,
        1 => SsrQuality::Low,
        _ => SsrQuality::High,
    }
}

pub fn ffxiv_ssao_label(ssao: u8) -> &'static str {
    match ssao {
        0 => "Off",
        1 => "Strong: Light",
        2 => "Strong: Quality",
        3 => "HBAO+: Standard",
        4 => "HBAO+: Quality",
        5 => "GTAO: Standard",
        6 => "GTAO: Quality",
        _ => "Unknown",
    }
}

pub fn ffxiv_reflection_label(reflection_type: u8) -> &'static str {
    match reflection_type {
        0 => "Off",
        1 => "Standard",
        2 => "High",
        3 => "Maximum",
        _ => "Unknown",
    }
}

pub fn ffxiv_glare_label(glare: u8, strong: bool) -> &'static str {
    match (glare, strong) {
        (0, _) => "Off",
        (1, false) => "Normal",
        (_, true) | (2.., _) => "High",
    }
}

pub fn ffxiv_aa_label(aa: u32) -> &'static str {
    match aa {
        0 => "Off",
        1 => "FXAA",
        2 => "TSCMAA",
        3 => "TSCMAA + Jitter",
        _ => "Other",
    }
}

fn dlss_quality_label(quality: u8) -> &'static str {
    match quality {
        0 => "Automatic",
        1 => "DLAA",
        2 => "Ultra Quality",
        3 => "Quality",
        4 => "Balanced",
        5 => "Performance",
        6 => "Ultra Performance",
        _ => "Custom",
    }
}

/// Strictly neutral informational badge for FFXIV 7.x upscaler state.
pub fn format_upscaler_metadata(info: &ClientUpscalerInfo) -> String {
    let scale_pct = (info.graphics_rezo_scale * 100.0).round() as i32;
    let dyn_tag = if info.dynamic_rezo_active {
        "DynamicRezo ON"
    } else if info.dynamic_rezo_enable != 0 {
        "DynamicRezo Idle"
    } else {
        "DynamicRezo OFF"
    };
    match info.upscale_type {
        2 => {
            if !info.dynamic_rezo_active && scale_pct >= 100 {
                format!("NVIDIA DLSS (DLAA / Native, {dyn_tag}, Scale {scale_pct}%)")
            } else {
                let q = dlss_quality_label(info.dlss_quality);
                format!("NVIDIA DLSS ({q}, {dyn_tag}, Scale {scale_pct}%)")
            }
        }
        1 => format!("AMD FSR ({dyn_tag}, Scale {scale_pct}%)"),
        other => format!("Upscaler #{other} ({dyn_tag}, Scale {scale_pct}%)"),
    }
}

pub fn evaluate_option_parity(
    sample: &SyncedCameraSample,
    options: &RenderOptions,
    catalog: &WeatherCatalog,
) -> OptionParityReport {
    let mut report = OptionParityReport::default();

    if let Some(g) = sample.graphics {
        report.upscaler_summary = Some(format_upscaler_metadata(&g.upscaler));
        push_graphics_parity_rows(&mut report, g, sample, options);
    } else if let Some(ssao) = sample.housing_ssao {
        push_row(
            &mut report,
            "Housing SSAO",
            on_off(ssao).to_string(),
            on_off(options.postfx.enable_housing_ssao).to_string(),
            matched_or_diff(ssao == options.postfx.enable_housing_ssao),
        );
    }

    push_weather_and_env_rows(&mut report, sample, options, catalog);
    push_diagnostic_info_rows(&mut report, sample, options);
    report
}

fn push_graphics_parity_rows(
    report: &mut OptionParityReport,
    g: ClientGraphicsSample,
    sample: &SyncedCameraSample,
    options: &RenderOptions,
) {
    let client_gamma = decode_ffxiv_gamma(g.gamma_raw);
    push_row(
        report,
        "Gamma",
        format!("{} ({client_gamma:.2})", g.gamma_raw),
        format!("{:.2}", options.postfx.gamma),
        matched_or_diff((client_gamma - options.postfx.gamma).abs() <= 0.025),
    );

    let (c_gtao_on, c_gtao_q) = map_ffxiv_ssao(g.ssao);
    let a_gtao_q = if options.postfx.enable_gtao {
        options.postfx.gtao_quality
    } else {
        GtaoQuality::Off
    };
    let a_gtao_on = options.postfx.enable_gtao && options.postfx.gtao_quality != GtaoQuality::Off;
    push_row(
        report,
        "SSAO / GTAO",
        ffxiv_ssao_label(g.ssao).to_string(),
        if a_gtao_on {
            format!("{a_gtao_q:?}")
        } else {
            "Off".to_string()
        },
        matched_or_diff(c_gtao_on == a_gtao_on && (!c_gtao_on || c_gtao_q == a_gtao_q)),
    );

    let c_ssr = map_ffxiv_reflection(g.reflection_type);
    push_row(
        report,
        "SSR / Reflection",
        ffxiv_reflection_label(g.reflection_type).to_string(),
        format!("{:?}", options.postfx.ssr_quality),
        matched_or_diff(c_ssr == options.postfx.ssr_quality),
    );

    let c_bloom = g.glare > 0;
    push_row(
        report,
        "Glare / Bloom",
        ffxiv_glare_label(g.glare, g.glare_strong).to_string(),
        on_off(options.postfx.enable_bloom).to_string(),
        matched_or_diff(c_bloom == options.postfx.enable_bloom),
    );

    push_row(
        report,
        "Depth of Field",
        on_off(g.depth_of_field).to_string(),
        on_off(options.postfx.enable_dof).to_string(),
        matched_or_diff(g.depth_of_field == options.postfx.enable_dof),
    );

    push_row(
        report,
        "Vignetting",
        on_off(g.vignetting).to_string(),
        on_off(options.postfx.enable_vignette).to_string(),
        matched_or_diff(g.vignetting == options.postfx.enable_vignette),
    );

    let c_housing_ssao = sample
        .indoor
        .map(|i| i.housing_ssao_enable)
        .unwrap_or(g.housing_ssao_enable);
    push_row(
        report,
        "Housing SSAO",
        on_off(c_housing_ssao).to_string(),
        on_off(options.postfx.enable_housing_ssao).to_string(),
        matched_or_diff(c_housing_ssao == options.postfx.enable_housing_ssao),
    );

    // Strictly neutral informational rows (NEVER Diff, NEVER in diff_count).
    if let Some(summary) = &report.upscaler_summary {
        push_row(
            report,
            "Upscaler (참고)",
            summary.clone(),
            "Native (참고 정보)".to_string(),
            OptionParityState::InfoOnly,
        );
    }
    push_row(
        report,
        "Anti-Aliasing (참고)",
        ffxiv_aa_label(g.anti_aliasing).to_string(),
        format!(
            "TAA {} / FXAA {}",
            on_off(options.postfx.enable_taa),
            on_off(options.postfx.enable_fxaa)
        ),
        OptionParityState::InfoOnly,
    );
    push_row(
        report,
        "Radial Blur / POM (참고)",
        format!(
            "Radial {} / POM {}",
            on_off(g.radial_blur),
            if g.parallax_occlusion {
                "High"
            } else {
                "Normal"
            }
        ),
        "-".to_string(),
        OptionParityState::InfoOnly,
    );
}

fn push_weather_and_env_rows(
    report: &mut OptionParityReport,
    sample: &SyncedCameraSample,
    options: &RenderOptions,
    catalog: &WeatherCatalog,
) {
    if let Some(c_wid) = sample.weather_id {
        let supported = catalog.supports(c_wid);
        let state = if supported {
            matched_or_diff(options.atmosphere.weather_id == c_wid)
        } else {
            OptionParityState::InfoOnly
        };
        let suffix = if supported {
            ""
        } else {
            " (현재 구역 미지원)"
        };
        push_row(
            report,
            "Weather",
            format!("{}{suffix}", catalog.label(c_wid)),
            catalog.label(options.atmosphere.weather_id),
            state,
        );
    }
    if let Some(env) = sample.env {
        if env.is_weather_transitioning() {
            push_row(
                report,
                "Weather Transition",
                format!(
                    "{:.0}% ({:.1}/{:.1}s)",
                    env.transition_progress * 100.0,
                    env.current_transition_time,
                    env.active_transition_time
                ),
                "Instant".to_string(),
                OptionParityState::InfoOnly,
            );
        }
        if env.rain > 0.001 {
            push_row(
                report,
                "Rain Intensity",
                format!("{:.2}", env.rain),
                "-".to_string(),
                OptionParityState::InfoOnly,
            );
        }
        if env.color_filter_override_active {
            push_row(
                report,
                "ColorFilter Override",
                format!(
                    "ACTIVE (Strength {:.2}, Flag 0x{:02X})",
                    env.color_filter_override_strength, env.color_filter_override_flag
                ),
                "Off (GPose/이벤트 필터 주의)".to_string(),
                OptionParityState::InfoOnly,
            );
        }
    }
}

fn push_diagnostic_info_rows(
    report: &mut OptionParityReport,
    sample: &SyncedCameraSample,
    options: &RenderOptions,
) {
    if let Some(indoor) = sample.indoor
        && indoor.is_brightness_transitioning
    {
        push_row(
            report,
            "Brightness Transition",
            format!(
                "{:.2} -> {:.2}",
                indoor.brightness_current, indoor.brightness_target
            ),
            format!("lv {}", options.atmosphere.light_level),
            OptionParityState::InfoOnly,
        );
    }
    let indoor_str = sample
        .graphics
        .map(|g| if g.is_indoor { "Indoor" } else { "Outdoor" });
    let terr_str = sample
        .territory
        .and_then(|t| t.territory_type_id)
        .map(|id| format!("T={id}"));
    if indoor_str.is_some() || terr_str.is_some() {
        let client_val = match (terr_str, indoor_str) {
            (Some(t), Some(i)) => format!("{t} ({i})"),
            (Some(t), None) => t,
            (None, Some(i)) => i.to_string(),
            (None, None) => "-".to_string(),
        };
        let app_val = if options.atmosphere.is_indoor {
            "Indoor"
        } else {
            "Outdoor"
        };
        push_row(
            report,
            "Zone / Indoor (참고)",
            client_val,
            app_val.to_string(),
            OptionParityState::InfoOnly,
        );
    }
}

/// One-click "Match App Options to Client": applies actionable lighting/tonal/post options.
/// Strictly leaves upscaler, TAA, FXAA, and Godrays untouched.
pub fn apply_client_options_to_app(
    sample: &SyncedCameraSample,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
) -> MatchApplyReport {
    let mut report = MatchApplyReport::default();

    if let Some(g) = sample.graphics {
        options.postfx.gamma = decode_ffxiv_gamma(g.gamma_raw).clamp(0.5, 2.0);
        let (enable_gtao, gtao_quality) = map_ffxiv_ssao(g.ssao);
        options.postfx.enable_gtao = enable_gtao;
        options.postfx.gtao_quality = gtao_quality;
        options.postfx.ssr_quality = map_ffxiv_reflection(g.reflection_type);
        options.postfx.enable_bloom = g.glare > 0;
        options.postfx.glare_quality = match (g.glare, g.glare_strong) {
            (0, _) => GlareQuality::Off,
            (1, false) => GlareQuality::Normal,
            (_, true) | (2.., _) => GlareQuality::High,
        };
        options.postfx.enable_vignette = g.vignetting;
        options.postfx.enable_dof = g.depth_of_field;
        report.applied_count += 6;
    }

    if let Some(ssao) = sample
        .indoor
        .map(|i| i.housing_ssao_enable)
        .or_else(|| sample.graphics.map(|g| g.housing_ssao_enable))
        .or(sample.housing_ssao)
    {
        options.postfx.enable_housing_ssao = ssao;
        report.applied_count += 1;
    }

    if let Some(wid) = sample.weather_id {
        if catalog.supports(wid) {
            options.atmosphere.weather_id = wid;
            report.applied_count += 1;
        } else {
            report.weather_skipped_unsupported = Some(wid);
        }
    }

    if let Some(hour) = sample
        .eorzea_hour
        .or_else(|| sample.env.and_then(|e| e.day_time_hour()))
    {
        options.atmosphere.eorzea_hour = hour.rem_euclid(24.0);
        report.applied_count += 1;
    }

    if let Some(ll) = sample.light_level {
        options.atmosphere.light_level = ll.min(5);
        report.applied_count += 1;
    }

    report
}

fn push_row(
    report: &mut OptionParityReport,
    label: &'static str,
    client_value: String,
    app_value: String,
    state: OptionParityState,
) {
    if state == OptionParityState::Diff {
        report.diff_count += 1;
    }
    report.rows.push(OptionParityRow {
        label,
        client_value,
        app_value,
        state,
    });
}

fn matched_or_diff(matched: bool) -> OptionParityState {
    if matched {
        OptionParityState::Matched
    } else {
        OptionParityState::Diff
    }
}

fn on_off(v: bool) -> &'static str {
    if v { "ON" } else { "OFF" }
}
