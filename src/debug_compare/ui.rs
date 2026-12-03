use std::path::Path;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::renderer::RenderOptions;
use crate::renderer::camera::{Camera, vfov_rad_to_hfov16x9_deg};

use super::ffxiv_sync::SyncedCameraSample;
use super::ffxiv_sync::options::{
    OptionParityState, apply_client_options_to_app, evaluate_option_parity,
};
use super::ref_overlay::RefOverlayMode;
use super::{CompareRequest, DebugCompareState, format_compare_cli_args};

pub(super) fn draw_debug_compare_panel(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    device: &ID3D11Device,
    camera: &Camera,
    options: &mut RenderOptions,
    viewport_size: [u32; 2],
) -> Option<CompareRequest> {
    let mut request = None;
    let header = egui::CollapsingHeader::new("[DEBUG] FFXIV A/B 연동 & 제어")
        .default_open(state.auto_open_ui || state.sync_enabled || state.ref_overlay.has_ref());
    header.show(ui, |ui| {
        draw_sync_controls(state, ui);
        if state.sync_enabled {
            draw_write_control_section(state, ui, options);
        }
        ui.separator();
        draw_pair_capture_section(state, ui, &mut request);
        if let Some(sample) = state.last_sync_sample {
            ui.separator();
            draw_camera_aspect_and_warnings(ui, &sample, viewport_size, &mut request);
            draw_client_env_summary(state, ui, &sample);
            draw_upscaler_info(ui, &sample);
            draw_option_parity_and_match(state, ui, &sample, options);
        }
        draw_ref_overlay_section(state, ui, device, camera, options, &mut request);
    });
    ui.separator();
    request
}

fn draw_pair_capture_section(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    request: &mut Option<CompareRequest>,
) {
    ui.horizontal(|ui| {
        if ui
            .button("A/B 동시 촬영 (Ctrl+F12)")
            .on_hover_text(
                "FFXIV 게임 화면과 Mirage Prism 화면(UI 제외)을 동시에 촬영해 저장합니다",
            )
            .clicked()
        {
            *request = Some(CompareRequest::CapturePair);
        }
        if ui.small_button("폴더 선택...").clicked() {
            *request = Some(CompareRequest::PickPairDir);
        }
    });
    ui.horizontal(|ui| {
        ui.small("저장 폴더:");
        ui.add(
            egui::TextEdit::singleline(&mut state.pair_dir_input)
                .desired_width(205.0)
                .hint_text("captures/AB-pair"),
        );
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.f12_captures_pair, "F12도 동시 촬영");
        ui.checkbox(&mut state.pair_auto_load_ref, "촬영 후 오버레이 로드");
        ui.checkbox(&mut state.pair_save_meta, "메타(.txt) 저장");
    });
    if let Some((ok, msg)) = &state.pair_status {
        let color = if *ok {
            egui::Color32::LIGHT_GREEN
        } else {
            egui::Color32::LIGHT_RED
        };
        ui.colored_label(color, msg);
    }
}

fn draw_sync_controls(state: &mut DebugCompareState, ui: &mut egui::Ui) {
    let mut sync = state.sync_enabled;
    if ui
        .checkbox(&mut sync, "FFXIV 실시간 동기화 [F10]")
        .changed()
    {
        state.set_sync_enabled(sync);
    }
    ui.small(format!("상태: {}", state.sync_client.status()));
}

fn draw_camera_aspect_and_warnings(
    ui: &mut egui::Ui,
    sample: &SyncedCameraSample,
    viewport_size: [u32; 2],
    request: &mut Option<CompareRequest>,
) {
    ui.label(format!(
        "FFXIV: Pos({:.2}, {:.2}, {:.2}) | FOV {:.1}° | Aspect {:.3}",
        sample.pos.x,
        sample.pos.y,
        sample.pos.z,
        vfov_rad_to_hfov16x9_deg(sample.fov_y_rad),
        sample.aspect
    ));
    if sample.aspect.is_finite() && sample.aspect > 0.1 {
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("게임 비율 창 맞춤")
                .on_hover_text(
                    "현재 모니터 작업 영역 안에서 FFXIV와 같은 비율로 창 크기를 맞춥니다",
                )
                .clicked()
            {
                *request = Some(CompareRequest::FitWindowedAspect(sample.aspect));
            }
            if ui
                .small_button("게임 비율 보더리스")
                .on_hover_text("현재 모니터에서 FFXIV 비율에 맞춘 테두리 없는 창으로 전환합니다")
                .clicked()
            {
                *request = Some(CompareRequest::FitBorderlessAspect(sample.aspect));
            }
        });
    }
    draw_viewport_warnings(ui, sample, viewport_size[0], viewport_size[1]);
}

fn draw_viewport_warnings(
    ui: &mut egui::Ui,
    sample: &SyncedCameraSample,
    viewport_w: u32,
    viewport_h: u32,
) {
    let vp_aspect = viewport_w.max(1) as f32 / viewport_h.max(1) as f32;
    let aspect_rel_diff = ((sample.aspect - vp_aspect) / vp_aspect).abs();
    if aspect_rel_diff > 0.02 {
        ui.colored_label(
            egui::Color32::YELLOW,
            format!(
                "창 종횡비 불일치: FFXIV {:.3} vs 뷰포트 {:.3}",
                sample.aspect, vp_aspect
            ),
        );
    }
    if sample.roll_deg.abs() > 0.5 {
        ui.colored_label(
            egui::Color32::YELLOW,
            format!(
                "FFXIV 카메라 Roll 기울어짐: {:.1}° (현재 뷰어는 Roll=0)",
                sample.roll_deg
            ),
        );
    }
}

fn draw_client_env_summary(
    state: &DebugCompareState,
    ui: &mut egui::Ui,
    sample: &SyncedCameraSample,
) {
    let et_str = match sample.eorzea_hour {
        Some(hr) => {
            let mins = ((hr.rem_euclid(24.0) * 60.0).round() as u32) % (24 * 60);
            format!("ET {:02}:{:02}", mins / 60, mins % 60)
        }
        None => "ET -".to_string(),
    };
    let weather_str = match sample.weather_id {
        Some(wid) => format!("W={}", state.weather_catalog.label(wid)),
        None => "W=-".to_string(),
    };
    let light_str = match sample.light_level {
        Some(ll) => format!("밝기 {} (lv {})", 5u8.saturating_sub(ll.min(5)), ll),
        None => "밝기 -".to_string(),
    };
    let ssao_str = match sample.housing_ssao {
        Some(true) => "SSAO ON",
        Some(false) => "SSAO OFF",
        None => "SSAO -",
    };
    ui.label(format!(
        "클라이언트: {et_str} | {weather_str} | {light_str} | {ssao_str}"
    ));

    if let Some(env) = sample.env
        && (env.color_filter_override_active || env.is_weather_transitioning() || env.rain > 0.001)
    {
        let mut notes = Vec::new();
        if env.is_weather_transitioning() {
            notes.push(format!("날씨 전환 {:.0}%", env.transition_progress * 100.0));
        }
        if env.rain > 0.001 {
            notes.push(format!("강수 {:.2}", env.rain));
        }
        if env.color_filter_override_active {
            notes.push(format!(
                "ColorFilter 오버라이드 활성 ({:.2})",
                env.color_filter_override_strength
            ));
        }
        ui.small(format!("환경 참고: {}", notes.join(" | ")));
    }
}

fn draw_upscaler_info(ui: &mut egui::Ui, sample: &SyncedCameraSample) {
    let Some(g) = sample.graphics else {
        return;
    };
    let info = super::ffxiv_sync::options::format_upscaler_metadata(&g.upscaler);
    ui.small(format!("업스케일러 참고: {info}"));
    ui.small("A/B 비교 기준: 업스케일러 차이 대신 조명·톤·구조 정합성 중심으로 비교합니다.");
}

fn draw_option_parity_and_match(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    sample: &SyncedCameraSample,
    options: &mut RenderOptions,
) {
    let report = evaluate_option_parity(sample, options, &state.weather_catalog);
    let summary_text = if report.diff_count == 0 {
        "그래픽 옵션 정합성: 일치".to_string()
    } else {
        format!("그래픽 옵션 정합성: {}개 항목 차이", report.diff_count)
    };

    ui.horizontal(|ui| {
        if ui.small_button("클라이언트 그래픽 옵션 맞추기").clicked() {
            let applied = apply_client_options_to_app(sample, options, &state.weather_catalog);
            state.match_status = Some(match applied.weather_skipped_unsupported {
                Some(wid) => format!(
                    "{}개 항목 반영 (날씨 {}는 현재 구역 미지원으로 유지)",
                    applied.applied_count,
                    state.weather_catalog.label(wid)
                ),
                None => format!("{}개 항목을 클라이언트에 맞춤", applied.applied_count),
            });
        }
        ui.small(summary_text);
    });

    if let Some(msg) = &state.match_status {
        ui.small(msg);
    }

    egui::CollapsingHeader::new("옵션 상세 비교")
        .default_open(false)
        .show(ui, |ui| {
            egui::Grid::new("debug_compare_option_parity")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    ui.strong("항목");
                    ui.strong("클라이언트");
                    ui.strong("Mirage Prism");
                    ui.end_row();
                    for row in &report.rows {
                        ui.label(row.label);
                        ui.label(&row.client_value);
                        match row.state {
                            OptionParityState::Matched => {
                                ui.colored_label(egui::Color32::LIGHT_GREEN, &row.app_value);
                            }
                            OptionParityState::Diff => {
                                ui.colored_label(egui::Color32::YELLOW, &row.app_value);
                            }
                            OptionParityState::InfoOnly => {
                                ui.label(&row.app_value);
                            }
                        }
                        ui.end_row();
                    }
                });
        });
}

fn draw_write_control_section(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
) {
    let mut write_on = state.sync_client.is_write_control_enabled();
    if ui
        .checkbox(&mut write_on, "앱 → 게임 제어 (시간·날씨·밝기·SSAO)")
        .changed()
    {
        if write_on && state.sync_client.write_control().target_weather_id == 0 {
            let init_w = if options.atmosphere.weather_id != 0 {
                options.atmosphere.weather_id
            } else {
                state
                    .last_sync_sample
                    .and_then(|s| s.weather_id)
                    .unwrap_or(0)
            };
            state.sync_client.write_control_mut().target_weather_id = init_w;
        }
        state.sync_client.set_write_control_enabled(write_on);
    }

    if !state.sync_client.is_write_control_enabled() {
        ui.small(
            "현재 읽기 전용 (게임 → 앱). 켜면 앱 슬라이더로 인게임 시간·날씨·밝기·SSAO를 직접 제어합니다.",
        );
        return;
    }

    draw_write_channel_controls(state, ui, options);

    if let Some(msg) = state.sync_client.write_status() {
        ui.small(format!("쓰기 상태: {msg}"));
    }

    ui.horizontal(|ui| {
        if ui.small_button("클라이언트 오버라이드 원복").clicked() {
            state.sync_client.restore_and_disable_write_control();
        }
        if state.sync_client.has_active_overrides() {
            ui.small("(오버라이드 적용됨)");
        }
    });
}

fn draw_write_channel_controls(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
) {
    {
        let ctrl = state.sync_client.write_control_mut();
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut ctrl.push_time, "시간 고정");
            ui.checkbox(&mut ctrl.push_weather, "날씨");
            ui.checkbox(&mut ctrl.push_light_level, "실내 밝기");
            ui.checkbox(&mut ctrl.push_housing_ssao, "가구 SSAO");
        });
    }

    if state.sync_client.write_control().push_light_level
        && state.last_sync_sample.is_some_and(|s| s.indoor.is_none())
    {
        ui.small("실내 밝기: 현재 클라이언트 실내 하우징 미진입");
    }

    if let Some(sample) = state.last_sync_sample {
        draw_write_weather_picker(state, ui, &sample, options);
    }
}

fn draw_write_weather_picker(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    sample: &SyncedCameraSample,
    options: &mut RenderOptions,
) {
    if !state.sync_client.write_control().push_weather {
        return;
    }
    let mut target_w = state.sync_client.write_control().target_weather_id;
    let client_ids: Vec<u16> = sample
        .env
        .map(|e| {
            let mut ids: Vec<u16> = e
                .zone_weather_ids
                .iter()
                .copied()
                .filter(|&w| w != 0)
                .map(u16::from)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        })
        .unwrap_or_default();

    let choices: Vec<u16> = if !client_ids.is_empty() {
        client_ids
    } else {
        state
            .weather_catalog
            .zone_weathers
            .iter()
            .map(|w| w.id)
            .collect()
    };

    let mut changed = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("debug_compare_write_weather")
            .selected_text(state.weather_catalog.label(target_w))
            .show_ui(ui, |ui| {
                for &wid in &choices {
                    if ui
                        .selectable_value(&mut target_w, wid, state.weather_catalog.label(wid))
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
        let mut raw = target_w;
        if ui
            .add(egui::DragValue::new(&mut raw).range(1..=255).prefix("ID "))
            .changed()
        {
            target_w = raw;
            changed = true;
        }
    });

    if changed {
        state.sync_client.write_control_mut().target_weather_id = target_w;
        if state.weather_catalog.supports(target_w) {
            options.atmosphere.weather_id = target_w;
        }
    }

    if let Some(env) = sample.env
        && env.has_zone_weather_table()
        && target_w != 0
        && u8::try_from(target_w).is_ok_and(|w| !env.supports_weather(w))
    {
        ui.colored_label(
            egui::Color32::YELLOW,
            format!(
                "경고: {}은 클라이언트 현재 구역(EnvScene) 미지원 날씨입니다",
                state.weather_catalog.label(target_w)
            ),
        );
    }
}

fn draw_ref_overlay_section(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    device: &ID3D11Device,
    camera: &Camera,
    options: &RenderOptions,
    request: &mut Option<CompareRequest>,
) {
    egui::CollapsingHeader::new("레퍼런스 PNG 오버레이")
        .default_open(state.ref_overlay.has_ref())
        .show(ui, |ui| {
            draw_ref_overlay_body(state, ui, device, camera, options, request);
        });
}

fn draw_ref_overlay_body(
    state: &mut DebugCompareState,
    ui: &mut egui::Ui,
    device: &ID3D11Device,
    camera: &Camera,
    options: &RenderOptions,
    request: &mut Option<CompareRequest>,
) {
    ui.small("창으로 PNG 드래그 드롭 지원");
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut state.ref_path_input)
                .desired_width(165.0)
                .hint_text("PNG 경로..."),
        );
        let enter_pressed = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.small_button("불러오기").clicked() || enter_pressed {
            let trimmed = state.ref_path_input.trim().trim_matches('"').to_owned();
            if !trimmed.is_empty() {
                state.load_ref_image(device, Path::new(&trimmed));
            }
        }
    });
    ui.horizontal(|ui| {
        if ui.small_button("파일 선택...").clicked() {
            *request = Some(CompareRequest::PickPng);
        }
        if ui
            .add_enabled(
                state.ref_overlay.has_ref(),
                egui::Button::new("해제").small(),
            )
            .clicked()
        {
            state.clear_ref_image();
        }
        if let Some((rw, rh)) = state.ref_overlay.ref_dimensions() {
            ui.label(format!("{rw}x{rh}"));
        }
    });
    ui.label(&state.ref_status);

    let prev_mode = state.overlay_mode;
    ui.add_enabled_ui(state.ref_overlay.has_ref(), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("모드 [F9]:");
            for m in [
                RefOverlayMode::Off,
                RefOverlayMode::OnionSkin,
                RefOverlayMode::Swipe,
                RefOverlayMode::Diff,
                RefOverlayMode::RefOnly,
            ] {
                ui.selectable_value(&mut state.overlay_mode, m, m.label());
            }
        });
    });
    if state.overlay_mode != prev_mode && state.overlay_mode != RefOverlayMode::Off {
        state.last_active_overlay_mode = state.overlay_mode;
    }

    match state.overlay_mode {
        RefOverlayMode::OnionSkin => {
            ui.add(
                egui::Slider::new(&mut state.overlay_opacity, 0.0..=1.0)
                    .step_by(0.02)
                    .text("레퍼런스 투명도"),
            );
        }
        RefOverlayMode::Swipe => {
            ui.add(
                egui::Slider::new(&mut state.overlay_split_x, 0.0..=1.0)
                    .step_by(0.01)
                    .text("스와이프 X (좌=실시간 / 우=레퍼런스)"),
            );
        }
        RefOverlayMode::Diff => {
            ui.add(
                egui::Slider::new(&mut state.overlay_diff_gain, 1.0..=16.0)
                    .step_by(0.5)
                    .text("차분 증폭 (×)"),
            );
        }
        RefOverlayMode::Off | RefOverlayMode::RefOnly => {}
    }

    ui.separator();
    let cli_cmd = format_compare_cli_args(camera, options);
    ui.horizontal(|ui| {
        if ui.small_button("비교 CLI 복사").clicked() {
            *request = Some(CompareRequest::Copy(cli_cmd.clone()));
        }
        if let Some(t) = state.last_copied_at
            && t.elapsed() < Duration::from_secs(2)
        {
            ui.colored_label(egui::Color32::LIGHT_GREEN, "클립보드에 복사됨");
        } else if let Some(err) = &state.clipboard_err {
            ui.colored_label(egui::Color32::LIGHT_RED, err);
        }
    });
    ui.label(egui::RichText::new(cli_cmd).monospace().size(11.0));
}
