use crate::assets::env::WeatherCatalog;
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::renderer::camera::Camera;
use crate::renderer::{OutputLutMode, RenderOptions};

#[cfg(any(debug_assertions, feature = "debug-compare"))]
use super::UiRenderContext;
use super::editor::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimePreset {
    Dawn,
    Noon,
    Dusk,
    Midnight,
    Custom,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SyncUiLocks {
    pub camera: bool,
    pub light_level: bool,
    pub eorzea_time: bool,
    pub weather: bool,
    pub housing_ssao: bool,
    pub write_control_active: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct RenderDrawerFrame<'a> {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub fps: f32,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub frame_ms: f32,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub draw_calls: usize,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub triangles: usize,
    pub weather_catalog: &'a WeatherCatalog,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub sprint_active: bool,
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
impl<'a> RenderDrawerFrame<'a> {
    pub(crate) fn from_ui_context(frame: &'a UiRenderContext<'a>) -> Self {
        Self {
            fps: frame.fps,
            frame_ms: frame.frame_ms,
            draw_calls: frame.draw_calls,
            triangles: frame.stats.triangles,
            weather_catalog: frame.weather_catalog,
            sprint_active: frame.sprint_active,
        }
    }
}

pub(crate) struct RenderDrawerArgs<'a> {
    pub frame: RenderDrawerFrame<'a>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub camera: &'a Camera,
    pub options: &'a mut RenderOptions,
    pub active_scope: ZoneScope,
    pub locks: SyncUiLocks,
    pub ui_lang: UiLanguage,
}

pub(crate) fn draw_render_drawer(ui: &mut egui::Ui, args: &mut RenderDrawerArgs<'_>) {
    let lang = args.ui_lang;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    {
        draw_header_stats(ui, args.frame, args.camera, lang);
        theme::hairline(ui);
    }
    egui::CollapsingHeader::new(lang.t("panels.render.lighting_time_weather"))
        .id_salt("mp_render_lighting_hdr")
        .default_open(true)
        .show(ui, |ui| {
            draw_lighting_time_weather(
                ui,
                args.options,
                args.active_scope,
                args.frame.weather_catalog,
                args.locks,
                lang,
            );
        });
    egui::CollapsingHeader::new(lang.t("panels.render.camera_fx_color_filtering"))
        .id_salt("mp_render_fx_hdr")
        .default_open(false)
        .show(ui, |ui| draw_cinematic_and_lut(ui, args.options, lang));
}

fn paint_truncated_label(
    ui: &egui::Ui,
    rect: egui::Rect,
    text: &str,
    font_id: egui::FontId,
    color: egui::Color32,
) {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: rect.width().max(20.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let pos = egui::Pos2::new(rect.left(), rect.center().y - galley.size().y * 0.5);
    ui.painter().with_clip_rect(rect).galley(pos, galley, color);
}

fn draw_labeled_slider(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> egui::Response {
    let avail_w = ui.available_width().max(80.0);
    let body_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(14.0));
    let body_h = body_font.size.max(11.0);
    let label_color = if ui.is_enabled() {
        theme::GLASS_TEXT_DIM
    } else {
        theme::GLASS_DISABLED
    };
    let drag_reserve = (body_h * 3.8 + 18.0).max(58.0);

    if avail_w < 210.0 {
        let row_h = (body_h + 2.0).ceil();
        let (row_rect, label_resp) =
            ui.allocate_exact_size(egui::Vec2::new(avail_w, row_h), egui::Sense::hover());
        paint_truncated_label(ui, row_rect, label, body_font, label_color);
        label_resp.on_hover_ui(|ui| {
            ui.label(label);
        });
        let resp = ui
            .scope(|ui| {
                ui.spacing_mut().slider_width = (avail_w - drag_reserve).max(60.0);
                ui.add(slider)
            })
            .inner;
        ui.add_space(theme::sp::XS);
        return resp;
    }

    let row_h = theme::control_h(ui).max(body_h + 2.0);
    let label_w = (avail_w * 0.42).clamp(64.0, 118.0);
    let ctrl_w = (avail_w - label_w - theme::sp::M).max(60.0);
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::M;
            let (label_rect, label_resp) =
                ui.allocate_exact_size(egui::Vec2::new(label_w, row_h), egui::Sense::hover());
            paint_truncated_label(ui, label_rect, label, body_font, label_color);
            label_resp.on_hover_ui(|ui| {
                ui.label(label);
            });
            ui.allocate_ui_with_layout(
                egui::Vec2::new(ctrl_w, row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().slider_width = (ctrl_w - drag_reserve).max(40.0);
                    ui.add(slider)
                },
            )
            .inner
        })
        .inner;
    ui.add_space(theme::sp::XS);
    resp
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
fn draw_header_stats(
    ui: &mut egui::Ui,
    frame: RenderDrawerFrame<'_>,
    camera: &Camera,
    lang: UiLanguage,
) {
    let sprint_short = if frame.sprint_active {
        format!(" · {}", lang.t("panels.debug.sprint"))
    } else {
        String::new()
    };
    let summary = format!(
        "{:.0} FPS · {}d · {:.2}M · ({:.1}, {:.1}, {:.1}){sprint_short}",
        frame.fps,
        frame.draw_calls,
        frame.triangles as f64 / 1_000_000.0,
        camera.pos.x,
        camera.pos.y,
        camera.pos.z,
    );
    let resp = ui.add(
        egui::Label::new(
            egui::RichText::new(summary)
                .small()
                .color(theme::GLASS_MUTED),
        )
        .truncate(),
    );
    resp.on_hover_ui(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "{:.1} FPS ({:.1} ms) · Draws {} · {:.2}M tris",
                frame.fps,
                frame.frame_ms,
                frame.draw_calls,
                frame.triangles as f64 / 1_000_000.0,
            ))
            .small(),
        );
        let sprint_suffix = if frame.sprint_active {
            format!(" · {}", lang.t("panels.debug.sprint_on"))
        } else {
            String::new()
        };
        ui.label(
            egui::RichText::new(format!(
                "Cam ({:.2}, {:.2}, {:.2}){sprint_suffix}",
                camera.pos.x, camera.pos.y, camera.pos.z
            ))
            .small(),
        );
    });
}

fn draw_live_sync_badge(ui: &mut egui::Ui, lang: UiLanguage) {
    let text = lang.t("panels.sync.live_badge");
    let tip = lang.t("panels.sync.live_tip");
    let resp = theme::banner_frame(theme::GLASS_OK.gamma_multiply(0.65))
        .inner_margin(egui::Margin::symmetric(
            theme::sp::M as i8,
            theme::sp::S as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.0, theme::GLASS_OK);
                ui.add(
                    egui::Label::new(egui::RichText::new(text).small().color(theme::GLASS_OK))
                        .truncate(),
                );
            });
        })
        .response;
    resp.on_hover_text(tip);
}

fn draw_lighting_time_weather(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    active_scope: ZoneScope,
    catalog: &WeatherCatalog,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    if locks.write_control_active {
        draw_live_sync_badge(ui, lang);
        ui.add_space(theme::sp::S);
    } else if locks.eorzea_time || (active_scope == ZoneScope::Interior && locks.light_level) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(lang.t("panels.sync.read_only_hint"))
                    .small()
                    .color(theme::GLASS_MUTED),
            )
            .wrap(),
        );
        ui.add_space(theme::sp::S);
    }

    if active_scope == ZoneScope::Interior {
        draw_indoor_brightness_controls(ui, options, locks.light_level, lang);
    }
    draw_eorzea_time_controls(ui, options, locks.eorzea_time, lang);

    if active_scope == ZoneScope::Exterior || catalog.zone_weathers.len() > 1 {
        ui.add_space(theme::sp::S);
        draw_weather_selector(ui, options, catalog, locks.weather, lang);
    }
    theme::hairline(ui);

    draw_labeled_slider(
        ui,
        lang.t("panels.render.exposure"),
        egui::Slider::new(&mut options.exposure, 0.2..=3.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.t("panels.render.gamma"),
        egui::Slider::new(&mut options.gamma, 0.5..=2.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.t("panels.render.soft_focus"),
        egui::Slider::new(&mut options.soft_focus, 0.0..=1.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.t("panels.render.chromatic_aberration"),
        egui::Slider::new(&mut options.chromatic_aberration, 0.0..=1.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    ui.checkbox(
        &mut options.enable_auto_exposure,
        lang.t("panels.render.auto_exposure"),
    );
}

fn draw_indoor_brightness_controls(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locked: bool,
    lang: UiLanguage,
) {
    ui.add_enabled_ui(!locked, |ui| {
        let mut ui_bright = 5u8.saturating_sub(options.light_level.min(5)) as i32;
        if draw_labeled_slider(
            ui,
            lang.t("panels.render.indoor_lighting"),
            egui::Slider::new(&mut ui_bright, 0..=5).suffix(" / 5"),
        )
        .changed()
        {
            options.light_level = (5 - ui_bright.clamp(0, 5)) as u8;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            let is_full_bright = options.light_level == 0;
            let is_dark = options.light_level >= 5;
            if theme::toned_button(
                ui,
                lang.t("panels.render.full_bright"),
                theme::ButtonTone::Secondary,
                is_full_bright,
                !locked,
            )
            .clicked()
            {
                options.light_level = 0;
            }
            if theme::toned_button(
                ui,
                lang.t("panels.render.lights_off"),
                theme::ButtonTone::Secondary,
                is_dark,
                !locked,
            )
            .clicked()
            {
                options.light_level = 5;
            }
        });
    });
    ui.add_space(theme::sp::S);
}

fn parse_eorzea_time_input(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if let Some((hh, mm)) = trimmed.split_once(':') {
        let h: f64 = hh.trim().parse().ok()?;
        let m: f64 = mm.trim().parse().ok()?;
        return Some((h + m / 60.0).rem_euclid(24.0));
    }
    trimmed.parse::<f64>().ok().map(|v| v.rem_euclid(24.0))
}

fn eorzea_hour_to_preset(hour: f32) -> TimePreset {
    let wrapped = hour.rem_euclid(24.0);
    if (wrapped - 7.0).abs() < 0.05 {
        TimePreset::Dawn
    } else if (wrapped - 12.0).abs() < 0.05 {
        TimePreset::Noon
    } else if (wrapped - 17.5).abs() < 0.05 {
        TimePreset::Dusk
    } else if wrapped < 0.05 || (24.0 - wrapped) < 0.05 {
        TimePreset::Midnight
    } else {
        TimePreset::Custom
    }
}

fn draw_eorzea_time_controls(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locked: bool,
    lang: UiLanguage,
) {
    ui.add_enabled_ui(!locked, |ui| {
        draw_labeled_slider(
            ui,
            lang.t("panels.render.eorzea_time"),
            egui::Slider::new(&mut options.eorzea_hour, 0.0..=24.0)
                .step_by(0.25)
                .custom_formatter(|v, _| {
                    let mins = (v.rem_euclid(24.0) * 60.0).round() as u32;
                    format!("{:02}:{:02}", (mins / 60) % 24, mins % 60)
                })
                .custom_parser(parse_eorzea_time_input),
        );
        let mut preset = eorzea_hour_to_preset(options.eorzea_hour);
        let items = [
            (
                TimePreset::Dawn,
                "07:00",
                lang.t("panels.render.time_dawn_tip"),
            ),
            (
                TimePreset::Noon,
                "12:00",
                lang.t("panels.render.time_noon_tip"),
            ),
            (
                TimePreset::Dusk,
                "17:30",
                lang.t("panels.render.time_dusk_tip"),
            ),
            (
                TimePreset::Midnight,
                "00:00",
                lang.t("panels.render.time_midnight_tip"),
            ),
        ];
        if theme::segmented(ui, &mut preset, &items) {
            options.eorzea_hour = match preset {
                TimePreset::Dawn => 7.0,
                TimePreset::Noon => 12.0,
                TimePreset::Dusk => 17.5,
                TimePreset::Midnight | TimePreset::Custom => 0.0,
            };
        }
    });
}

fn draw_weather_selector(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locked: bool,
    lang: UiLanguage,
) {
    let weather_lbl = lang.t("panels.render.weather");
    if catalog.zone_weathers.len() > 1 {
        let avail_w = ui.available_width().max(80.0);
        ui.add_enabled_ui(!locked, |ui| {
            let label_w = (avail_w * 0.34).clamp(44.0, 84.0);
            theme::labeled_row(ui, weather_lbl, label_w, |ui, ctrl_w| {
                egui::ComboBox::from_id_salt("mp_render_weather")
                    .width(ctrl_w)
                    .truncate()
                    .selected_text(catalog.label(options.weather_id))
                    .show_ui(ui, |ui| {
                        for w in &catalog.zone_weathers {
                            ui.selectable_value(&mut options.weather_id, w.id, catalog.label(w.id));
                        }
                    });
            });
        });
    } else {
        let single_suffix = lang.t("panels.render.single_weather_zone");
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "{weather_lbl}: {} {single_suffix}",
                    catalog.label(options.weather_id)
                ))
                .small()
                .color(theme::GLASS_MUTED),
            )
            .wrap(),
        );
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

fn draw_color_filter_selector(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    let label = lang.t("panels.color_filter.label");
    let avail_w = ui.available_width().max(80.0);
    let label_w = (avail_w * 0.34).clamp(44.0, 96.0);
    theme::labeled_row(ui, label, label_w, |ui, ctrl_w| {
        egui::ComboBox::from_id_salt("mp_render_color_filter")
            .width(ctrl_w)
            .truncate()
            .selected_text(color_filter_label(options.output_lut_mode, lang))
            .show_ui(ui, |ui| {
                for mode in [
                    OutputLutMode::Off,
                    OutputLutMode::Protanopia,
                    OutputLutMode::Deuteranopia,
                    OutputLutMode::Tritanopia,
                ] {
                    ui.selectable_value(
                        &mut options.output_lut_mode,
                        mode,
                        color_filter_label(mode, lang),
                    );
                }
            });
    });
    if options.output_lut_mode != OutputLutMode::Off {
        draw_labeled_slider(
            ui,
            lang.t("panels.color_filter.range"),
            egui::Slider::new(&mut options.output_lut_strength, 0.0..=1.0)
                .step_by(0.05)
                .fixed_decimals(2),
        );
    }
}

fn draw_cinematic_and_lut(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    ui.checkbox(&mut options.enable_dof, lang.t("panels.fx.dof"))
        .on_hover_text(lang.t("panels.fx.dof_tip"));
    if options.enable_dof {
        draw_labeled_slider(
            ui,
            lang.t("panels.fx.focus_distance"),
            egui::Slider::new(&mut options.dof_focus_dist, 0.3..=50.0)
                .step_by(0.1)
                .fixed_decimals(1)
                .suffix(" m"),
        );
        draw_labeled_slider(
            ui,
            lang.t("panels.fx.aperture"),
            egui::Slider::new(&mut options.dof_aperture, 1.0..=16.0)
                .step_by(0.1)
                .fixed_decimals(1)
                .prefix("f/"),
        );
    }
    ui.checkbox(
        &mut options.enable_motion_blur,
        lang.t("panels.fx.motion_blur"),
    );
    if options.enable_motion_blur {
        draw_labeled_slider(
            ui,
            lang.t("panels.fx.blur_strength"),
            egui::Slider::new(&mut options.motion_blur_strength, 0.0..=2.0)
                .step_by(0.05)
                .fixed_decimals(2),
        );
    }
    ui.checkbox(&mut options.enable_godrays, lang.t("panels.fx.godrays"));
    draw_color_filter_selector(ui, options, lang);
}
