use crate::assets::env::WeatherCatalog;
use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, OutputLutMode, RenderOptions, SsrQuality};

use super::{CAMERA_PRESETS, UiActions, UiRenderContext, WindowCommand};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SyncUiLocks {
    pub camera: bool,
    pub light_level: bool,
    pub eorzea_time: bool,
    pub weather: bool,
    pub housing_ssao: bool,
    pub write_control_active: bool,
}

pub(super) struct RenderDrawerArgs<'a> {
    pub frame: &'a UiRenderContext<'a>,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub limit_inactive_fps: &'a mut bool,
    pub locks: SyncUiLocks,
    pub actions: &'a mut UiActions,
}

pub(super) fn draw_render_drawer(ui: &mut egui::Ui, args: &mut RenderDrawerArgs<'_>) {
    draw_header_stats(ui, args.frame, args.camera);
    draw_quick_action_bar(ui, args.frame.is_borderless, args.actions);
    egui::CollapsingHeader::new("조명 · 시간 · 날씨")
        .default_open(true)
        .show(ui, |ui| {
            draw_lighting_time_weather(ui, args.options, args.frame.weather_catalog, args.locks);
        });
    egui::CollapsingHeader::new("시네마틱 · DoF · 색각 LUT")
        .default_open(false)
        .show(ui, |ui| draw_cinematic_and_lut(ui, args.options));
    egui::CollapsingHeader::new("VFX · 환경 · 애니메이션")
        .default_open(false)
        .show(ui, |ui| draw_vfx_and_env(ui, args.options));
    egui::CollapsingHeader::new("렌더링 패스 · 품질 · FPS")
        .default_open(false)
        .show(ui, |ui| {
            draw_render_passes(ui, args.options, args.limit_inactive_fps, args.locks);
        });
    egui::CollapsingHeader::new("카메라 · FOV · 프리셋 · 창")
        .default_open(false)
        .show(ui, |ui| {
            draw_camera_and_presets(
                ui,
                args.camera,
                args.options,
                args.locks,
                args.frame.is_borderless,
                args.actions,
            );
        });
}

pub(super) fn draw_header_stats(ui: &mut egui::Ui, frame: &UiRenderContext<'_>, camera: &Camera) {
    ui.label(format!(
        "{:.1} FPS ({:.2} ms) | Draws: {} | Tris: {:.2}M",
        frame.fps,
        frame.frame_ms,
        frame.draw_calls,
        frame.stats.triangles as f64 / 1_000_000.0
    ));
    let sprint_suffix = if frame.sprint_active {
        " | 스프린트 ON"
    } else {
        ""
    };
    ui.label(format!(
        "Cam: ({:.2}, {:.2}, {:.2}){sprint_suffix}",
        camera.pos.x, camera.pos.y, camera.pos.z
    ));
}

pub(super) fn draw_quick_action_bar(
    ui: &mut egui::Ui,
    is_borderless: bool,
    actions: &mut UiActions,
) {
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("PNG 캡처 (F12)").clicked() {
            actions.screenshot = true;
        }
        let fs_label = if is_borderless {
            "창 모드 (Alt+Enter)"
        } else {
            "전체화면 (Alt+Enter)"
        };
        if ui.small_button(fs_label).clicked() {
            actions.window_cmd = Some(WindowCommand::ToggleBorderlessFullscreen);
        }
        ui.small("Tab: HUD 숨김");
    });
    ui.separator();
}

pub(super) fn draw_lighting_time_weather(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locks: SyncUiLocks,
) {
    if locks.write_control_active {
        ui.colored_label(
            egui::Color32::LIGHT_GREEN,
            "● 앱 → FFXIV 실시간 제어 중 (변경 즉시 인게임 반영)",
        );
    } else if locks.eorzea_time || locks.light_level {
        ui.small("※ FFXIV 읽기 동기화 중 — 앱에서 제어하려면 상단 '앱 → 게임 제어'를 켜세요");
    }
    ui.add_enabled_ui(!locks.light_level, |ui| {
        let mut ui_bright = 5u8.saturating_sub(options.light_level.min(5)) as i32;
        if ui
            .add(egui::Slider::new(&mut ui_bright, 0..=5).text("하우징 밝기 (UI 5..0)"))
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
                .text(format!("에오르제아 {et_h:02}:{et_m:02}")),
        );
        ui.horizontal(|ui| {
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
            .text("노출 (Exposure)"),
    );
    ui.add(
        egui::Slider::new(&mut options.gamma, 0.5..=2.0)
            .step_by(0.05)
            .text("감마 (ToneAdjust)"),
    );
    ui.add(
        egui::Slider::new(&mut options.soft_focus, 0.0..=1.0)
            .step_by(0.05)
            .text("소프트 포커스 (SoftFocus)"),
    );
    ui.add(
        egui::Slider::new(&mut options.chromatic_aberration, 0.0..=1.0)
            .step_by(0.05)
            .text("색수차 (ChromaticAberration)"),
    );
    ui.checkbox(
        &mut options.enable_auto_exposure,
        "자동 노출 (EyeAdaptation) [U]",
    );
}

fn draw_weather_selector(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    catalog: &WeatherCatalog,
    locked: bool,
) {
    if catalog.zone_weathers.len() > 1 {
        ui.add_enabled_ui(!locked, |ui| {
            egui::ComboBox::from_label("날씨 (Weather)")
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

pub(super) fn draw_cinematic_and_lut(ui: &mut egui::Ui, options: &mut RenderOptions) {
    ui.checkbox(&mut options.enable_dof, "피사계 심도 (Depth of Field)");
    ui.add_enabled(
        options.enable_dof,
        egui::Slider::new(&mut options.dof_focus_dist, 0.3..=50.0)
            .step_by(0.1)
            .text("초점 거리 (m)"),
    );
    ui.add_enabled(
        options.enable_dof,
        egui::Slider::new(&mut options.dof_aperture, 1.0..=16.0)
            .step_by(0.1)
            .text("조리개 (f-stop)"),
    );
    ui.checkbox(&mut options.enable_motion_blur, "카메라 모션 블러");
    ui.add_enabled(
        options.enable_motion_blur,
        egui::Slider::new(&mut options.motion_blur_strength, 0.0..=2.0)
            .step_by(0.05)
            .text("모션 블러 강도"),
    );
    ui.checkbox(&mut options.enable_godrays, "스크린 빛번짐 (Godrays/Halo)");
    ui.horizontal(|ui| {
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

pub(super) fn draw_vfx_and_env(ui: &mut egui::Ui, options: &mut RenderOptions) {
    ui.checkbox(&mut options.enable_vfx, "가구 VFX (.avfx) [J]");
    let mut use_native = !options.legacy_vfx_hlsl;
    if ui
        .checkbox(&mut use_native, "네이티브 Apricot VFX")
        .changed()
    {
        options.legacy_vfx_hlsl = !use_native;
    }
    ui.checkbox(
        &mut options.enable_lightshafts,
        "창문 빛줄기 (LightShaft) [K]",
    );
    ui.checkbox(&mut options.enable_sgb_anim, "SGB 애니메이션 (TMFC/점멸)");
    ui.add_enabled(
        options.enable_sgb_anim,
        egui::Slider::new(&mut options.sgb_anim_speed, 0.0..=3.0)
            .step_by(0.1)
            .text("애니메이션 속도"),
    );
    ui.add_enabled(
        options.enable_vfx,
        egui::Checkbox::new(
            &mut options.enable_light_flicker,
            "촛불/화염 플리커 (비리테일)",
        ),
    );
}

pub(super) fn draw_render_passes(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    limit_inactive_fps: &mut bool,
    locks: SyncUiLocks,
) {
    egui::Grid::new("pass_toggles")
        .num_columns(2)
        .show(ui, |ui| {
            ui.checkbox(&mut options.show_furniture, "가구 (F)");
            ui.checkbox(&mut options.enable_point_lights, "로컬 광원 (P)");
            ui.end_row();
            ui.checkbox(&mut options.enable_omni_shadows, "로컬 그림자 (O)");
            ui.checkbox(&mut options.enable_gtao, "XeGTAO+TAA (G)");
            ui.end_row();
            ui.checkbox(&mut options.enable_shadows, "방향성 그림자 (H)");
            ui.checkbox(&mut options.enable_taa, "TAA (V)");
            ui.end_row();
            ui.checkbox(&mut options.enable_bloom, "Bloom (B)");
            ui.checkbox(&mut options.enable_fxaa, "FXAA (X)");
            ui.end_row();
            ui.add_enabled_ui(!locks.housing_ssao, |ui| {
                ui.checkbox(
                    &mut options.enable_housing_ssao,
                    "가구 SSAO (HousingSSAOEnable)",
                );
            });
            ui.checkbox(&mut options.enable_vignette, "비네팅 (Vignetting)");
            ui.end_row();
            ui.checkbox(limit_inactive_fps, "비활성 15 FPS 제한");
            ui.end_row();
        });
    ui.horizontal(|ui| {
        ui.label("XeGTAO 품질:");
        ui.add_enabled_ui(options.enable_gtao, |ui| {
            ui.selectable_value(&mut options.gtao_quality, GtaoQuality::High, "High");
            ui.selectable_value(&mut options.gtao_quality, GtaoQuality::Medium, "Medium");
        });
    });
    ui.horizontal(|ui| {
        ui.label("SSR 품질:");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::Off, "Off");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::Low, "Low");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::High, "High");
    });
    ui.horizontal(|ui| {
        ui.label("FPS 상한:");
        ui.add(
            egui::DragValue::new(&mut options.max_fps)
                .range(0..=1000)
                .speed(1),
        )
        .on_hover_text("임의 FPS 직접 입력 또는 드래그 (0 = 무제한)");
        if options.max_fps == 0 {
            ui.label("(무제한)");
        } else {
            ui.label("(0=무제한)");
        }
    });
    ui.horizontal(|ui| {
        for (val, label) in [
            (30u32, "30"),
            (60, "60"),
            (120, "120"),
            (144, "144"),
            (0, "무제한"),
        ] {
            ui.selectable_value(&mut options.max_fps, val, label);
        }
    });
}

pub(super) fn draw_camera_and_presets(
    ui: &mut egui::Ui,
    camera: &mut Camera,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    is_borderless: bool,
    actions: &mut UiActions,
) {
    let debug_labels = [
        (1u32, "1: Lit (Native Post)"),
        (2, "2: Albedo"),
        (3, "3: World Normal"),
        (4, "4: Specular/Rough"),
        (5, "5: Light Diffuse"),
        (6, "6: Depth"),
        (7, "7: Wireframe"),
        (8, "8: XeGTAO High+TAA"),
        (9, "9: Dir Shadow Mask"),
    ];
    let current_label = debug_labels
        .iter()
        .find(|&&(id, _)| id == options.debug_mode)
        .map(|&(_, s)| s)
        .unwrap_or("1: Lit");
    egui::ComboBox::from_label("디버그 뷰")
        .selected_text(current_label)
        .show_ui(ui, |ui| {
            for &(id, name) in &debug_labels {
                ui.selectable_value(&mut options.debug_mode, id, name);
            }
        });

    ui.add(
        egui::Slider::new(&mut camera.move_speed, 0.5..=30.0)
            .step_by(0.5)
            .text("카메라 속도 (WASD/QE 상시 이동 · Shift 3×)"),
    );
    ui.add_enabled_ui(!locks.camera, |ui| {
        let mut hfov_deg = camera.hfov_deg();
        let retail_default_fov = camera.is_retail_default_fov();
        if ui
            .add(
                egui::Slider::new(&mut hfov_deg, HFOV_MIN_DEG..=HFOV_MAX_DEG)
                    .step_by(0.5)
                    .suffix("°")
                    .text("시야각 (FOV 16:9)"),
            )
            .on_hover_text(format!(
                "16:9 기준 수평 FOV (50°..120°) | 현재 수직 {:.2}° ({:.4} rad)",
                camera.fov_y_deg(),
                camera.fov_y_rad
            ))
            .changed()
        {
            camera.set_hfov_deg(hfov_deg);
        }
        ui.horizontal(|ui| {
            if ui
                .selectable_label(retail_default_fov, "FFXIV")
                .on_hover_text("FFXIV 기본값 (0.78 rad ≈ 16:9 수평 72.3° / 수직 44.7°)")
                .clicked()
            {
                camera.reset_retail_fov();
            }
            for (val, label) in [
                (60.0f32, "60"),
                (75.0, "75"),
                (90.0, "90"),
                (105.0, "105"),
                (120.0, "120"),
            ] {
                let selected = !retail_default_fov && (camera.hfov_deg() - val).abs() < 0.25;
                if ui.selectable_label(selected, label).clicked() {
                    camera.set_hfov_deg(val);
                }
            }
        });
    });

    ui.horizontal_wrapped(|ui| {
        for preset in CAMERA_PRESETS {
            if ui.small_button(preset.label).clicked() {
                actions.apply_preset = Some(preset);
            }
        }
    });
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let fs_label = if is_borderless {
            "창 모드 복귀 (Alt+Enter)"
        } else {
            "현재 모니터 보더리스 전체화면 (Alt+Enter)"
        };
        if ui.small_button(fs_label).clicked() {
            actions.window_cmd = Some(WindowCommand::ToggleBorderlessFullscreen);
        }
        for (label, aspect) in [
            ("16:9 창", 16.0 / 9.0),
            ("21:9 창", 3440.0 / 1440.0),
            ("16:10 창", 16.0 / 10.0),
        ] {
            if ui.small_button(label).clicked() {
                actions.window_cmd = Some(WindowCommand::FitWindowedAspect(aspect));
            }
        }
    });
}
