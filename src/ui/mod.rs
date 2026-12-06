mod d3d_backend;
pub mod icon_loader;
pub use mirage_ui::{
    RenderControlState, UiActions, UiPlatformSync, WindowCommand, apply_editor_visuals,
    configure_fonts_for_lang, draw_render_drawer_with_edits, editor, icon_atlas, input, panels,
};
#[cfg(test)]
pub(crate) use mirage_ui::{build_ui_font_definitions, build_ui_font_definitions_for_lang};

use std::cell::RefCell;

use anyhow::Result;
use egui::{
    Context as EguiContext, CursorIcon, Event, ImeEvent, MouseWheelUnit, OutputCommand,
    PointerButton, Pos2, Rect, Vec2,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};

use self::d3d_backend::{UiD3dBackend, vk_to_egui_key};
use self::editor::{DebugTabDrawer, EditorUiContext, EditorUiState, draw_editor_workspace};
use self::panels::{RenderDrawerArgs, SyncUiLocks};
use crate::assets::env::WeatherCatalog;
use crate::i18n::UiLanguage;
use crate::renderer::RenderOptions;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::renderer::RenderStats;
use crate::renderer::camera::Camera;

pub struct UiRenderContext<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub rtv: &'a ID3D11RenderTargetView,
    pub width: u32,
    pub height: u32,
    pub dpi_scale: f32,
    pub dt_sec: f32,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub fps: f32,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub frame_ms: f32,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub stats: &'a RenderStats,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub draw_calls: usize,
    pub weather_catalog: &'a WeatherCatalog,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub sprint_active: bool,
    pub is_borderless: bool,
}

pub struct CustomUiFrame<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub rtv: &'a ID3D11RenderTargetView,
    pub width: u32,
    pub height: u32,
    pub dpi_scale: f32,
    pub dt_sec: f32,
}

pub struct UiRenderInputs<'a, 'e> {
    pub frame: &'a UiRenderContext<'a>,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub limit_inactive_fps: &'a mut bool,
    pub limit_idle_fps: &'a mut bool,
    pub editor_state: &'a mut EditorUiState,
    pub editor_ctx: &'a mut EditorUiContext<'e>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub debug_compare: &'a mut crate::debug_compare::DebugCompareState,
}

#[derive(Default)]
pub struct ShellUiActions {
    pub ui: UiActions,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub comparison: Option<crate::debug_compare::CompareRequest>,
}

pub struct UiOverlay {
    ctx: EguiContext,
    pub visible: bool,
    input: input::UiInput,
    pixels_per_point: f32,
    ui_scale_override: Option<f32>,
    applied_font_lang: Option<UiLanguage>,
    icon_atlas_created: bool,
    last_repaint_delay: std::time::Duration,
    d3d: UiD3dBackend,
}

impl UiOverlay {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        Self::new_for_lang(device, UiLanguage::Ko)
    }

    /// Builds the font atlas for `initial_lang` up front, so frame 0 does not rebuild it when the
    /// saved UI language differs from the default.
    pub fn new_for_lang(device: &ID3D11Device, initial_lang: UiLanguage) -> Result<Self> {
        let ctx = EguiContext::default();

        configure_fonts_for_lang(&ctx, initial_lang);
        apply_editor_visuals(&ctx);

        let d3d = UiD3dBackend::new(device)?;

        Ok(Self {
            ctx,
            visible: true,
            input: input::UiInput::default(),
            pixels_per_point: 1.0,
            ui_scale_override: editor::DEFAULT_UI_SCALE_OVERRIDE,
            applied_font_lang: Some(initial_lang),
            icon_atlas_created: false,
            last_repaint_delay: std::time::Duration::ZERO,
            d3d,
        })
    }

    pub fn repaint_delay(&self) -> std::time::Duration {
        self.last_repaint_delay
    }

    pub fn set_pixels_per_point(&mut self, width: u32, height: u32, dpi_scale: f32) {
        self.pixels_per_point = self.effective_pixels_per_point(width, height, dpi_scale);
    }

    pub fn set_ui_scale_override(&mut self, scale: Option<f32>) {
        self.ui_scale_override = scale.filter(|s| s.is_finite()).map(|s| {
            s.clamp(
                self::editor::ui_prefs::MIN_UI_SCALE,
                self::editor::ui_prefs::MAX_UI_SCALE,
            )
        });
    }

    pub fn effective_pixels_per_point(&self, width: u32, height: u32, dpi_scale: f32) -> f32 {
        crate::settings::compute_effective_ppp(width, height, dpi_scale, self.ui_scale_override)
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

    pub fn wants_pointer_at(&self, px: [f32; 2]) -> bool {
        self.visible && self.input.hit_at(&self.ctx, px, self.pixels_per_point)
    }

    pub fn wants_keyboard(&self) -> bool {
        self.visible && self.input.focused && self.ctx.wants_keyboard_input()
    }

    pub fn close_open_popup(&mut self) -> bool {
        if !self.visible || !self.ctx.memory(|m| m.any_popup_open()) {
            return false;
        }
        self.ctx.memory_mut(|m| m.close_popup());
        true
    }

    pub fn clear_focus(&mut self) {
        self.ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.input.move_to([x, y], self.pixels_per_point);
    }

    pub fn on_mouse_button(&mut self, x: f32, y: f32, button: PointerButton, pressed: bool) {
        self.input
            .button([x, y], self.pixels_per_point, button, pressed);
    }

    pub(crate) fn cancel_input(&mut self, focus_lost: bool) -> bool {
        self.input.cancel(&self.ctx, focus_lost)
    }

    pub(crate) fn gain_focus(&mut self, modifiers: [bool; 3]) {
        self.input.gain_focus(modifiers);
    }

    pub fn on_mouse_wheel(&mut self, delta_lines: f32) {
        self.input.events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, delta_lines),
            modifiers: self.input.modifiers,
        });
    }

    pub fn on_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        self.input.set_modifiers(shift, ctrl, alt);
    }

    pub fn on_key(&mut self, vk: u16, pressed: bool, repeat: bool) {
        if let Some(key) = vk_to_egui_key(vk) {
            self.input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: self.input.modifiers,
            });
        }
    }

    pub fn on_copy(&mut self) {
        self.input.events.push(Event::Copy);
    }

    pub fn on_cut(&mut self) {
        self.input.events.push(Event::Cut);
    }

    pub fn on_paste(&mut self, text: String) {
        self.input.events.push(Event::Paste(text));
    }

    pub fn on_ime(&mut self, ime: ImeEvent) {
        self.input.ime(ime);
    }

    pub fn on_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.input.events.push(Event::Text(ch.to_string()));
        }
    }

    pub fn render_custom<R>(
        &mut self,
        frame: CustomUiFrame<'_>,
        ui_lang: UiLanguage,
        font_size_px: f32,
        mut add_ui: impl FnMut(&EguiContext) -> R,
    ) -> Result<(R, UiPlatformSync)> {
        let ppp = self.effective_pixels_per_point(frame.width, frame.height, frame.dpi_scale);
        self.pixels_per_point = ppp;
        if self.applied_font_lang != Some(ui_lang) {
            configure_fonts_for_lang(&self.ctx, ui_lang);
            self.applied_font_lang = Some(ui_lang);
        }
        let logical_w = frame.width.max(1) as f32 / ppp;
        let logical_h = frame.height.max(1) as f32 / ppp;
        let full_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(logical_w, logical_h));
        let raw_input = self.input.take_raw(full_rect, frame.dt_sec, ppp);
        let mut inner = None;
        let full_output = self.ctx.run(raw_input, |ui_ctx| {
            editor::apply_font_size_to_context(ui_ctx, font_size_px);
            inner = Some(add_ui(ui_ctx));
        });
        let platform = self.extract_platform_sync(&full_output.platform_output);
        self.draw_full_output(
            frame.device,
            frame.ctx,
            frame.rtv,
            frame.width,
            frame.height,
            full_output,
        )?;
        Ok((
            inner.expect("egui::Context::run always invokes closure"),
            platform,
        ))
    }

    fn upload_and_draw_frame(
        &mut self,
        frame: &UiRenderContext<'_>,
        full_output: egui::FullOutput,
    ) -> Result<()> {
        self.draw_full_output(
            frame.device,
            frame.ctx,
            frame.rtv,
            frame.width,
            frame.height,
            full_output,
        )
    }

    fn draw_full_output(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        full_output: egui::FullOutput,
    ) -> Result<()> {
        for (id, delta) in &full_output.textures_delta.set {
            self.d3d.apply_texture_delta(device, ctx, *id, delta)?;
        }

        let primitives = self
            .ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        if !primitives.is_empty() && self.visible {
            self.d3d.draw_primitives(
                ctx,
                rtv,
                width,
                height,
                full_output.pixels_per_point,
                &primitives,
            )?;
        }

        for id in &full_output.textures_delta.free {
            self.d3d.free_texture(id);
        }
        Ok(())
    }

    fn sync_editor_runtime_state(&mut self, editor_state: &mut EditorUiState, ppp: f32) {
        editor_state.prefs.effective_ui_scale = ppp;
        editor_state.infra.log_dir = crate::logging::log_dir();
        if editor_state.infra.shader_cache_dir.is_none() {
            editor_state.infra.shader_cache_dir = Some(ffxiv_renderer::shaders::shader_cache_dir());
        }
        if editor_state.infra.fonts_dir.is_none() {
            editor_state.infra.fonts_dir = Some(mirage_ui::custom_fonts_dir());
        }
        editor_state.infra.font_status = mirage_ui::ui_font_status();
        editor_state.infra.env_filter_active = crate::logging::env_filter_active();
        if self.applied_font_lang != Some(editor_state.prefs.ui_lang) {
            configure_fonts_for_lang(&self.ctx, editor_state.prefs.ui_lang);
            self.applied_font_lang = Some(editor_state.prefs.ui_lang);
        }
    }

    pub fn render(&mut self, inputs: UiRenderInputs<'_, '_>) -> Result<ShellUiActions> {
        let UiRenderInputs {
            frame,
            camera,
            options,
            limit_inactive_fps,
            limit_idle_fps,
            editor_state,
            editor_ctx,
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            debug_compare,
        } = inputs;

        let ppp = self.effective_pixels_per_point(frame.width, frame.height, frame.dpi_scale);
        self.pixels_per_point = ppp;
        self.sync_editor_runtime_state(editor_state, ppp);
        let logical_w = frame.width.max(1) as f32 / ppp;
        let logical_h = frame.height.max(1) as f32 / ppp;
        let full_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(logical_w, logical_h));

        if !self.visible {
            self.input.events.clear();
            self.last_repaint_delay = std::time::Duration::MAX;
            return Ok(ShellUiActions {
                ui: UiActions {
                    viewport_rect: full_rect,
                    ..UiActions::default()
                },
                #[cfg(any(debug_assertions, feature = "debug-compare"))]
                comparison: None,
            });
        }

        self.ensure_icon_atlas(frame.device)?;

        let mut actions = UiActions {
            viewport_rect: full_rect,
            ..UiActions::default()
        };
        let raw_input = self.input.take_raw(full_rect, frame.dt_sec, ppp);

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

        let shared_cam_opts = RefCell::new((camera, options));
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        let mut comparison = None;

        let full_output = self.ctx.run(raw_input, |ui_ctx| {
            editor::apply_font_size_to_context(ui_ctx, editor_state.prefs.font_size_px);
            let ui_lang = editor_state.prefs.ui_lang;
            let active_scope = editor_ctx.session.active_scope();
            let draw_render_tab = |ui: &mut egui::Ui| {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                #[cfg(any(debug_assertions, feature = "debug-compare"))]
                let telemetry = Some(panels::RenderTelemetry {
                    fps: frame.fps,
                    frame_ms: frame.frame_ms,
                    draw_calls: frame.draw_calls,
                    triangles: frame.stats.triangles,
                    sprint_active: frame.sprint_active,
                    camera: cam,
                });
                #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
                let telemetry = None;
                let drawer_frame = panels::RenderDrawerFrame {
                    weather_catalog: frame.weather_catalog,
                    telemetry,
                };
                let mut drawer_args = RenderDrawerArgs {
                    frame: drawer_frame,
                    options: opts,
                    active_scope,
                    locks,
                    ui_lang,
                };
                draw_render_drawer_with_edits(ui, &mut drawer_args, cam, &mut actions.render_edits);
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
            if editor_state.modals.options_modal_open {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                let before = RenderControlState::capture(cam, **opts);
                let mut wheel_mode = editor_state.prefs.wheel_mode;
                let mut opt_args = editor::options_modal::OptionsModalArgs {
                    display: editor::options_modal::OptionsDisplayInfo {
                        width: frame.width,
                        height: frame.height,
                        is_borderless: frame.is_borderless,
                        effective_ppp: ppp,
                    },
                    camera: cam,
                    options: opts,
                    limit_inactive_fps,
                    limit_idle_fps,
                    wheel_mode: &mut wheel_mode,
                    locks,
                    actions: &mut actions,
                };
                editor::options_modal::draw_options_modal(
                    ui_ctx,
                    editor_state,
                    editor_ctx,
                    &mut opt_args,
                );
                editor_state.prefs.wheel_mode = wheel_mode;
                before.finish(cam, **opts, &mut actions.render_edits);
            }
        });

        actions.platform = self.extract_platform_sync(&full_output.platform_output);
        self.last_repaint_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(std::time::Duration::MAX, |out| out.repaint_delay);
        self.upload_and_draw_frame(frame, full_output)?;
        Ok(ShellUiActions {
            ui: actions,
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            comparison,
        })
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
            ime: if self.visible && self.input.focused {
                platform.ime
            } else {
                None
            },
            copy_text,
            cursor_icon: if self.visible {
                platform.cursor_icon
            } else {
                CursorIcon::Default
            },
        }
    }
}
