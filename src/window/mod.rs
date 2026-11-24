mod actions;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "pure input arbitration FSM wired into edit viewport in M3"
    )
)]
pub(crate) mod arbitration;
pub(crate) mod clipboard;
mod drag;
#[expect(dead_code, reason = "wired into preset UI dialogs in M3")]
pub(crate) mod file_dialog;
mod frame;
mod input;
pub(crate) mod layout;
mod native;
mod timing;
mod title;
mod wndproc;

use crate::assets::GameAssets;
use crate::assets::env::WeatherCatalog;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::debug_compare::{DebugCompareInit, DebugCompareState};
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::Scene;
use crate::ui::{UiOverlay, WindowCommand};
use anyhow::{Context, Result};
pub(crate) use input::SprintState;
use native::NativeWindow;
use std::path::PathBuf;
use std::time::Instant;

struct WindowState {
    quit: bool,
    window_active: bool,
    limit_inactive_fps: bool,
    camera: Camera,
    sprint: SprintState,
    options: RenderOptions,
    weather_catalog: WeatherCatalog,
    screenshot_requested: bool,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pair_capture_requested: bool,
    pending_window_cmd: Option<WindowCommand>,
    ui: UiOverlay,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    debug_compare: DebugCompareState,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pending_dropped_ref: Option<PathBuf>,
}

#[cfg_attr(
    any(debug_assertions, feature = "debug-compare"),
    expect(
        clippy::too_many_arguments,
        reason = "the existing launch API accepts additional comparison settings in development builds"
    )
)]
pub fn run_interactive(
    width: u32,
    height: u32,
    assets: &mut GameAssets,
    scene: &Scene,
    initial_camera: Camera,
    initial_options: RenderOptions,
    screenshot_dir: PathBuf,
    #[cfg(any(debug_assertions, feature = "debug-compare"))] debug_init: DebugCompareInit,
) -> Result<()> {
    let mut window = NativeWindow::create(width, height)?;
    let hwnd = window.hwnd;
    let mut renderer = Renderer::new(Some(hwnd), width, height, assets, scene)
        .context("Failed creating windowed D3D11 Renderer")?;
    let ui_device = renderer.present_ui_targets().0.clone();
    let mut ui = UiOverlay::new(&ui_device)?;
    ui.set_pixels_per_point(window.dpi_scale());
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_compare = DebugCompareState::new(&ui_device, debug_init)?;

    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: true,
        camera: initial_camera,
        sprint: SprintState::default(),
        options: initial_options,
        weather_catalog: scene.weather_catalog.clone(),
        screenshot_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        pending_window_cmd: None,
        ui,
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
        state.ui.set_pixels_per_point(window.dpi_scale());
        for event in window.messages.take() {
            actions::apply(&mut state, window.hwnd, event);
        }
        if let Some(cmd) = state.pending_window_cmd.take() {
            window.apply_command(cmd);
        }
        if state.quit || window.messages.closing.get() {
            break;
        }
        state.window_active = window.messages.active.get();
        if let Some((w, h)) = window.messages.resize.take() {
            renderer.resize(w, h)?;
        }
        let frame_start = Instant::now();
        let dt = timing.begin(frame_start);
        frame::update_input(&mut state, &window, &renderer, dt);
        renderer.render(&state.camera, state.options)?;
        frame::save_requested(&mut state, &renderer, &screenshot_dir);
        frame::overlay(
            &mut state,
            &renderer,
            &mut window,
            dt,
            display_fps,
            display_ms,
        )?;
        if window.messages.closing.get() {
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
    Ok(())
}
