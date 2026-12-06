mod actions;
pub(crate) use crate::editor::arbitration;
pub(crate) mod autosave;
#[cfg(test)]
mod capture_tests;
pub(crate) mod clipboard;
pub use self::device_prefetch::DevicePrefetch;
mod device_prefetch;
mod device_recovery;
mod drag;
mod editor_bridge;
pub(crate) mod file_dialog;
mod frame;
mod input;
pub(crate) mod layout;
mod native;
pub(crate) use native::detect_win32_ui_lang_id;
pub(crate) mod onboarding;
pub(crate) mod recovery_state;
pub(crate) mod settings_worker;
pub(crate) mod settings_writer;
mod timing;
mod title;
pub(crate) mod toasts;
mod wndproc;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::assets::GameAssets;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::debug_compare::{DebugCompareInit, DebugCompareState};
use crate::editor::document::PresetDocument;
use crate::editor::repo::PresetRepository;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::Scene;
use crate::settings::{AppSettings, DisplayModeSetting, compute_effective_ppp, save_settings};
use crate::ui::editor::clamp_font_size;
use crate::ui::{UiOverlay, WindowCommand};

#[cfg(test)]
pub(crate) use self::actions::{
    dialog_owns_key, rotate_shortcut_command, select_all_command, ui_nav_key_blocked,
};
use self::editor_bridge::EditorRuntime;
#[cfg(test)]
pub(crate) use self::editor_bridge::{
    apply_shell_click_to_ui_state, build_teamcraft_redirect_html, classify_shell_click_hit,
    design_zone_mismatch_toast, format_delete_toast, format_save_toast,
    furniture_zone_changed_toast, has_viewport_highlight_error, shopping_dialog_meta,
    shopping_fallback_item_name, shopping_fallback_raw_item_name, shopping_fallback_stain_name,
    step_fly_speed, trash_emptied_toast,
};
#[cfg(test)]
pub(crate) use self::frame::{effective_target_fps, is_ambient_fps_active, is_idle_fps_active};
#[cfg(test)]
pub(crate) use self::title::format_clean_title;
#[cfg(all(test, any(debug_assertions, feature = "debug-compare")))]
pub(crate) use self::title::{TitleTelemetry, format_debug_title};
#[cfg(test)]
pub(crate) use self::wndproc::{InputEvent, coalesce_input_events};
pub(crate) use input::SprintState;
use native::NativeWindow;

use settings_writer::SettingsWriter;

pub(crate) const IDLE_FPS_TIMEOUT: Duration = Duration::from_secs(60);
/// Quiet time after which frames drawn only for ambient animation drop to the ambient cap.
pub(crate) const AMBIENT_FPS_COOLDOWN: Duration = Duration::from_secs(2);

pub struct InteractiveLaunch {
    pub width: u32,
    pub height: u32,
    pub size_explicit: bool,
    pub active_game_dir: PathBuf,
    pub assets: GameAssets,
    pub scene: Scene,
    /// Tables already loaded for the initial scene (`None` reloads them for the editor).
    pub housing_tables: Option<crate::housing_assets::HousingAssetTables>,
    pub repo: PresetRepository,
    pub initial_preset: PresetDocument,
    pub initial_camera: Camera,
    pub initial_options: RenderOptions,
    pub preview: crate::launch::PreviewOverrides,
    pub cli_render: crate::launch::LaunchRenderOverrides,
    pub settings: AppSettings,
    pub migration_pending: bool,
    pub screenshot_dir: PathBuf,
    /// D3D11 device creation started in the background once the game directory was known.
    pub prepared_device: DevicePrefetch,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub debug_init: DebugCompareInit,
}

struct WindowState {
    quit: bool,
    window_active: bool,
    limit_inactive_fps: bool,
    limit_idle_fps: bool,
    last_user_activity: Instant,
    idle_fps_active: bool,
    /// The frame being paced was drawn only because the renderer animates on its own.
    ambient_only_frame: bool,
    ambient_fps_active: bool,
    size_explicit: bool,
    camera: Camera,
    sprint: SprintState,
    options: RenderOptions,
    cli_render: crate::launch::LaunchRenderOverrides,
    settings: AppSettings,
    settings_writer: SettingsWriter,
    previous_window: (bool, Option<(u32, u32)>),
    settings_save_now: bool,
    last_title: String,
    last_toast_id: Option<u64>,
    force_redraw: bool,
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

#[cfg(test)]
fn update_window_settings(state: &mut WindowState, window: &NativeWindow) {
    update_window_settings_with_bounds(state, window, true);
}

fn update_window_settings_with_bounds(
    state: &mut WindowState,
    window: &NativeWindow,
    force_bounds: bool,
) {
    let next = &mut state.settings;
    let bounds_dirty = force_bounds || window.messages.bounds_dirty.replace(false);
    if bounds_dirty && !state.size_explicit && state.pending_window_cmd.is_none() {
        let borderless = window.is_borderless();
        let size = window.windowed_client_size();
        if state.previous_window.0 != borderless {
            next.display.mode = if borderless {
                DisplayModeSetting::BorderlessWindowed
            } else {
                DisplayModeSetting::Windowed
            };
        }
        if !borderless
            && state.previous_window.1 != size
            && let Some((w, h)) = size
        {
            next.display.windowed_width = w;
            next.display.windowed_height = h;
        }
        state.previous_window = (borderless, size);
    }
    next.display.limit_inactive_fps = state.limit_inactive_fps;
    next.display.limit_idle_fps = state.limit_idle_fps;
    next.interface.font_size_px = clamp_font_size(state.editor.ui_state.prefs.font_size_px);
    next.interface.ui_scale_override = state.editor.ui_state.prefs.ui_scale_override;
    next.interface.panel_opacity =
        crate::settings::clamp_panel_opacity(state.editor.ui_state.prefs.panel_opacity);
    if next.interface.favorite_stains != state.editor.ui_state.prefs.favorite_stains {
        next.interface.favorite_stains = state.editor.ui_state.prefs.favorite_stains.clone();
    }
    if next.interface.favorite_furniture != state.editor.ui_state.prefs.favorite_furniture {
        next.interface.favorite_furniture = state.editor.ui_state.prefs.favorite_furniture.clone();
    }
    next.interface.show_validation_highlights = state.editor.view_flags.show_validation_highlights;
    next.interface.auto_attach_wall_mounted = state.editor.view_flags.auto_attach_wall_mounted;
    next.camera.wheel_mode = state.editor.viewport.arbitrator.wheel_mode();
    next.camera.set_look_feel(state.editor.ui_state.prefs.look);
}

fn request_user_window_command(state: &mut WindowState, window: &NativeWindow, cmd: WindowCommand) {
    state.size_explicit = false;
    state.previous_window = (!window.is_borderless(), None);
    state.pending_window_cmd = Some(cmd);
    state.settings_save_now = true;
}

fn apply_user_window_command(
    state: &mut WindowState,
    window: &mut NativeWindow,
    cmd: WindowCommand,
) {
    state.size_explicit = false;
    state.previous_window = (!window.is_borderless(), None);
    window.apply_command(cmd);
    state.settings_save_now = true;
}

fn maybe_persist_settings(
    state: &mut WindowState,
    window: &NativeWindow,
    force: bool,
) -> Result<()> {
    update_window_settings_with_bounds(state, window, force || state.settings_save_now);
    let immediate = std::mem::take(&mut state.settings_save_now);
    let retrying = state.settings_writer.retry_pending();
    let now = Instant::now();
    // Frame-driven saves go to the background writer; closing drains it and writes inline so no
    // queued snapshot can land after the final one.
    let background_failure = if force {
        settings_worker::wait_idle().err()
    } else {
        settings_worker::take_failure()
    };
    if background_failure.is_some() {
        state.settings_writer.mark_write_failed(now);
    }
    let root = state.editor.library.repo.root();
    let result = state
        .settings_writer
        .flush(&state.settings, now, immediate, force, |settings| {
            if force {
                save_settings(root, settings)
            } else {
                settings_worker::enqueue(root, settings.clone());
                Ok(())
            }
        });
    let result = match background_failure {
        Some(error) if !force => Err(error),
        _ => result,
    };
    if let Err(err) = &result {
        if !retrying {
            tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(err), "Settings save failed");
        }
    } else if retrying && !state.settings_writer.retry_pending() {
        tracing::info!(target: "mirage_prism::editor::io", "Settings save recovered");
    }
    result
}

fn persist_frame_settings(state: &mut WindowState, window: &NativeWindow) {
    if maybe_persist_settings(state, window, false).is_err() {
        let msg = state
            .editor
            .ui_state
            .prefs
            .ui_lang
            .t("window.settings_save_failed");
        state.editor.show_warning_toast(msg);
    }
}

impl InteractiveLaunch {
    fn create_window(&self) -> Result<NativeWindow> {
        let display = &self.settings.display;
        let borderless =
            !self.size_explicit && display.mode == DisplayModeSetting::BorderlessWindowed;
        let saved_size = (display.windowed_width, display.windowed_height);
        let requested = (self.width.max(64), self.height.max(64));
        let (width, height) = if self.size_explicit {
            requested
        } else if borderless {
            native::primary_monitor_rect()
                .map(|r| (r.width().max(64) as u32, r.height().max(64) as u32))
                .unwrap_or(requested)
        } else {
            saved_size
        };
        NativeWindow::create_with_mode(width, height, borderless, saved_size)
    }
}

/// Opts the process into per-monitor DPI v2 before any window or device work starts.
pub(crate) fn init_process_dpi_awareness() {
    native::ensure_per_monitor_dpi_aware();
}

fn create_interactive_renderer(
    window: &NativeWindow,
    assets: &mut GameAssets,
    scene: &Scene,
    (prepared_device, scene_prefetch): (DevicePrefetch, &crate::renderer::SceneAssetPrefetch),
) -> Result<Renderer> {
    let (init_w, init_h) = window.client_size();
    let joined = prepared_device.join();
    let config = crate::renderer::RendererConfig {
        enable_dynamic_scene: true,
        window_dpi: Some(window.dpi()),
        diag: Some(&crate::logging::AppDiagSink),
        prepared_device: joined.device.as_ref(),
        scene_prefetch: Some(scene_prefetch),
    };
    let mut renderer = crate::logging::operation("renderer_create", || {
        Renderer::new_with_config(Some(window.hwnd), init_w, init_h, assets, scene, config)
            .context("Failed creating windowed D3D11 Renderer")
    })?;
    joined.record(&mut renderer.load_profile);
    Ok(renderer)
}

pub fn run_interactive(launch: InteractiveLaunch) -> Result<()> {
    // Scene asset decode overlaps window creation and the device join.
    let scene_prefetch = crate::renderer::SceneAssetPrefetch::spawn(&launch.assets, &launch.scene);
    let mut window = crate::logging::operation("window_create", || launch.create_window())?;
    let InteractiveLaunch {
        size_explicit,
        active_game_dir,
        mut assets,
        scene,
        housing_tables,
        repo,
        initial_preset,
        initial_camera,
        initial_options,
        preview,
        cli_render,
        settings,
        migration_pending,
        screenshot_dir,
        prepared_device,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_init,
        ..
    } = launch;
    let start_borderless = window.is_borderless();
    let (init_w, init_h) = window.client_size();
    let mut renderer = create_interactive_renderer(
        &window,
        &mut assets,
        &scene,
        (prepared_device, &scene_prefetch),
    )?;
    drop(scene_prefetch);
    let initial_mounts = crate::housing_scene::fixture_mounts(&scene);
    let initial_shell_collision = scene.shell_collision.clone();
    // Reclaim CPU scene memory immediately after GPU upload completes.
    drop(scene);

    let ui_device = renderer.present_ui_targets().0.clone();
    let mut ui = UiOverlay::new_for_lang(&ui_device, settings.resolved_ui_language())?;
    ui.set_ui_scale_override(settings.interface.ui_scale_override);
    ui.set_pixels_per_point(init_w, init_h, window.dpi_scale());
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_compare = DebugCompareState::new(&ui_device, debug_init)?;

    let mut editor = EditorRuntime::new_with_tables(
        &assets,
        repo,
        initial_preset,
        (init_w, init_h),
        &settings,
        housing_tables,
    );
    editor.live.set_fixture_mounts(initial_mounts);
    editor.live.set_shell_collision(initial_shell_collision);
    editor.ui_state.infra.active_game_dir = active_game_dir;
    editor.refresh_detected_ffxiv_cfgs();

    editor.preview = preview;
    let effective_ppp = compute_effective_ppp(
        init_w,
        init_h,
        window.dpi_scale(),
        settings.interface.ui_scale_override,
    );
    editor.ui_state.prefs.effective_ui_scale = effective_ppp;
    let ui_lang = settings.resolved_ui_language();
    tracing::info!(target: "mirage_prism::window", width = init_w, height = init_h,
        borderless = start_borderless, language = ui_lang.code(), scale = effective_ppp,
        dpi_scale = window.dpi_scale(), "Opened editor window");

    let limit_inactive_fps = settings.display.limit_inactive_fps;
    let limit_idle_fps = settings.display.limit_idle_fps;
    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps,
        limit_idle_fps,
        last_user_activity: Instant::now(),
        idle_fps_active: false,
        ambient_only_frame: false,
        ambient_fps_active: false,
        size_explicit,
        camera: initial_camera,
        sprint: SprintState::default(),
        options: initial_options,
        cli_render,
        settings_writer: SettingsWriter::new(&settings, migration_pending),
        settings,
        previous_window: (window.is_borderless(), window.windowed_client_size()),
        settings_save_now: false,
        last_title: String::new(),
        last_toast_id: None,
        force_redraw: true,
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
    run_event_loop(
        &mut state,
        &mut window,
        &mut renderer,
        &mut assets,
        &screenshot_dir,
    )?;
    persist_settings_on_exit(&mut state, &window)
}

fn run_event_loop(
    state: &mut WindowState,
    window: &mut NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    screenshot_dir: &Path,
) -> Result<()> {
    let pacer = frame::FramePacer::new();
    let mut timing = timing::FrameTiming::default();
    let mut display_fps = 60.0;
    let mut display_ms = 16.67;
    loop {
        let had_events = dispatch_input(state, window, renderer, assets);
        if let Some(cmd) = state.pending_window_cmd.take() {
            window.apply_command(cmd);
            state.settings_save_now = true;
            state.force_redraw = true;
        }
        if state.quit || window.messages.closing.get() {
            break;
        }
        let next_active = window.messages.active.get();
        let active_changed = state.window_active != next_active;
        state.window_active = next_active;

        if window.is_minimized() {
            state.editor.tick(assets);
            persist_frame_settings(state, window);
            timing.reset_idle_gap();
            frame::wait_idle_or_input(100);
            continue;
        }

        let frame_start = Instant::now();
        let dt = timing.begin(frame_start);
        device_recovery::retry(state, window, renderer, assets, frame_start);
        let editor_updated = state.editor.tick(assets);
        if !state.editor.scene_ready() {
            let title = editor_bridge::restoring_scene_title(state.editor.ui_state.prefs.ui_lang);
            sync_window_title(state, window, title.to_owned());
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        let mut resized_this_tick = false;
        if let Some((w, h)) = window.messages.resize.take() {
            if !crate::logging::operation("frame_resize", || {
                let resized = renderer.resize(w, h).and_then(|()| {
                    let device = renderer.present_ui_targets().0;
                    state.editor.resize_overlay(device, w, h)
                });
                device_recovery::check_frame_result(state, renderer, resized)
            })? {
                continue;
            }
            state.editor.viewport.last_viewport_size = [w, h];
            resized_this_tick = true;
        }
        let cam_moved = frame::update_input(state, window, renderer, dt);
        if (active_changed && state.window_active) || resized_this_tick || cam_moved {
            state.last_user_activity = frame_start;
        }
        state.idle_fps_active =
            frame::is_idle_fps_active(state.limit_idle_fps, state.last_user_activity, frame_start);
        if !should_redraw_frame(
            state,
            renderer,
            had_events || active_changed || resized_this_tick || editor_updated || cam_moved,
        ) {
            if state.settings_writer.has_dirty_pending() || state.settings_writer.retry_pending() {
                persist_frame_settings(state, window);
            }
            let (wait_ms, scheduled_short) = compute_idle_wait(state);
            let timed_out = frame::wait_idle_or_input(wait_ms);
            if timed_out && scheduled_short {
                state.force_redraw = true;
            }
            timing.reset_idle_gap();
            continue;
        }

        state.ambient_fps_active = frame::is_ambient_fps_active(
            state.limit_idle_fps,
            state.last_user_activity,
            frame_start,
            state.ambient_only_frame,
        );
        renderer.wait_for_frame_latency();
        if !crate::logging::operation("frame_draw", || {
            let result = frame::draw(
                state,
                renderer,
                assets,
                window,
                frame::OverlayFrameTiming {
                    dt,
                    display_fps,
                    display_ms,
                },
                screenshot_dir,
            );
            device_recovery::check_frame_result(state, renderer, result)
        })? {
            continue;
        }
        state.last_toast_id = state.editor.active_toast_id();
        persist_frame_settings(state, window);
        if state.quit || window.messages.closing.get() {
            break;
        }
        if !state.editor.scene_ready() {
            continue;
        }
        if !crate::logging::operation("frame_present", || {
            let presented = renderer.present(false);
            device_recovery::check_frame_result(state, renderer, presented)
        })? {
            continue;
        }
        pacer.pace(state, frame_start);
        if let Some((fps, ms)) = timing.take_display() {
            display_fps = fps as f32;
            display_ms = ms as f32;
            let next_title = title::format_title(state, renderer, fps, ms);
            sync_window_title(state, window, next_title);
        }
    }
    Ok(())
}

fn sync_window_title(state: &mut WindowState, window: &NativeWindow, next_title: String) {
    if state.last_title != next_title {
        window.title(next_title.clone());
        state.last_title = next_title;
    }
}

fn should_redraw_frame(
    state: &mut WindowState,
    renderer: &Renderer,
    input_or_scene_activity: bool,
) -> bool {
    let forced = std::mem::take(&mut state.force_redraw);
    let toast_changed = state.last_toast_id != state.editor.active_toast_id();
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let compare_active = state.pair_capture_requested || state.debug_compare.is_sync_enabled();
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let compare_active = false;
    let interactive = input_or_scene_activity
        || forced
        || toast_changed
        || state.screenshot_requested
        || compare_active
        || state.editor.has_pending_async_work()
        || state.ui.repaint_delay() <= Duration::from_millis(16);
    let ambient = renderer.needs_continuous_redraw(&state.options);
    state.ambient_only_frame = ambient && !interactive;
    interactive || ambient
}

fn compute_idle_wait(state: &WindowState) -> (u32, bool) {
    let toast_rem = state.editor.next_toast_remaining().unwrap_or(Duration::MAX);
    let scheduled = state.ui.repaint_delay().min(toast_rem);
    let cap = Duration::from_millis(250);
    let wait_ms = scheduled.min(cap).as_millis().clamp(1, 250) as u32;
    (wait_ms, scheduled <= cap)
}

fn persist_settings_on_exit(state: &mut WindowState, window: &NativeWindow) -> Result<()> {
    crate::logging::operation("settings_save_on_exit", || {
        maybe_persist_settings(state, window, true).context("Saving changed preferences on exit")
    })
}

fn is_user_activity_event(event: &wndproc::InputEvent) -> bool {
    !matches!(
        event,
        wndproc::InputEvent::FocusLost | wndproc::InputEvent::CaptureLost
    )
}

fn dispatch_input(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
) -> bool {
    window.pump();
    let (w, h) = window.client_size();
    state.ui.set_pixels_per_point(w, h, window.dpi_scale());
    let events = wndproc::coalesce_input_events(window.messages.take());
    let had_events = !events.is_empty();
    let now = Instant::now();
    for event in events {
        if is_user_activity_event(&event) {
            state.last_user_activity = now;
        }
        if state.editor.scene_ready() {
            actions::apply(state, window, renderer, assets, event);
        } else {
            device_recovery::input(state, window, event);
        }
    }
    window.messages.finish_pointer_dispatch(window.hwnd);
    had_events
}
