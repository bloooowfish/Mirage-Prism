mod actions;
mod drag;
mod frame;
mod input;
mod native;
mod title;
mod wndproc;

use crate::assets::GameAssets;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::debug_compare::{DebugCompareInit, DebugCompareState};
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::Scene;
use crate::ui::UiOverlay;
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
    screenshot_requested: bool,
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
    let window = NativeWindow::create(width, height)?;
    let hwnd = window.hwnd;
    let mut renderer = Renderer::new(Some(hwnd), width, height, assets, scene)
        .context("Failed creating windowed D3D11 Renderer")?;
    let ui_device = renderer.present_ui_targets().0.clone();
    let ui = UiOverlay::new(&ui_device)?;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_compare = DebugCompareState::new(&ui_device, debug_init)?;

    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: true,
        camera: initial_camera,
        sprint: SprintState::default(),
        options: initial_options,
        screenshot_requested: false,
        ui,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
    };

    window.show();
    let mut last_frame = Instant::now();
    let mut title_timer = last_frame;
    let mut accum_frames = 0;
    let mut accum_secs = 0.0;
    let mut display_fps = 60.0;
    let mut display_ms = 16.67;
    loop {
        window.pump();
        for event in window.messages.take() {
            actions::apply(&mut state, event);
        }
        if state.quit || window.messages.closing.get() {
            break;
        }
        state.window_active = window.messages.active.get();
        if let Some((w, h)) = window.messages.resize.take() {
            renderer.resize(w, h)?;
        }
        let frame_start = Instant::now();
        let dt = (frame_start - last_frame).as_secs_f32().clamp(0.0001, 0.1);
        last_frame = frame_start;
        frame::update_input(&mut state, &window, &renderer, dt);
        renderer.render(&state.camera, state.options)?;
        frame::save_requested(&mut state, &renderer, &screenshot_dir);
        frame::overlay(&mut state, &renderer, &window, dt, display_fps, display_ms)?;
        if window.messages.closing.get() {
            break;
        }
        renderer.present(false)?;
        frame::pace(&state, frame_start);
        accum_frames += 1;
        accum_secs += f64::from(dt);
        if title_timer.elapsed().as_secs_f32() >= 0.25 {
            let fps = f64::from(accum_frames) / accum_secs.max(1e-5);
            let ms = 1000.0 / fps.max(0.01);
            display_fps = fps as f32;
            display_ms = ms as f32;
            window.title(title::format_title(&state, &renderer, fps, ms));
            accum_frames = 0;
            accum_secs = 0.0;
            title_timer = Instant::now();
        }
    }
    Ok(())
}
