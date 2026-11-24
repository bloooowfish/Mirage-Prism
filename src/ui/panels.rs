use crate::assets::env::WeatherCatalog;
use crate::renderer::camera::Camera;
use crate::renderer::{OutputLutMode, RenderOptions};

use super::editor::GLASS_MUTED;
use super::{CAMERA_PRESETS, UiActions, UiRenderContext};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SyncUiLocks {
    pub camera: bool,
    pub light_level: bool,
    pub eorzea_time: bool,
    pub weather: bool,
    pub housing_ssao: bool,
    pub write_control_active: bool,
}

pub(super) struct RenderDrawerArgs<'a> {
    pub frame: &'a UiRenderContext<'a>,
    pub camera: &'a Camera,
    pub options: &'a mut RenderOptions,
    pub locks: SyncUiLocks,
    pub actions: &'a mut UiActions,
    pub open_options_modal: &'a mut bool,
}

pub(super) fn draw_render_drawer(ui: &mut egui::Ui, args: &mut RenderDrawerArgs<'_>) {
    draw_header_stats(ui, args.frame, args.camera);
    draw_quick_action_bar(ui, args.actions, args.open_options_modal);
    egui::CollapsingHeader::new("조명 · 시간 · 날씨")
        .default_open(true)
        .show(ui, |ui| {
            draw_lighting_time_weather(ui, args.options, args.frame.weather_catalog, args.locks);
        });
    egui::CollapsingHeader::new("시네마틱 · DoF · 색각 LUT")
        .default_open(false)
        .show(ui, |ui| draw_cinematic_and_lut(ui, args.options));
    egui::CollapsingHeader::new("카메라 프리셋")
        .default_open(true)
        .show(ui, |ui| draw_camera_presets(ui, args.actions));
}

fn draw_header_stats(ui: &mut egui::Ui, frame: &UiRenderContext<'_>, camera: &Camera) {
    ui.label(
        egui::RichText::new(format!(
            "{:.1} FPS ({:.1} ms) · Draws {} · {:.2}M tris",
            frame.fps,
            frame.frame_ms,
            frame.draw_calls,
            frame.stats.triangles as f64 / 1_000_000.0
        ))
        .small()
        .color(GLASS_MUTED),
    );
    let sprint_suffix = if frame.sprint_active {
        " · 스프린트 ON"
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
    actions: &mut UiActions,
    open_options_modal: &mut bool,
) {
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("PNG 캡처 (F12)").clicked() {
            actions.screenshot = true;
        }
        if ui.small_button("설정 열기").clicked() {
            *open_options_modal = true;
        }
    });
    ui.separator();
}

fn draw_lighting_time_weather(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locks: SyncUiLocks,
) {
    if locks.write_control_active {
        ui.colored_label(
            egui::Color32::LIGHT_GREEN,
            "[실시간] 앱 -> FFXIV 제어 중 (변경 즉시 인게임 반영)",
        );
    } else if locks.eorzea_time || locks.light_level {
        ui.small("FFXIV 읽기 동기화 중 - 상단 '앱 -> 게임 제어'로 전환하세요.");
    }
    ui.add_enabled_ui(!locks.light_level, |ui| {
        let mut ui_bright = 5u8.saturating_sub(options.light_level.min(5)) as i32;
        if ui
            .add(egui::Slider::new(&mut ui_bright, 0..=5).text("실내 밝기"))
            .changed()
        {
            options.light_level = (5 - ui_bright.clamp(0, 5)) as u8;
        }
    });

    ui.add_enabled_ui(!locks.eorzea_time, |ui| {
        let et_total_min = (options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
        let et_h = (et_total_min / 60) % 24;
        let et_m = et_total_min % 60;
        ui.add(
            egui::Slider::new(&mut options.eorzea_hour, 0.0..=24.0)
                .step_by(0.25)
                .text(format!("시간 {et_h:02}:{et_m:02}")),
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

    draw_weather_selector(ui, options, catalog, locks.weather);

    ui.add(
        egui::Slider::new(&mut options.exposure, 0.2..=3.0)
            .step_by(0.05)
            .text("노출"),
    );
    ui.add(
        egui::Slider::new(&mut options.gamma, 0.5..=2.0)
            .step_by(0.05)
            .text("감마"),
    );
    ui.add(
        egui::Slider::new(&mut options.soft_focus, 0.0..=1.0)
            .step_by(0.05)
            .text("소프트 포커스"),
    );
    ui.add(
        egui::Slider::new(&mut options.chromatic_aberration, 0.0..=1.0)
            .step_by(0.05)
            .text("색수차"),
    );
    ui.checkbox(&mut options.enable_auto_exposure, "자동 노출 [U]");
}

fn draw_weather_selector(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locked: bool,
) {
    if catalog.zone_weathers.len() > 1 {
        let combo_w = (ui.available_width() - 48.0).clamp(88.0, 176.0);
        ui.add_enabled_ui(!locked, |ui| {
            egui::ComboBox::from_label("날씨")
                .width(combo_w)
                .selected_text(catalog.label(options.weather_id))
                .show_ui(ui, |ui| {
                    for w in &catalog.zone_weathers {
                        ui.selectable_value(&mut options.weather_id, w.id, catalog.label(w.id));
                    }
                });
        });
    } else {
        ui.label(format!(
            "날씨: {} (단일 날씨 구역)",
            catalog.label(options.weather_id)
        ));
    }
}

fn draw_cinematic_and_lut(ui: &mut egui::Ui, options: &mut RenderOptions) {
    ui.checkbox(&mut options.enable_dof, "피사계 심도 (DoF)");
    ui.add_enabled(
        options.enable_dof,
        egui::Slider::new(&mut options.dof_focus_dist, 0.3..=50.0)
            .step_by(0.1)
            .text("초점 (m)"),
    );
    ui.add_enabled(
        options.enable_dof,
        egui::Slider::new(&mut options.dof_aperture, 1.0..=16.0)
            .step_by(0.1)
            .text("조리개"),
    );
    ui.checkbox(&mut options.enable_motion_blur, "모션 블러");
    ui.add_enabled(
        options.enable_motion_blur,
        egui::Slider::new(&mut options.motion_blur_strength, 0.0..=2.0)
            .step_by(0.05)
            .text("블러 강도"),
    );
    ui.checkbox(&mut options.enable_godrays, "빛번짐 (Godrays)");
    ui.horizontal_wrapped(|ui| {
        ui.label("색각 LUT:");
        ui.selectable_value(&mut options.output_lut_mode, OutputLutMode::Off, "Off");
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Deuteranopia,
            "적록(D)",
        );
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Protanopia,
            "적색(P)",
        );
        ui.selectable_value(
            &mut options.output_lut_mode,
            OutputLutMode::Tritanopia,
            "청황(T)",
        );
    });
    if options.output_lut_mode != OutputLutMode::Off {
        ui.add(
            egui::Slider::new(&mut options.output_lut_strength, 0.0..=1.0)
                .step_by(0.05)
                .text("LUT 강도"),
        );
    }
}

fn draw_camera_presets(ui: &mut egui::Ui, actions: &mut UiActions) {
    ui.horizontal_wrapped(|ui| {
        for preset in CAMERA_PRESETS {
            if ui.small_button(preset.label).clicked() {
                actions.apply_preset = Some(preset);
            }
        }
    });
}
