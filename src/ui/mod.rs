mod d3d_backend;

use std::sync::Arc;

use anyhow::Result;
use egui::{
    Context as EguiContext, Event, FontData, FontDefinitions, FontFamily, Modifiers,
    MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2,
};
use glam::Vec3;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};

use self::d3d_backend::{UiD3dBackend, vk_to_egui_key};
use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, OutputLutMode, RenderOptions, RenderStats, SsrQuality};

#[derive(Clone, Copy, Debug)]
pub struct CameraPreset {
    pub label: &'static str,
    pub pos: Vec3,
    pub look: Vec3,
    pub light_level: Option<u8>,
}

pub const CAMERA_PRESETS: [CameraPreset; 5] = [
    CameraPreset {
        label: "1F 홀",
        pos: Vec3::new(0.0, 3.2, 13.5),
        look: Vec3::new(0.0, 2.5, -4.0),
        light_level: None,
    },
    CameraPreset {
        label: "1F 오픈",
        pos: Vec3::new(-3.5, 2.8, 1.0),
        look: Vec3::new(-12.5, 1.5, -5.5),
        light_level: None,
    },
    CameraPreset {
        label: "2F 라운지",
        pos: Vec3::new(0.0, 10.0, 10.5),
        look: Vec3::new(0.0, 8.5, -5.0),
        light_level: None,
    },
    CameraPreset {
        label: "클로즈업",
        pos: Vec3::new(6.0, 2.4, 5.5),
        look: Vec3::new(0.0, 1.4, -2.5),
        light_level: None,
    },
    CameraPreset {
        label: "2F 소등",
        pos: Vec3::new(0.0, 10.0, 10.5),
        look: Vec3::new(0.0, 8.5, -5.0),
        light_level: Some(5),
    },
];

#[derive(Default)]
pub struct UiActions {
    pub screenshot: bool,
    pub apply_preset: Option<CameraPreset>,
}

pub struct UiOverlay {
    ctx: EguiContext,
    pub visible: bool,
    pending_events: Vec<Event>,
    modifiers: Modifiers,
    last_pointer_pos: Pos2,
    d3d: UiD3dBackend,
}

impl UiOverlay {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let ctx = EguiContext::default();

        // Load Windows Malgun Gothic so Korean labels render crisply without tofu glyphs
        let mut fonts = FontDefinitions::default();
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\malgun.ttf") {
            fonts
                .font_data
                .insert("malgun".to_owned(), Arc::new(FontData::from_owned(bytes)));
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                list.insert(0, "malgun".to_owned());
            }
            if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
                list.insert(0, "malgun".to_owned());
            }
        }
        ctx.set_fonts(fonts);

        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = egui::Color32::from_rgba_unmultiplied(16, 18, 24, 215);
        visuals.panel_fill = visuals.window_fill;
        ctx.set_visuals(visuals);

        let d3d = UiD3dBackend::new(device)?;

        Ok(Self {
            ctx,
            visible: true,
            pending_events: Vec::new(),
            modifiers: Modifiers::default(),
            last_pointer_pos: Pos2::ZERO,
            d3d,
        })
    }

    pub fn wants_pointer(&self) -> bool {
        self.visible && (self.ctx.wants_pointer_input() || self.ctx.is_pointer_over_area())
    }

    pub fn wants_keyboard(&self) -> bool {
        self.visible && self.ctx.wants_keyboard_input()
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.last_pointer_pos = Pos2::new(x, y);
        self.pending_events
            .push(Event::PointerMoved(self.last_pointer_pos));
    }

    pub fn on_mouse_button(&mut self, x: f32, y: f32, button: PointerButton, pressed: bool) {
        self.last_pointer_pos = Pos2::new(x, y);
        self.pending_events.push(Event::PointerButton {
            pos: self.last_pointer_pos,
            button,
            pressed,
            modifiers: self.modifiers,
        });
    }

    pub fn on_mouse_wheel(&mut self, delta_lines: f32) {
        self.pending_events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, delta_lines),
            modifiers: self.modifiers,
        });
    }

    pub fn on_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        self.modifiers = Modifiers {
            alt,
            ctrl,
            shift,
            mac_cmd: false,
            command: ctrl,
        };
    }

    pub fn on_key(&mut self, vk: u16, pressed: bool) {
        if let Some(key) = vk_to_egui_key(vk) {
            self.pending_events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: self.modifiers,
            });
        }
    }

    pub fn on_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.pending_events.push(Event::Text(ch.to_string()));
        }
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "remediation: separate the panel controls from the frame inputs and GPU submission"
    )]
    pub fn render(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        dt_sec: f32,
        fps: f32,
        frame_ms: f32,
        stats: &RenderStats,
        draw_calls: usize,
        camera: &mut Camera,
        options: &mut RenderOptions,
        limit_inactive_fps: &mut bool,
        sprint_active: bool,
        #[cfg(any(debug_assertions, feature = "debug-compare"))] hwnd: HWND,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: &mut crate::debug_compare::DebugCompareState,
    ) -> Result<UiActions> {
        let mut actions = UiActions::default();

        let raw_input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(width.max(1) as f32, height.max(1) as f32),
            )),
            predicted_dt: dt_sec.clamp(0.001, 0.25),
            modifiers: self.modifiers,
            events: std::mem::take(&mut self.pending_events),
            ..Default::default()
        };

        let visible = self.visible;
        let full_output = self.ctx.run(raw_input, |ui_ctx| {
            if !visible {
                return;
            }
            egui::Window::new("Mirage Prism")
                .default_pos(Pos2::new(12.0, 12.0))
                .default_width(305.0)
                .max_height((height as f32 - 24.0).max(200.0))
                .vscroll(true)
                .resizable(true)
                .collapsible(true)
                .show(ui_ctx, |ui| {
                    ui.label(format!(
                        "{fps:.1} FPS ({frame_ms:.2} ms) | Draws: {draw_calls} | Tris: {:.2}M",
                        stats.triangles as f64 / 1_000_000.0
                    ));
                    let sprint_suffix = if sprint_active {
                        " | 스프린트 ON"
                    } else {
                        ""
                    };
                    ui.label(format!(
                        "Cam: ({:.2}, {:.2}, {:.2}){sprint_suffix}",
                        camera.pos.x, camera.pos.y, camera.pos.z
                    ));
                    ui.separator();

                    ui.strong("조명 및 시간");
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    let (light_locked_by_sync, et_locked_by_sync) = (
                        debug_compare.is_sync_controlling_lighting(),
                        debug_compare.is_sync_controlling_eorzea_time(),
                    );
                    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
                    let (light_locked_by_sync, et_locked_by_sync) = (false, false);

                    ui.add_enabled_ui(!light_locked_by_sync, |ui| {
                        let mut ui_bright = 5u8.saturating_sub(options.light_level.min(5)) as i32;
                        if ui
                            .add(
                                egui::Slider::new(&mut ui_bright, 0..=5)
                                    .text("하우징 밝기 (UI 5..0)"),
                            )
                            .changed()
                        {
                            options.light_level = (5 - ui_bright.clamp(0, 5)) as u8;
                        }
                    });

                    ui.add_enabled_ui(!et_locked_by_sync, |ui| {
                        let et_total_min =
                            (options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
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
                    ui.separator();

                    ui.strong("시네마틱 / DoF / 색각 보정");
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
                        ui.selectable_value(
                            &mut options.output_lut_mode,
                            OutputLutMode::Off,
                            "Off",
                        );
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
                    ui.separator();

                    ui.strong("VFX 및 환경 효과");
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
                    ui.separator();

                    ui.strong("렌더링 패스 설정");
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
                            ui.add_enabled_ui(!light_locked_by_sync, |ui| {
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
                            ui.selectable_value(
                                &mut options.gtao_quality,
                                GtaoQuality::High,
                                "High",
                            );
                            ui.selectable_value(
                                &mut options.gtao_quality,
                                GtaoQuality::Medium,
                                "Medium",
                            );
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
                    ui.separator();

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
                            .text("카메라 속도 (Shift 토글 3×)"),
                    );
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    let fov_locked_by_sync = debug_compare.is_sync_controlling_camera();
                    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
                    let fov_locked_by_sync = false;
                    ui.add_enabled_ui(!fov_locked_by_sync, |ui| {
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
                                .on_hover_text(
                                    "FFXIV 기본값 (0.78 rad ≈ 16:9 수평 72.3° / 수직 44.7°)",
                                )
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
                                let selected =
                                    !retail_default_fov && (camera.hfov_deg() - val).abs() < 0.25;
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
                    ui.horizontal(|ui| {
                        if ui.button("PNG 캡처 (F12)").clicked() {
                            actions.screenshot = true;
                        }
                        ui.label("Tab: 패널 숨기기");
                    });
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    {
                        let opts_snapshot = *options;
                        debug_compare.draw_ui(
                            ui,
                            device,
                            hwnd,
                            camera,
                            &opts_snapshot,
                            width,
                            height,
                        );
                    }
                });
        });

        for (id, delta) in &full_output.textures_delta.set {
            self.d3d.apply_texture_delta(device, ctx, *id, delta)?;
        }

        let primitives = self
            .ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        if !primitives.is_empty() && self.visible {
            self.d3d
                .draw_primitives(ctx, rtv, width, height, &primitives)?;
        }

        for id in &full_output.textures_delta.free {
            self.d3d.free_texture(id);
        }

        Ok(actions)
    }
}
