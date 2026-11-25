mod actions;
pub(crate) mod arbitration;
pub(crate) mod clipboard;
mod drag;
mod editor_bridge;
pub(crate) mod file_dialog;
mod frame;
mod input;
pub(crate) mod layout;
mod native;
mod timing;
mod title;
mod wndproc;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::assets::env::WeatherCatalog;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::debug_compare::{DebugCompareInit, DebugCompareState};
use crate::editor::document::PresetDocument;
use crate::editor::repo::PresetRepository;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::Scene;
use crate::settings::{
    AppSettings, DisplayModeSetting, GraphicsSettings, compute_effective_ppp, save_settings,
};
use crate::ui::editor::clamp_font_size;
use crate::ui::{UiOverlay, WindowCommand};

use self::editor_bridge::EditorRuntime;
#[cfg(test)]
pub(crate) use self::editor_bridge::{format_save_toast, step_fly_speed_half};
pub(crate) use input::SprintState;
use native::NativeWindow;

const SETTINGS_SAVE_DEBOUNCE: Duration = Duration::from_millis(300);

pub struct InteractiveLaunch {
    pub width: u32,
    pub height: u32,
    pub size_explicit: bool,
    pub assets: GameAssets,
    pub scene: Scene,
    pub repo: PresetRepository,
    pub initial_preset: PresetDocument,
    pub default_world_db: Option<PathBuf>,
    pub initial_camera: Camera,
    pub initial_options: RenderOptions,
    pub settings: AppSettings,
    pub screenshot_dir: PathBuf,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub debug_init: DebugCompareInit,
}

struct WindowState {
    quit: bool,
    window_active: bool,
    limit_inactive_fps: bool,
    size_explicit: bool,
    camera: Camera,
    sprint: SprintState,
    options: RenderOptions,
    settings: AppSettings,
    settings_dirty_since: Option<Instant>,
    settings_save_now: bool,
    weather_catalog: WeatherCatalog,
    screenshot_requested: bool,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pair_capture_requested: bool,
    pending_window_cmd: Option<WindowCommand>,
    ui: UiOverlay,
    editor: EditorRuntime,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    debug_compare: DebugCompareState,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pending_dropped_ref: Option<PathBuf>,
}

fn build_live_settings(state: &WindowState, window: &NativeWindow) -> AppSettings {
    let mut next = state.settings.clone();
    if !state.size_explicit && state.pending_window_cmd.is_none() {
        let borderless = window.is_borderless();
        next.display.mode = if borderless {
            DisplayModeSetting::BorderlessWindowed
        } else {
            DisplayModeSetting::Windowed
        };
        if !borderless && let Some((w, h)) = window.windowed_client_size() {
            next.display.windowed_width = w;
            next.display.windowed_height = h;
        }
    }
    next.display.max_fps = state.options.max_fps;
    next.display.limit_inactive_fps = state.limit_inactive_fps;
    next.graphics = GraphicsSettings::from_render_options(&state.options);
    next.interface.font_size_px = clamp_font_size(state.editor.ui_state.font_size_px);
    next.interface.ui_scale_override = state.editor.ui_state.ui_scale_override;
    next.interface.favorite_stains = state.editor.ui_state.favorite_stains.clone();
    next.interface.favorite_furniture = state.editor.ui_state.favorite_furniture.clone();
    next.interface.show_validation_highlights = state.editor.show_validation_highlights;
    next.interface.strict_vanilla_validation = state.editor.strict_vanilla_validation;
    next.camera.move_speed = state.camera.move_speed;
    next.camera.hfov_deg = (!state.camera.is_retail_default_fov()).then(|| state.camera.hfov_deg());
    next.camera.wheel_mode = state.editor.arbitrator.wheel_mode();
    next.sanitized()
}

fn maybe_persist_settings(state: &mut WindowState, window: &NativeWindow, force: bool) {
    let live = build_live_settings(state, window);
    if live != state.settings {
        state.settings = live;
        if state.settings_dirty_since.is_none() {
            state.settings_dirty_since = Some(Instant::now());
        }
    }
    let immediate = force || std::mem::take(&mut state.settings_save_now);
    let debounce_due = state
        .settings_dirty_since
        .is_some_and(|since| since.elapsed() >= SETTINGS_SAVE_DEBOUNCE);
    if immediate || debounce_due {
        save_settings(state.editor.repo.root(), &state.settings);
        state.settings_dirty_since = None;
    }
}

pub fn run_interactive(launch: InteractiveLaunch) -> Result<()> {
    let InteractiveLaunch {
        width,
        height,
        size_explicit,
        mut assets,
        scene,
        repo,
        initial_preset,
        default_world_db,
        initial_camera,
        initial_options,
        settings,
        screenshot_dir,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_init,
    } = launch;

    let start_borderless =
        !size_explicit && settings.display.mode == DisplayModeSetting::BorderlessWindowed;
    let windowed_size = (
        settings.display.windowed_width,
        settings.display.windowed_height,
    );
    let (req_w, req_h) = if size_explicit {
        (width.max(64), height.max(64))
    } else if start_borderless {
        native::primary_monitor_rect()
            .map(|r| (r.width().max(64) as u32, r.height().max(64) as u32))
            .unwrap_or((width.max(64), height.max(64)))
    } else {
        windowed_size
    };

    let mut window = NativeWindow::create_with_mode(req_w, req_h, start_borderless, windowed_size)?;
    let hwnd = window.hwnd;
    let (init_w, init_h) = window.client_size();
    let mut renderer = Renderer::new_interactive(Some(hwnd), init_w, init_h, &mut assets, &scene)
        .context("Failed creating windowed D3D11 Renderer")?;
    let weather_catalog = scene.weather_catalog.clone();
    // Reclaim CPU scene memory immediately after GPU upload completes.
    drop(scene);

    let ui_device = renderer.present_ui_targets().0.clone();
    let mut ui = UiOverlay::new(&ui_device)?;
    ui.set_ui_scale_override(settings.interface.ui_scale_override);
    ui.set_pixels_per_point(init_w, init_h, window.dpi_scale());
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_compare = DebugCompareState::new(&ui_device, debug_init)?;

    let mut editor = EditorRuntime::new(
        &assets,
        repo,
        initial_preset,
        default_world_db,
        init_w,
        init_h,
        &settings,
    );

    let effective_ppp = compute_effective_ppp(
        init_w,
        init_h,
        window.dpi_scale(),
        settings.interface.ui_scale_override,
    );
    editor.ui_state.effective_ui_scale = effective_ppp;
    let ui_lang = settings.resolved_ui_language();
    println!(
        "[mirage-prism] window: {init_w}x{init_h} (borderless={start_borderless}, ui_lang={}, scale={effective_ppp:.3}x)",
        ui_lang.code(),
    );

    let limit_inactive_fps = settings.display.limit_inactive_fps;
    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps,
        size_explicit,
        camera: initial_camera,
        sprint: SprintState::default(),
        options: initial_options,
        settings,
        settings_dirty_since: None,
        settings_save_now: false,
        weather_catalog,
        screenshot_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        pending_window_cmd: None,
        ui,
        editor,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
    };

    window.show();
    let mut timing = timing::FrameTiming::default();
    let mut display_fps = 60.0;
    let mut display_ms = 16.67;
    loop {
        window.pump();
        let (cur_w, cur_h) = window.client_size();
        state
            .ui
            .set_pixels_per_point(cur_w, cur_h, window.dpi_scale());
        for event in window.messages.take() {
            actions::apply(&mut state, &window, &mut renderer, &mut assets, event);
        }
        if let Some(cmd) = state.pending_window_cmd.take() {
            window.apply_command(cmd);
            state.settings_save_now = true;
        }
        if state.quit || window.messages.closing.get() {
            break;
        }
        state.window_active = window.messages.active.get();
        if let Some((w, h)) = window.messages.resize.take() {
            renderer.resize(w, h)?;
            state.editor.last_viewport_size = [w, h];
        }
        let frame_start = Instant::now();
        let dt = timing.begin(frame_start);
        state.editor.tick(&mut assets);
        frame::update_input(&mut state, &window, &renderer, dt);
        renderer.render(&state.camera, state.options)?;
        frame::save_requested(&mut state, &renderer, &screenshot_dir);
        frame::overlay(
            &mut state,
            &mut renderer,
            &mut assets,
            &mut window,
            frame::OverlayFrameTiming {
                dt,
                display_fps,
                display_ms,
            },
        )?;
        maybe_persist_settings(&mut state, &window, false);
        if state.quit || window.messages.closing.get() {
            break;
        }
        renderer.present(false)?;
        frame::pace(&state, frame_start);
        if let Some((fps, ms)) = timing.take_display() {
            display_fps = fps as f32;
            display_ms = ms as f32;
            window.title(title::format_title(&state, &renderer, fps, ms));
        }
    }
    maybe_persist_settings(&mut state, &window, true);
    Ok(())
}
