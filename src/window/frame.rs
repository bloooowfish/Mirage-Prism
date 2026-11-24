use super::{Camera, NativeWindow, WindowState, clipboard};
use crate::renderer::Renderer;
use crate::ui::UiRenderContext;
use anyhow::Result;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) fn update_input(
    state: &mut WindowState,
    window: &NativeWindow,
    _renderer: &Renderer,
    dt: f32,
) {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if let Some(dropped) = state.pending_dropped_ref.take() {
        let dev = _renderer.present_ui_targets().0;
        state.debug_compare.load_ref_image(dev, &dropped);
    }
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    state
        .debug_compare
        .poll_ffxiv_camera(&mut state.camera, &mut state.options);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let allow_manual_cam = !state.debug_compare.is_sync_controlling_camera();
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let allow_manual_cam = true;

    if allow_manual_cam && state.window_active && !state.ui.wants_keyboard() {
        super::input::update_camera_input(window.hwnd, &mut state.camera, &mut state.sprint, dt);
    } else {
        state.sprint.reset();
    }
}

pub(super) fn save_requested(state: &mut WindowState, renderer: &Renderer, screenshot_dir: &Path) {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if state.pair_capture_requested {
        state.pair_capture_requested = false;
        let dev = renderer.present_ui_targets().0;
        if let Err(err) =
            state
                .debug_compare
                .capture_ab_pair(dev, renderer, &state.camera, &state.options)
        {
            eprintln!("[debug-compare] A/B pair capture failed: {err:#}");
        }
    }
    if state.screenshot_requested {
        state.screenshot_requested = false;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        let out_file = screenshot_dir.join(crate::debug_compare::format_debug_capture_filename(
            &state.camera,
            &state.options,
            ts,
        ));
        #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
        let out_file = screenshot_dir.join(format!("shot-{ts}.png"));
        if let Err(err) = renderer.save_png(&out_file) {
            eprintln!("[mirage-prism] screenshot failed: {err:#}");
        } else {
            println!("[mirage-prism] saved screenshot: {}", out_file.display());
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            println!(
                "[debug-compare] capture cli: {}",
                crate::debug_compare::format_compare_cli_args(&state.camera, &state.options)
            );
        }
    }
}

pub(super) fn overlay(
    state: &mut WindowState,
    renderer: &Renderer,
    window: &mut NativeWindow,
    dt: f32,
    display_fps: f32,
    display_ms: f32,
) -> Result<()> {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    {
        let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
        state.debug_compare.render_overlay(dev, ctx, rtv, rw, rh)?;
    }

    let dpi_scale = window.dpi_scale();
    let ui_actions = {
        let draw_calls = renderer.last_draw_calls();
        let stats = renderer.stats;
        let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
        let ui_frame = UiRenderContext {
            device: dev,
            ctx,
            rtv,
            width: rw,
            height: rh,
            dpi_scale,
            dt_sec: dt,
            fps: display_fps,
            frame_ms: display_ms,
            stats: &stats,
            draw_calls,
            weather_catalog: &state.weather_catalog,
            sprint_active: state.sprint.active,
            is_borderless: window.is_borderless(),
        };
        state.ui.render(
            &ui_frame,
            &mut state.camera,
            &mut state.options,
            &mut state.limit_inactive_fps,
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            &mut state.debug_compare,
        )?
    };
    if let Some(text) = ui_actions.platform.copy_text {
        let _ = clipboard::copy_text(window.hwnd, &text);
    }
    window.sync_ime(ui_actions.platform.ime, dpi_scale);
    window.apply_cursor_icon(ui_actions.platform.cursor_icon);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if !window.messages.closing.get()
        && let Some(request) = ui_actions.comparison
    {
        match request {
            crate::debug_compare::CompareRequest::PickPng => {
                let picked = crate::debug_compare::pick_png_file_dialog(Some(window.hwnd));
                if !window.messages.closing.get()
                    && let Some(path) = picked
                {
                    state
                        .debug_compare
                        .load_ref_image(renderer.present_ui_targets().0, &path);
                }
            }
            crate::debug_compare::CompareRequest::Copy(text) => {
                println!("[debug-compare] {text}");
                let copied = crate::debug_compare::copy_text_to_clipboard(window.hwnd, &text);
                state.debug_compare.copied(copied);
            }
            crate::debug_compare::CompareRequest::FitWindowedAspect(aspect) => {
                window.fit_windowed_aspect(aspect);
            }
            crate::debug_compare::CompareRequest::FitBorderlessAspect(aspect) => {
                window.apply_borderless_aspect_fit(aspect);
            }
            crate::debug_compare::CompareRequest::CapturePair => {
                state.pair_capture_requested = true;
            }
            crate::debug_compare::CompareRequest::PickPairDir => {
                let initial = state.debug_compare.pair_output_dir();
                let picked = crate::debug_compare::capture::pick_folder_dialog(
                    Some(window.hwnd),
                    Some(&initial),
                );
                if !window.messages.closing.get()
                    && let Some(dir) = picked
                {
                    state.debug_compare.set_pair_output_dir(&dir);
                }
            }
        }
    }
    if !window.messages.closing.get()
        && let Some(cmd) = ui_actions.window_cmd
    {
        window.apply_command(cmd);
    }
    window.messages.wants_pointer.set(state.ui.wants_pointer());
    window
        .messages
        .wants_keyboard
        .set(state.ui.wants_keyboard());
    if ui_actions.screenshot {
        state.screenshot_requested = true;
    }
    if let Some(preset) = ui_actions.apply_preset {
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        state.debug_compare.set_sync_enabled(false);
        let speed = state.camera.move_speed;
        let fov_rad = state.camera.fov_y_rad;
        state.camera = Camera::look_at(preset.pos, preset.look);
        state.camera.move_speed = speed;
        state.camera.fov_y_rad = fov_rad;
        if let Some(ll) = preset.light_level {
            state.options.light_level = ll;
        }
    }

    Ok(())
}

pub(super) fn pace(state: &WindowState, frame_start: Instant) {
    let target_fps = if !state.window_active && state.limit_inactive_fps {
        Some(15u32)
    } else if state.options.max_fps > 0 {
        Some(state.options.max_fps)
    } else {
        None
    };
    if let Some(fps) = target_fps {
        let target = Duration::from_secs_f64(1.0 / f64::from(fps));
        loop {
            let elapsed = frame_start.elapsed();
            if elapsed >= target {
                break;
            }
            let rem = target - elapsed;
            if rem > Duration::from_millis(3) {
                std::thread::sleep(rem - Duration::from_millis(2));
            } else {
                std::hint::spin_loop();
            }
        }
    }
}
