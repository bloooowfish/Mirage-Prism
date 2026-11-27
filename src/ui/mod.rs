mod d3d_backend;
pub(crate) mod editor;
pub(crate) mod icon_atlas;
pub(crate) mod input;
pub(crate) mod panels;

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use egui::{
    Color32, Context as EguiContext, CursorIcon, Event, FontData, FontDefinitions, FontFamily,
    ImeEvent, MouseWheelUnit, OutputCommand, PointerButton, Pos2, Rect, Stroke, Vec2,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};

use self::d3d_backend::{UiD3dBackend, vk_to_egui_key};
use self::editor::{
    DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, draw_editor_workspace,
};
use self::panels::{RenderDrawerArgs, SyncUiLocks, draw_render_drawer};
use crate::assets::env::WeatherCatalog;
use crate::i18n::UiLanguage;
use crate::renderer::RenderOptions;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::renderer::RenderStats;
use crate::renderer::camera::Camera;
use crate::window::arbitration::WorkspaceMode;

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

/// Snapshot at the actual settings or scene widget. Comparison tools can update the same
/// camera/options during this UI pass without authoring a preference or preset.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RenderControlState {
    pub options: RenderOptions,
    pub hfov: Option<f32>,
    pub raw_hfov_deg: f32,
    pub move_speed: f32,
}

impl RenderControlState {
    fn capture(camera: &Camera, options: RenderOptions) -> Self {
        Self {
            options,
            hfov: (!camera.is_retail_default_fov()).then(|| camera.hfov_deg()),
            raw_hfov_deg: camera.hfov_deg(),
            move_speed: camera.move_speed,
        }
    }

    fn finish(self, camera: &Camera, options: RenderOptions, edits: &mut Vec<(Self, Self)>) {
        let after = Self::capture(camera, options);
        if self != after {
            edits.push((self, after));
        }
    }
}

pub(crate) fn draw_render_drawer_with_edits(
    ui: &mut egui::Ui,
    args: &mut RenderDrawerArgs<'_>,
    camera: &Camera,
    edits: &mut Vec<(RenderControlState, RenderControlState)>,
) {
    let before = RenderControlState::capture(camera, *args.options);
    draw_render_drawer(ui, args);
    before.finish(camera, *args.options, edits);
}

pub struct UiActions {
    pub(crate) render_edits: Vec<(RenderControlState, RenderControlState)>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub comparison: Option<crate::debug_compare::CompareRequest>,
    pub window_cmd: Option<WindowCommand>,
    pub platform: UiPlatformSync,
    pub editor_commands: Vec<EditorUiCommand>,
    pub viewport_rect: Rect,
}

impl Default for UiActions {
    fn default() -> Self {
        Self {
            render_edits: Vec::new(),
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            comparison: None,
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
    input: input::UiInput,
    pixels_per_point: f32,
    ui_scale_override: Option<f32>,
    applied_font_lang: Option<UiLanguage>,
    icon_atlas_created: bool,
    d3d: UiD3dBackend,
}

impl UiOverlay {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let ctx = EguiContext::default();
        let initial_lang = UiLanguage::Ko;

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
            d3d,
        })
    }

    pub fn set_pixels_per_point(&mut self, width: u32, height: u32, dpi_scale: f32) {
        self.pixels_per_point = self.effective_pixels_per_point(width, height, dpi_scale);
    }

    pub fn set_ui_scale_override(&mut self, scale: Option<f32>) {
        self.ui_scale_override = scale.filter(|s| s.is_finite()).map(|s| s.clamp(0.75, 2.5));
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

        let ppp = self.effective_pixels_per_point(frame.width, frame.height, frame.dpi_scale);
        self.pixels_per_point = ppp;
        editor_state.effective_ui_scale = ppp;
        if self.applied_font_lang != Some(editor_state.ui_lang) {
            configure_fonts_for_lang(&self.ctx, editor_state.ui_lang);
            self.applied_font_lang = Some(editor_state.ui_lang);
        }
        let logical_w = frame.width.max(1) as f32 / ppp;
        let logical_h = frame.height.max(1) as f32 / ppp;
        let full_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(logical_w, logical_h));

        let show_edit_ui = self.visible && editor_ctx.mode == WorkspaceMode::Edit;
        if !show_edit_ui {
            self.input.events.clear();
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
            editor::apply_font_size_to_context(ui_ctx, editor_state.font_size_px);
            let ui_lang = editor_state.ui_lang;
            let active_scope = editor_ctx.session.active_scope();
            let draw_render_tab = |ui: &mut egui::Ui| {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                #[cfg(any(debug_assertions, feature = "debug-compare"))]
                let drawer_frame = panels::RenderDrawerFrame::from_ui_context(frame);
                #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
                let drawer_frame = panels::RenderDrawerFrame {
                    weather_catalog: frame.weather_catalog,
                };
                let mut drawer_args = RenderDrawerArgs {
                    frame: drawer_frame,
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    camera: cam,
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
            if editor_state.options_modal_open {
                let mut guard = shared_cam_opts.borrow_mut();
                let (cam, opts) = &mut *guard;
                let before = RenderControlState::capture(cam, **opts);
                let mut wheel_mode = editor_state.wheel_mode;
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
                editor_state.wheel_mode = wheel_mode;
                before.finish(cam, **opts, &mut actions.render_edits);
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

// Use Windows UI-metric faces (`Yu Gothic UI Regular` at TTC index 1, `Meiryo UI` at TTC
// index 2) so Japanese glyphs share Malgun Gothic's ~1.08em ascender and don't float upward.
const WINDOWS_JP_FALLBACK_FONTS: [(&str, u32); 4] = [
    (r"C:\Windows\Fonts\YuGothM.ttc", 1),
    (r"C:\Windows\Fonts\meiryo.ttc", 2),
    (r"C:\Windows\Fonts\YuGothR.ttc", 1),
    (r"C:\Windows\Fonts\msgothic.ttc", 0),
];

struct CachedSystemFonts {
    malgun: Option<Arc<FontData>>,
    jp_ui: Option<Arc<FontData>>,
    seguisym: Option<Arc<FontData>>,
}

static SYSTEM_FONTS_CACHE: OnceLock<CachedSystemFonts> = OnceLock::new();

fn cached_system_fonts() -> &'static CachedSystemFonts {
    SYSTEM_FONTS_CACHE.get_or_init(|| {
        let malgun = std::fs::read(r"C:\Windows\Fonts\malgun.ttf")
            .ok()
            .map(|bytes| Arc::new(FontData::from_owned(bytes)));
        let jp_ui = WINDOWS_JP_FALLBACK_FONTS.iter().find_map(|&(path, index)| {
            std::fs::read(path).ok().map(|bytes| {
                let mut data = FontData::from_owned(bytes);
                data.index = index;
                Arc::new(data)
            })
        });
        let seguisym = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf")
            .ok()
            .map(|bytes| Arc::new(FontData::from_owned(bytes)));
        CachedSystemFonts {
            malgun,
            jp_ui,
            seguisym,
        }
    })
}

fn insert_priority_font(
    fonts: &mut FontDefinitions,
    next_idx: &mut usize,
    name: &str,
    data: Arc<FontData>,
) {
    fonts.font_data.insert(name.to_owned(), data);
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(*next_idx, name.to_owned());
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(*next_idx, name.to_owned());
    }
    *next_idx += 1;
}

pub(crate) fn build_ui_font_definitions_for_lang(ui_lang: UiLanguage) -> FontDefinitions {
    // Prioritize `jp_ui` when Japanese UI is active so JP kanji/kana/Latin stay on one face;
    // otherwise load `malgun` first for crisp Korean/Latin, followed by `jp_ui` and `seguisym`.
    let cached = cached_system_fonts();
    let mut fonts = FontDefinitions::default();
    let mut next_idx = 0usize;
    let push_malgun = |fonts: &mut FontDefinitions, next_idx: &mut usize| {
        if let Some(data) = &cached.malgun {
            insert_priority_font(fonts, next_idx, "malgun", Arc::clone(data));
        }
    };
    let push_jp_ui = |fonts: &mut FontDefinitions, next_idx: &mut usize| {
        if let Some(data) = &cached.jp_ui {
            insert_priority_font(fonts, next_idx, "jp_ui", Arc::clone(data));
        }
    };
    if ui_lang == UiLanguage::Ja {
        push_jp_ui(&mut fonts, &mut next_idx);
        push_malgun(&mut fonts, &mut next_idx);
    } else {
        push_malgun(&mut fonts, &mut next_idx);
        push_jp_ui(&mut fonts, &mut next_idx);
    }
    if let Some(data) = &cached.seguisym {
        insert_priority_font(&mut fonts, &mut next_idx, "seguisym", Arc::clone(data));
    }
    fonts
}

#[cfg(test)]
pub(crate) fn build_ui_font_definitions() -> FontDefinitions {
    build_ui_font_definitions_for_lang(UiLanguage::Ko)
}

fn configure_fonts_for_lang(ctx: &EguiContext, ui_lang: UiLanguage) {
    ctx.set_fonts(build_ui_font_definitions_for_lang(ui_lang));
}

pub(crate) fn ensure_editor_visuals(ctx: &EguiContext) {
    let applied = ctx
        .data(|d| d.get_temp::<bool>(egui::Id::new("mp_visuals_applied")))
        .unwrap_or(false);
    if !applied {
        apply_editor_visuals(ctx);
    }
}

pub(crate) fn apply_editor_visuals(ctx: &EguiContext) {
    use editor::theme;

    let mut visuals = egui::Visuals::dark();
    // Popups / tooltips sit on top of busy panels; keep them nearly opaque so underlying text
    // does not bleed through list rows.
    visuals.window_fill = theme::GLASS_POPUP_BG;
    visuals.panel_fill = theme::GLASS_HUD_BG;
    visuals.faint_bg_color = theme::GLASS_SECTION_BG;
    visuals.extreme_bg_color = theme::GLASS_INPUT_BG;
    visuals.window_stroke = Stroke::new(1.0, theme::GLASS_BORDER);
    visuals.popup_shadow = egui::epaint::Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    // egui also uses this color to tint disabled controls. A transparent tint suppresses
    // their paint altogether, including the Ward entrance and single-room outdoor button.
    visuals.widgets.noninteractive.weak_bg_fill = theme::GLASS_FILL_SUBTLE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme::GLASS_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, theme::GLASS_TEXT);

    visuals.widgets.inactive.bg_fill = theme::GLASS_BTN_BG;
    // Buttons (weak_bg_fill) are borderless fills; bg_fill stays opaque for checkbox / slider
    // wells so they remain visible without an outline.
    visuals.widgets.inactive.weak_bg_fill = theme::GLASS_FILL_SUBTLE;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, theme::GLASS_TEXT);

    visuals.widgets.hovered.bg_fill = theme::GLASS_BTN_HOVER;
    visuals.widgets.hovered.weak_bg_fill = theme::GLASS_FILL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, Color32::WHITE);

    visuals.widgets.active.bg_fill = theme::GLASS_BTN_ACTIVE;
    visuals.widgets.active.weak_bg_fill = theme::GLASS_FILL_PRESSED;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);

    visuals.widgets.open.bg_fill = theme::GLASS_BTN_ACTIVE;
    visuals.widgets.open.weak_bg_fill = theme::GLASS_FILL_PRESSED;
    visuals.widgets.open.bg_stroke = Stroke::NONE;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    // No hover/press growth: an expanded frame gets clipped at card edges (e.g. focused search
    // fields lose their left edge).
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.expansion = 0.0;
    }

    visuals.selection.bg_fill = theme::GLASS_ACCENT_TINT;
    visuals.selection.stroke = Stroke::new(1.0, theme::GLASS_ACCENT_TEXT);

    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.scroll = theme::solid_scroll_style();
    });
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("mp_visuals_applied"), true));
}
