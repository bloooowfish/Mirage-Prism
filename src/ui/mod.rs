mod d3d_backend;
pub(crate) mod editor;
pub(crate) mod icon_atlas;
pub(crate) mod panels;

use std::cell::RefCell;
use std::sync::Arc;

use anyhow::Result;
use egui::{
    Color32, Context as EguiContext, CursorIcon, Event, FontData, FontDefinitions, FontFamily,
    ImeEvent, Modifiers, MouseWheelUnit, OutputCommand, PointerButton, Pos2, RawInput, Rect,
    Stroke, Vec2, ViewportId,
};
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};

use self::d3d_backend::{UiD3dBackend, vk_to_egui_key};
use self::editor::{
    DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, EnvUiLocks,
    draw_editor_workspace,
};
use self::panels::{RenderDrawerArgs, SyncUiLocks, draw_render_drawer};
use crate::assets::env::WeatherCatalog;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, RenderStats};
use crate::window::arbitration::WorkspaceMode;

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowCommand {
    ToggleBorderlessFullscreen,
    SetBorderlessFullscreen(bool),
    SetWindowedResolution(u32, u32),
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

pub struct UiRenderInputs<'a, 'e> {
    pub frame: &'a UiRenderContext<'a>,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub limit_inactive_fps: &'a mut bool,
    pub editor_state: &'a mut EditorUiState,
    pub editor_ctx: &'a mut EditorUiContext<'e>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub debug_compare: &'a mut crate::debug_compare::DebugCompareState,
}

#[derive(Clone, Debug, Default)]
pub struct UiPlatformSync {
    pub ime: Option<egui::output::IMEOutput>,
    pub copy_text: Option<String>,
    pub cursor_icon: CursorIcon,
}

pub struct UiActions {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub comparison: Option<crate::debug_compare::CompareRequest>,
    pub screenshot: bool,
    pub apply_preset: Option<CameraPreset>,
    pub window_cmd: Option<WindowCommand>,
    pub platform: UiPlatformSync,
    pub editor_commands: Vec<EditorUiCommand>,
    pub viewport_rect: Rect,
}

impl Default for UiActions {
    fn default() -> Self {
        Self {
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            comparison: None,
            screenshot: false,
            apply_preset: None,
            window_cmd: None,
            platform: UiPlatformSync::default(),
            editor_commands: Vec::new(),
            viewport_rect: Rect::NOTHING,
        }
    }
}

pub struct UiOverlay {
    ctx: EguiContext,
    pub visible: bool,
    pending_events: Vec<Event>,
    modifiers: Modifiers,
    last_pointer_pos: Pos2,
    pixels_per_point: f32,
    ui_scale_override: Option<f32>,
    icon_atlas_created: bool,
    d3d: UiD3dBackend,
}

impl UiOverlay {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let ctx = EguiContext::default();

        configure_fonts(&ctx);
        apply_editor_visuals(&ctx);

        let d3d = UiD3dBackend::new(device)?;

        Ok(Self {
            ctx,
            visible: true,
            pending_events: Vec::new(),
            modifiers: Modifiers::default(),
            last_pointer_pos: Pos2::ZERO,
            pixels_per_point: 1.0,
            ui_scale_override: editor::DEFAULT_UI_SCALE_OVERRIDE,
            icon_atlas_created: false,
            d3d,
        })
    }

    pub fn set_pixels_per_point(&mut self, dpi_scale: f32) {
        let mult = self.ui_scale_override.unwrap_or(1.0);
        self.pixels_per_point = (dpi_scale * mult).clamp(0.5, 4.0);
    }

    pub fn set_ui_scale_override(&mut self, scale: Option<f32>) {
        self.ui_scale_override = scale.map(|s| s.clamp(0.5, 2.5));
    }

    pub fn effective_pixels_per_point(&self, dpi_scale: f32) -> f32 {
        let mult = self.ui_scale_override.unwrap_or(1.0);
        (dpi_scale * mult).clamp(0.5, 4.0)
    }

    pub fn ensure_icon_atlas(&mut self, device: &ID3D11Device) -> Result<()> {
        if !self.icon_atlas_created {
            self.d3d.create_user_atlas(
                device,
                icon_atlas::ICON_ATLAS_USER_ID,
                icon_atlas::ATLAS_W,
                icon_atlas::ATLAS_H,
            )?;
            self.icon_atlas_created = true;
        }
        Ok(())
    }

    pub fn upload_icon_atlas_cell(
        &self,
        ctx: &ID3D11DeviceContext,
        dst_px: [u32; 2],
        size: [u32; 2],
        premul_rgba: &[u8],
    ) -> Result<()> {
        self.d3d.update_user_atlas_cell(
            ctx,
            icon_atlas::ICON_ATLAS_USER_ID,
            dst_px,
            size,
            premul_rgba,
        )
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

    fn load_prefs_once(
        &mut self,
        editor_state: &mut EditorUiState,
        presets_root: &std::path::Path,
    ) {
        if editor_state.prefs_loaded {
            return;
        }
        editor_state.prefs_loaded = true;
        if let Some(prefs) = editor::ui_prefs::load_ui_prefs(presets_root) {
            editor_state.set_font_size_px(prefs.font_size_px);
            editor_state.ui_scale_override = prefs.ui_scale_override;
            editor_state.favorite_stains = prefs.favorite_stains;
            editor_state.favorite_furniture = prefs.favorite_furniture;
            self.set_ui_scale_override(prefs.ui_scale_override);
        }
    }

    fn upload_and_draw_frame(
        &mut self,
        frame: &UiRenderContext<'_>,
        full_output: egui::FullOutput,
    ) -> Result<()> {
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
        Ok(())
    }

    pub fn render(&mut self, inputs: UiRenderInputs<'_, '_>) -> Result<UiActions> {
        let UiRenderInputs {
            frame,
            camera,
            options,
            limit_inactive_fps,
            editor_state,
            editor_ctx,
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            debug_compare,
        } = inputs;

        self.load_prefs_once(editor_state, editor_ctx.repo.root());

        let ppp = self.effective_pixels_per_point(frame.dpi_scale);
        self.pixels_per_point = ppp;
        let logical_w = frame.width.max(1) as f32 / ppp;
        let logical_h = frame.height.max(1) as f32 / ppp;
        let full_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(logical_w, logical_h));

        let show_edit_ui = self.visible && editor_ctx.mode == WorkspaceMode::Edit;
        if !show_edit_ui {
            self.pending_events.clear();
            return Ok(UiActions {
                viewport_rect: full_rect,
                ..UiActions::default()
            });
        }

        self.ensure_icon_atlas(frame.device)?;

        let mut actions = UiActions {
            viewport_rect: full_rect,
            ..UiActions::default()
        };
        let mut raw_input = RawInput {
            screen_rect: Some(full_rect),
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

        editor_ctx.env_locks = EnvUiLocks {
            light_level: locks.light_level,
            eorzea_time: locks.eorzea_time,
            weather: locks.weather,
        };

        let shared_cam_opts = RefCell::new((camera, options));
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        let mut comparison = None;

        let full_output = self.ctx.run(raw_input, |ui_ctx| {
            editor::apply_font_size_to_context(ui_ctx, editor_state.font_size_px);
            let mut open_options_modal = false;
            let draw_render_tab = |ui: &mut egui::Ui| {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                let mut drawer_args = RenderDrawerArgs {
                    frame,
                    camera: cam,
                    options: opts,
                    locks,
                    actions: &mut actions,
                    open_options_modal: &mut open_options_modal,
                };
                draw_render_drawer(ui, &mut drawer_args);
            };
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            let draw_debug_tab: Option<DebugTabDrawer<'_>> = Some(Box::new(|ui: &mut egui::Ui| {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                comparison =
                    debug_compare.draw_ui(ui, frame.device, cam, opts, [frame.width, frame.height]);
            }));
            #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
            let draw_debug_tab: Option<DebugTabDrawer<'_>> = None;

            let out = draw_editor_workspace(
                ui_ctx,
                editor_state,
                editor_ctx,
                draw_render_tab,
                draw_debug_tab,
            );
            actions.editor_commands = out.commands;
            actions.viewport_rect = out.viewport_rect;
            if open_options_modal {
                editor_state.options_modal_open = true;
            }
            if editor_state.options_modal_open {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                let mut opt_args = editor::options_modal::OptionsModalArgs {
                    display: editor::options_modal::OptionsDisplayInfo {
                        width: frame.width,
                        height: frame.height,
                        is_borderless: frame.is_borderless,
                    },
                    camera: cam,
                    options: opts,
                    limit_inactive_fps,
                    locks,
                    actions: &mut actions,
                };
                editor::options_modal::draw_options_modal(
                    ui_ctx,
                    editor_state,
                    editor_ctx,
                    &mut opt_args,
                );
            }
        });

        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        {
            actions.comparison = comparison;
        }
        actions.platform = self.extract_platform_sync(&full_output.platform_output);
        self.upload_and_draw_frame(frame, full_output)?;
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

const WINDOWS_JP_FALLBACK_FONTS: [&str; 4] = [
    r"C:\Windows\Fonts\YuGothM.ttc",
    r"C:\Windows\Fonts\YuGothR.ttc",
    r"C:\Windows\Fonts\meiryo.ttc",
    r"C:\Windows\Fonts\msgothic.ttc",
];

fn insert_priority_font(
    fonts: &mut FontDefinitions,
    next_idx: &mut usize,
    name: &str,
    data: FontData,
) {
    fonts.font_data.insert(name.to_owned(), Arc::new(data));
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(*next_idx, name.to_owned());
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(*next_idx, name.to_owned());
    }
    *next_idx += 1;
}

pub(crate) fn build_ui_font_definitions() -> FontDefinitions {
    // Load Malgun Gothic first for crisp Korean/Latin, then a Windows Japanese UI font
    // (Yu Gothic / Meiryo / MS Gothic) for Katakana prolonged marks (`ー`) and JIS Kanji
    // absent from Malgun Gothic, then Segoe UI Symbol for geometric/symbol fallback,
    // before falling back to egui's built-in defaults.
    let mut fonts = FontDefinitions::default();
    let mut next_idx = 0usize;
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\malgun.ttf") {
        insert_priority_font(
            &mut fonts,
            &mut next_idx,
            "malgun",
            FontData::from_owned(bytes),
        );
    }
    if let Some(bytes) = WINDOWS_JP_FALLBACK_FONTS
        .iter()
        .find_map(|path| std::fs::read(path).ok())
    {
        let mut data = FontData::from_owned(bytes);
        data.index = 0;
        insert_priority_font(&mut fonts, &mut next_idx, "jp_fallback", data);
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
        insert_priority_font(
            &mut fonts,
            &mut next_idx,
            "seguisym",
            FontData::from_owned(bytes),
        );
    }
    fonts
}

fn configure_fonts(ctx: &EguiContext) {
    ctx.set_fonts(build_ui_font_definitions());
}

pub(crate) fn apply_editor_visuals(ctx: &EguiContext) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = editor::GLASS_OVERLAY_BG;
    visuals.panel_fill = editor::GLASS_HUD_BG;
    visuals.faint_bg_color = editor::GLASS_SECTION_BG;
    visuals.extreme_bg_color = editor::GLASS_INPUT_BG;
    visuals.window_stroke = Stroke::new(1.0, editor::GLASS_BORDER);
    visuals.popup_shadow = egui::epaint::Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, editor::GLASS_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, editor::GLASS_TEXT);

    visuals.widgets.inactive.bg_fill = editor::GLASS_BTN_BG;
    visuals.widgets.inactive.weak_bg_fill = editor::GLASS_BTN_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, editor::GLASS_BTN_STROKE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, editor::GLASS_TEXT);

    visuals.widgets.hovered.bg_fill = editor::GLASS_BTN_HOVER;
    visuals.widgets.hovered.weak_bg_fill = editor::GLASS_BTN_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, editor::GLASS_ACCENT.gamma_multiply(0.75));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, Color32::WHITE);

    visuals.widgets.active.bg_fill = editor::GLASS_BTN_ACTIVE;
    visuals.widgets.active.weak_bg_fill = editor::GLASS_BTN_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, editor::GLASS_ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);

    visuals.widgets.open.bg_fill = editor::GLASS_BTN_ACTIVE;
    visuals.widgets.open.weak_bg_fill = editor::GLASS_BTN_ACTIVE;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, editor::GLASS_ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    visuals.selection.bg_fill = editor::GLASS_CARD_SELECTED;
    visuals.selection.stroke = Stroke::new(1.0, editor::GLASS_ACCENT);

    ctx.set_visuals(visuals);
}
