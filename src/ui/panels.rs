use crate::assets::env::WeatherCatalog;
use crate::i18n::UiLanguage;
use crate::renderer::camera::Camera;
use crate::renderer::{OutputLutMode, RenderOptions};
use crate::scene::ids::ZoneScope;

use super::editor::{GLASS_MUTED, GLASS_TEXT};
use super::{UiActions, UiRenderContext};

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
    pub fps: f32,
    pub frame_ms: f32,
    pub draw_calls: usize,
    pub triangles: usize,
    pub weather_catalog: &'a WeatherCatalog,
    pub sprint_active: bool,
}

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
    pub camera: &'a Camera,
    pub options: &'a mut RenderOptions,
    pub active_scope: ZoneScope,
    pub locks: SyncUiLocks,
    pub ui_lang: UiLanguage,
    pub actions: &'a mut UiActions,
    pub open_options_modal: &'a mut bool,
}

pub(crate) fn draw_render_drawer(ui: &mut egui::Ui, args: &mut RenderDrawerArgs<'_>) {
    let lang = args.ui_lang;
    draw_header_stats(ui, args.frame, args.camera, lang);
    draw_quick_action_bar(ui, lang, args.actions, args.open_options_modal);
    egui::CollapsingHeader::new(lang.pick(
        "조명 · 시간 · 날씨",
        "Lighting, Time & Weather",
        "照明・時間・天候",
    ))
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
    egui::CollapsingHeader::new(lang.pick(
        "카메라 효과 · 색각 보정",
        "Camera FX & Colorblind Filter",
        "カメラ効果・色覚補正",
    ))
    .id_salt("mp_render_fx_hdr")
    .default_open(false)
    .show(ui, |ui| draw_cinematic_and_lut(ui, args.options, lang));
}

fn draw_labeled_slider(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> egui::Response {
    let avail_w = ui.available_width().max(80.0);
    let body_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(14.0));
    let body_h = body_font.size.max(14.0);
    let row_h = (body_h + 2.0).ceil();

    let (row_rect, _) =
        ui.allocate_exact_size(egui::Vec2::new(avail_w, row_h), egui::Sense::hover());
    let text_color = if ui.is_enabled() {
        GLASS_TEXT
    } else {
        GLASS_MUTED
    };
    let mut job = egui::text::LayoutJob::single_section(
        label.to_owned(),
        egui::TextFormat {
            font_id: body_font,
            color: text_color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: row_rect.width().max(20.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let label_galley = ui.painter().layout_job(job);
    let label_pos = egui::Pos2::new(
        row_rect.left(),
        row_rect.center().y - label_galley.size().y * 0.5,
    );
    ui.painter()
        .with_clip_rect(row_rect)
        .galley(label_pos, label_galley, text_color);

    let drag_reserve = (body_h * 4.2 + 20.0).max(66.0);
    let resp = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = (avail_w - drag_reserve).max(60.0);
            ui.add(slider)
        })
        .inner;
    ui.add_space(2.0);
    resp
}

fn draw_header_stats(
    ui: &mut egui::Ui,
    frame: RenderDrawerFrame<'_>,
    camera: &Camera,
    lang: UiLanguage,
) {
    ui.label(
        egui::RichText::new(format!(
            "{:.1} FPS ({:.1} ms) · Draws {} · {:.2}M tris",
            frame.fps,
            frame.frame_ms,
            frame.draw_calls,
            frame.triangles as f64 / 1_000_000.0
        ))
        .small()
        .color(GLASS_MUTED),
    );
    let sprint_suffix = if frame.sprint_active {
        lang.pick(" · 스프린트 ON", " · Sprint ON", " · スプリント ON")
    } else {
        ""
    };
    ui.label(
        egui::RichText::new(format!(
            "Cam ({:.2}, {:.2}, {:.2}){sprint_suffix}",
            camera.pos.x, camera.pos.y, camera.pos.z
        ))
        .small()
        .color(GLASS_MUTED),
    );
}

fn draw_quick_action_bar(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    actions: &mut UiActions,
    open_options_modal: &mut bool,
) {
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .small_button(lang.pick("PNG 캡처 (F12)", "Capture PNG (F12)", "PNG撮影 (F12)"))
            .clicked()
        {
            actions.screenshot = true;
        }
        if ui
            .small_button(lang.pick("설정 열기", "Settings", "設定を開く"))
            .clicked()
        {
            *open_options_modal = true;
        }
    });
    ui.separator();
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
        ui.colored_label(
            egui::Color32::LIGHT_GREEN,
            lang.pick(
                "[실시간] 앱 -> FFXIV 제어 중 (변경 즉시 인게임 반영)",
                "[Live] App -> FFXIV control active (changes apply in-game)",
                "[リアルタイム] アプリ -> FFXIV 制御中 (変更を即時反映)",
            ),
        );
    } else if locks.eorzea_time || (active_scope == ZoneScope::Interior && locks.light_level) {
        ui.small(lang.pick(
            "FFXIV 읽기 동기화 중 - 상단 '앱 -> 게임 제어'로 전환하세요.",
            "FFXIV read sync active — switch to App -> Game control above.",
            "FFXIV 読取同期中 — 上部で「アプリ -> ゲーム制御」へ切替してください。",
        ));
    }

    if active_scope == ZoneScope::Interior {
        draw_indoor_brightness_controls(ui, options, locks.light_level, lang);
    }
    draw_eorzea_time_controls(ui, options, locks.eorzea_time, lang);

    if active_scope == ZoneScope::Exterior || catalog.zone_weathers.len() > 1 {
        ui.add_space(4.0);
        draw_weather_selector(ui, options, catalog, locks.weather, lang);
    }
    ui.add_space(4.0);

    draw_labeled_slider(
        ui,
        lang.pick("노출", "Exposure", "露出"),
        egui::Slider::new(&mut options.exposure, 0.2..=3.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.pick("감마", "Gamma", "ガンマ"),
        egui::Slider::new(&mut options.gamma, 0.5..=2.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.pick("소프트 포커스", "Soft Focus", "ソフトフォーカス"),
        egui::Slider::new(&mut options.soft_focus, 0.0..=1.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    draw_labeled_slider(
        ui,
        lang.pick("색수차", "Chromatic Aberration", "色収差"),
        egui::Slider::new(&mut options.chromatic_aberration, 0.0..=1.0)
            .step_by(0.05)
            .fixed_decimals(2),
    );
    ui.checkbox(
        &mut options.enable_auto_exposure,
        lang.pick("자동 노출", "Auto Exposure", "自動露出"),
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
            lang.pick("실내 밝기", "Indoor Lighting", "室内の明るさ"),
            egui::Slider::new(&mut ui_bright, 0..=5).suffix(" / 5"),
        )
        .changed()
        {
            options.light_level = (5 - ui_bright.clamp(0, 5)) as u8;
        }
        ui.horizontal_wrapped(|ui| {
            let is_full_bright = options.light_level == 0;
            let is_dark = options.light_level >= 5;
            if ui
                .selectable_label(
                    is_full_bright,
                    lang.pick("최대 밝기", "Full Bright", "最大照度"),
                )
                .clicked()
            {
                options.light_level = 0;
            }
            if ui
                .selectable_label(is_dark, lang.pick("소등", "Lights Off", "消灯"))
                .clicked()
            {
                options.light_level = 5;
            }
        });
    });
    ui.add_space(4.0);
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

fn draw_eorzea_time_controls(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locked: bool,
    lang: UiLanguage,
) {
    ui.add_enabled_ui(!locked, |ui| {
        draw_labeled_slider(
            ui,
            lang.pick("에오르제아 시간", "Eorzea Time", "エオルゼア時間"),
            egui::Slider::new(&mut options.eorzea_hour, 0.0..=24.0)
                .step_by(0.25)
                .custom_formatter(|v, _| {
                    let mins = (v.rem_euclid(24.0) * 60.0).round() as u32;
                    format!("{:02}:{:02}", (mins / 60) % 24, mins % 60)
                })
                .custom_parser(parse_eorzea_time_input),
        );
        ui.horizontal_wrapped(|ui| {
            for (label, hr) in [
                ("07:00", 7.0),
                ("12:00", 12.0),
                ("17:30", 17.5),
                ("00:00", 0.0),
            ] {
                if ui.small_button(label).clicked() {
                    options.eorzea_hour = hr;
                }
            }
        });
    });
}

fn draw_weather_selector(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locked: bool,
    lang: UiLanguage,
) {
    let weather_lbl = lang.pick("날씨", "Weather", "天候");
    if catalog.zone_weathers.len() > 1 {
        let combo_w = ui.available_width().max(80.0);
        ui.add_enabled_ui(!locked, |ui| {
            ui.label(egui::RichText::new(weather_lbl).small().color(GLASS_MUTED));
            egui::ComboBox::from_id_salt("mp_render_weather")
                .width(combo_w)
                .truncate()
                .selected_text(catalog.label(options.weather_id))
                .show_ui(ui, |ui| {
                    for w in &catalog.zone_weathers {
                        ui.selectable_value(&mut options.weather_id, w.id, catalog.label(w.id));
                    }
                });
        });
    } else {
        let single_suffix = lang.pick(
            "(단일 날씨 구역)",
            "(Single weather zone)",
            "(単一天候エリア)",
        );
        ui.add(
            egui::Label::new(format!(
                "{weather_lbl}: {} {single_suffix}",
                catalog.label(options.weather_id)
            ))
            .wrap(),
        );
    }
}

fn draw_cinematic_and_lut(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    ui.checkbox(
        &mut options.enable_dof,
        lang.pick(
            "피사계 심도 (배경 흐림)",
            "Depth of Field",
            "被写界深度 (背景ぼかし)",
        ),
    );
    ui.add_enabled_ui(options.enable_dof, |ui| {
        draw_labeled_slider(
            ui,
            lang.pick("초점 거리", "Focus Distance", "焦点距離"),
            egui::Slider::new(&mut options.dof_focus_dist, 0.3..=50.0)
                .step_by(0.1)
                .fixed_decimals(1)
                .suffix(" m"),
        );
        draw_labeled_slider(
            ui,
            lang.pick("조리개", "Aperture", "絞り (F値)"),
            egui::Slider::new(&mut options.dof_aperture, 1.0..=16.0)
                .step_by(0.1)
                .fixed_decimals(1)
                .prefix("f/"),
        );
    });
    ui.checkbox(
        &mut options.enable_motion_blur,
        lang.pick("모션 블러", "Motion Blur", "モーションブラー"),
    );
    ui.add_enabled_ui(options.enable_motion_blur, |ui| {
        draw_labeled_slider(
            ui,
            lang.pick("블러 강도", "Blur Strength", "ブラー強度"),
            egui::Slider::new(&mut options.motion_blur_strength, 0.0..=2.0)
                .step_by(0.05)
                .fixed_decimals(2),
        );
    });
    ui.checkbox(
        &mut options.enable_godrays,
        lang.pick("화면 빛번짐 효과", "Screen Light Bloom", "画面ライトグレア"),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(lang.pick("색각 보정:", "Colorblind:", "色覚補正:"));
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Off,
            lang.pick("끄기", "Off", "オフ"),
        );
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Deuteranopia,
            lang.pick("적록(D)", "Deutan", "緑弱(D)"),
        );
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Protanopia,
            lang.pick("적색(P)", "Protan", "赤弱(P)"),
        );
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Tritanopia,
            lang.pick("청황(T)", "Tritan", "青弱(T)"),
        );
    });
    if options.output_lut_mode != OutputLutMode::Off {
        draw_labeled_slider(
            ui,
            lang.pick("보정 강도", "Filter Strength", "補正強度"),
            egui::Slider::new(&mut options.output_lut_strength, 0.0..=1.0)
                .step_by(0.05)
                .fixed_decimals(2),
        );
    }
}
