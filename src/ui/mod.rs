mod d3d_backend;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "wired into catalog icon atlas in M3")
)]
pub(crate) mod icon_atlas;
mod panels;

use std::sync::Arc;

use anyhow::Result;
use egui::{
    Context as EguiContext, CursorIcon, Event, FontData, FontDefinitions, FontFamily, ImeEvent,
    Modifiers, MouseWheelUnit, OutputCommand, PointerButton, Pos2, RawInput, Rect, Vec2,
    ViewportId,
};
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};

use self::d3d_backend::{UiD3dBackend, vk_to_egui_key};
use self::panels::{
    SyncUiLocks, draw_camera_and_presets, draw_cinematic_and_lut, draw_header_stats,
    draw_lighting_time_weather, draw_quick_action_bar, draw_render_passes, draw_vfx_and_env,
};
use crate::assets::env::WeatherCatalog;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, RenderStats};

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

#[derive(Clone, Copy, Debug)]
pub enum WindowCommand {
    ToggleBorderlessFullscreen,
    FitWindowedAspect(f32),
}

pub struct UiRenderContext<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub rtv: &'a ID3D11RenderTargetView,
    pub width: u32,
    pub height: u32,
    pub dpi_scale: f32,
    pub dt_sec: f32,
    pub fps: f32,
    pub frame_ms: f32,
    pub stats: &'a RenderStats,
    pub draw_calls: usize,
    pub weather_catalog: &'a WeatherCatalog,
    pub sprint_active: bool,
    pub is_borderless: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UiPlatformSync {
    pub ime: Option<egui::output::IMEOutput>,
    pub copy_text: Option<String>,
    pub cursor_icon: CursorIcon,
}

#[derive(Default)]
pub struct UiActions {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub comparison: Option<crate::debug_compare::CompareRequest>,
    pub screenshot: bool,
    pub apply_preset: Option<CameraPreset>,
    pub window_cmd: Option<WindowCommand>,
    pub platform: UiPlatformSync,
}

pub struct UiOverlay {
    ctx: EguiContext,
    pub visible: bool,
    pending_events: Vec<Event>,
    modifiers: Modifiers,
    last_pointer_pos: Pos2,
    pixels_per_point: f32,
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
            pixels_per_point: 1.0,
            d3d,
        })
    }

    pub fn set_pixels_per_point(&mut self, ppp: f32) {
        self.pixels_per_point = ppp.clamp(0.5, 4.0);
    }

    pub fn wants_pointer(&self) -> bool {
        self.visible && (self.ctx.wants_pointer_input() || self.ctx.is_pointer_over_area())
    }

    pub fn wants_keyboard(&self) -> bool {
        self.visible && self.ctx.wants_keyboard_input()
    }

    fn physical_to_logical(&self, x: f32, y: f32) -> Pos2 {
        let ppp = self.pixels_per_point.max(0.5);
        Pos2::new(x / ppp, y / ppp)
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.last_pointer_pos = self.physical_to_logical(x, y);
        self.pending_events
            .push(Event::PointerMoved(self.last_pointer_pos));
    }

    pub fn on_mouse_button(&mut self, x: f32, y: f32, button: PointerButton, pressed: bool) {
        self.last_pointer_pos = self.physical_to_logical(x, y);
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

    pub fn on_key(&mut self, vk: u16, pressed: bool, repeat: bool) {
        if let Some(key) = vk_to_egui_key(vk) {
            self.pending_events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: self.modifiers,
            });
        }
    }

    pub fn on_copy(&mut self) {
        self.pending_events.push(Event::Copy);
    }

    pub fn on_cut(&mut self) {
        self.pending_events.push(Event::Cut);
    }

    pub fn on_paste(&mut self, text: String) {
        self.pending_events.push(Event::Paste(text));
    }

    pub fn on_ime(&mut self, ime: ImeEvent) {
        self.pending_events.push(Event::Ime(ime));
    }

    pub fn on_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.pending_events.push(Event::Text(ch.to_string()));
        }
    }

    pub fn render(
        &mut self,
        frame: &UiRenderContext<'_>,
        camera: &mut Camera,
        options: &mut RenderOptions,
        limit_inactive_fps: &mut bool,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: &mut crate::debug_compare::DebugCompareState,
    ) -> Result<UiActions> {
        let mut actions = UiActions::default();

        let ppp = frame.dpi_scale.clamp(0.5, 4.0);
        self.pixels_per_point = ppp;
        let logical_w = frame.width.max(1) as f32 / ppp;
        let logical_h = frame.height.max(1) as f32 / ppp;

        let mut raw_input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(logical_w, logical_h),
            )),
            predicted_dt: frame.dt_sec.clamp(0.001, 0.25),
            modifiers: self.modifiers,
            events: std::mem::take(&mut self.pending_events),
            ..Default::default()
        };
        if let Some(viewport) = raw_input.viewports.get_mut(&ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(ppp);
        }

        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        let locks = SyncUiLocks {
            camera: debug_compare.is_sync_controlling_camera(),
            light_level: debug_compare.is_sync_controlling_lighting(),
            eorzea_time: debug_compare.is_sync_controlling_eorzea_time(),
            weather: debug_compare.is_sync_controlling_weather(),
            housing_ssao: debug_compare.is_sync_controlling_housing_ssao(),
            write_control_active: debug_compare.is_write_control_enabled(),
        };
        #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
        let locks = SyncUiLocks::default();

        let visible = self.visible;
        let full_output = self.ctx.run(raw_input, |ui_ctx| {
            if !visible {
                return;
            }
            egui::Window::new("Mirage Prism")
                .default_pos(Pos2::new(12.0, 12.0))
                .default_width(305.0)
                .max_height((logical_h - 24.0).max(200.0))
                .vscroll(true)
                .resizable(true)
                .collapsible(true)
                .show(ui_ctx, |ui| {
                    draw_header_stats(ui, frame, camera);
                    draw_quick_action_bar(ui, frame.is_borderless, &mut actions);
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    {
                        actions.comparison = debug_compare.draw_ui(
                            ui,
                            frame.device,
                            camera,
                            options,
                            [frame.width, frame.height],
                        );
                    }
                    egui::CollapsingHeader::new("조명 · 시간 · 날씨")
                        .default_open(true)
                        .show(ui, |ui| {
                            draw_lighting_time_weather(ui, options, frame.weather_catalog, locks);
                        });
                    egui::CollapsingHeader::new("시네마틱 · DoF · 색각 LUT")
                        .default_open(false)
                        .show(ui, |ui| draw_cinematic_and_lut(ui, options));
                    egui::CollapsingHeader::new("VFX · 환경 · 애니메이션")
                        .default_open(false)
                        .show(ui, |ui| draw_vfx_and_env(ui, options));
                    egui::CollapsingHeader::new("렌더링 패스 · 품질 · FPS")
                        .default_open(false)
                        .show(ui, |ui| {
                            draw_render_passes(ui, options, limit_inactive_fps, locks);
                        });
                    egui::CollapsingHeader::new("카메라 · FOV · 프리셋 · 창")
                        .default_open(false)
                        .show(ui, |ui| {
                            draw_camera_and_presets(
                                ui,
                                camera,
                                options,
                                locks,
                                frame.is_borderless,
                                &mut actions,
                            );
                        });
                });
        });

        actions.platform = self.extract_platform_sync(&full_output.platform_output);

        for (id, delta) in &full_output.textures_delta.set {
            self.d3d
                .apply_texture_delta(frame.device, frame.ctx, *id, delta)?;
        }

        let primitives = self
            .ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        if !primitives.is_empty() && self.visible {
            self.d3d.draw_primitives(
                frame.ctx,
                frame.rtv,
                frame.width,
                frame.height,
                full_output.pixels_per_point,
                &primitives,
            )?;
        }

        for id in &full_output.textures_delta.free {
            self.d3d.free_texture(id);
        }

        Ok(actions)
    }

    fn extract_platform_sync(&self, platform: &egui::PlatformOutput) -> UiPlatformSync {
        let mut copy_text = None;
        for cmd in &platform.commands {
            if let OutputCommand::CopyText(text) = cmd
                && !text.is_empty()
            {
                copy_text = Some(text.clone());
            }
        }
        UiPlatformSync {
            ime: if self.visible { platform.ime } else { None },
            copy_text,
            cursor_icon: if self.visible {
                platform.cursor_icon
            } else {
                CursorIcon::Default
            },
        }
    }
}
