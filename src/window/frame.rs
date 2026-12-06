use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use egui::{CursorIcon, TextureId};

use super::arbitration::{KeyMods, WorkspaceMode};
use super::{NativeWindow, WindowState, clipboard};
use crate::assets::GameAssets;
use crate::editor::viewport_cursor::ViewportCursor;
use crate::renderer::Renderer;
use crate::ui::editor::EditorUiContext;
use crate::ui::icon_atlas::ICON_ATLAS_USER_ID;
use crate::ui::{UiRenderContext, UiRenderInputs};

#[cfg(test)]
#[path = "../tests/sqpack/atmosphere_input.rs"]
mod atmosphere_input_tests;

/// The UI's cursor over panels; over the viewport, a cursor that says what a
/// click or drag does there (grab a gizmo handle, pan, place an item).
fn viewport_cursor_icon(state: &WindowState, ui_icon: CursorIcon) -> CursorIcon {
    if ui_icon != CursorIcon::Default {
        return ui_icon;
    }
    let viewport = &state.editor.viewport;
    let hit_ui = state.ui.wants_pointer_at(viewport.last_mouse_px);
    match viewport
        .arbitrator
        .viewport_cursor(hit_ui, viewport.hovered_gizmo_handle.is_some())
    {
        ViewportCursor::Default => ui_icon,
        ViewportCursor::GizmoHover => CursorIcon::Grab,
        ViewportCursor::GizmoDrag => CursorIcon::Grabbing,
        ViewportCursor::Pan => CursorIcon::Move,
        ViewportCursor::Aim => CursorIcon::Crosshair,
    }
}

#[derive(Clone, Copy)]
pub(super) struct OverlayFrameTiming {
    pub dt: f32,
    pub display_fps: f32,
    pub display_ms: f32,
}

pub(super) fn update_input(
    state: &mut WindowState,
    window: &NativeWindow,
    _renderer: &Renderer,
    dt: f32,
) -> bool {
    let mut cam_moved = false;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if let Some(dropped) = state.pending_dropped_ref.take() {
        let dev = _renderer.present_ui_targets().0;
        state.debug_compare.load_ref_image(dev, &dropped);
        cam_moved = true;
    }
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    state
        .debug_compare
        .poll_ffxiv_camera(&mut state.camera, &mut state.options);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let allow_manual_cam = !state.debug_compare.is_sync_controlling_camera();
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let allow_manual_cam = true;

    let mods = KeyMods {
        shift: super::input::key_down(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0),
        ctrl: super::input::key_down(windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0),
        alt: super::input::key_down(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0),
    };
    let dialog_open = state.editor.ui_state.has_open_modal();
    let allows_wasd = state
        .editor
        .viewport
        .arbitrator
        .allows_camera_wasd(state.ui.wants_keyboard() || dialog_open, mods);

    if allow_manual_cam && state.window_active && allows_wasd {
        let is_exterior =
            state.editor.session.active_scope() == crate::housing_scene::ids::ZoneScope::Exterior;
        let camera_keys = state.settings.keybinds.camera_keys();
        let moved = super::input::update_camera_input(
            window.hwnd,
            &mut state.camera,
            &mut state.sprint,
            dt,
            true,
            is_exterior,
            camera_keys,
        );
        if moved {
            cam_moved = true;
            state.editor.viewport.arbitrator.note_camera_moved();
            if state.editor.active_ghost().is_some() {
                state.editor.mark_ghost_hover_dirty();
            }
        }
    } else {
        state.sprint.reset();
    }
    cam_moved
}

pub(super) fn save_requested(state: &mut WindowState, renderer: &Renderer, screenshot_dir: &Path) {
    let lang = state.editor.ui_state.prefs.ui_lang;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if state.pair_capture_requested {
        state.pair_capture_requested = false;
        let dev = renderer.present_ui_targets().0;
        if let Err(err) =
            state
                .debug_compare
                .capture_ab_pair(dev, renderer, &state.camera, &state.options)
        {
            tracing::error!(target: "mirage_prism::window",
                operation = "comparison_capture", error_kind = crate::logging::error_kind(&err),
                "Comparison capture failed");
            state
                .editor
                .show_warning_toast(lang.t("actions.screenshot_failed"));
        } else {
            let pair_dir = state.debug_compare.pair_output_dir().display().to_string();
            state
                .editor
                .show_toast(lang.tf("actions.screenshot_saved", &[("file", &pair_dir)]));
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
        if let Err(err) = crate::screenshot::save_renderer_png(renderer, &out_file) {
            tracing::error!(target: "mirage_prism::window",
                operation = "screenshot_write", error_kind = crate::logging::error_kind(&err),
                "Screenshot write failed");
            state
                .editor
                .show_warning_toast(lang.t("actions.screenshot_failed"));
        } else {
            println!("[mirage-prism] saved screenshot: {}", out_file.display());
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            println!(
                "[debug-compare] capture cli: {}",
                crate::debug_compare::format_compare_cli_args(&state.camera, &state.options)
            );
            let saved_path = out_file.display().to_string();
            state
                .editor
                .show_toast(lang.tf("actions.screenshot_saved", &[("file", saved_path.as_str())]));
        }
    }
}

pub(super) fn draw(
    state: &mut WindowState,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    window: &mut NativeWindow,
    timing: OverlayFrameTiming,
    screenshot_dir: &Path,
) -> Result<()> {
    renderer.render(&state.camera, state.options)?;
    save_requested(state, renderer, screenshot_dir);
    overlay(state, renderer, assets, window, timing)
}

pub(super) fn overlay(
    state: &mut WindowState,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    window: &mut NativeWindow,
    timing: OverlayFrameTiming,
) -> Result<()> {
    let mode = state.editor.viewport.arbitrator.mode();
    if mode == WorkspaceMode::Edit {
        state.editor.refresh_validation();
        state.editor.refresh_idle_hover_if_dirty(
            &state.camera,
            renderer,
            assets,
            state.options.scene.show_furniture,
            &state.ui,
        );
        if state.editor.take_ghost_hover_dirty() {
            state.editor.refresh_ghost_hover_after_camera_move(
                &state.camera,
                renderer,
                assets,
                state.options.scene.show_furniture,
                &state.ui,
            );
        }
        let overlay_frame = state
            .editor
            .build_overlay_frame(&state.camera, state.options.scene.show_furniture);
        state
            .editor
            .render_overlay(renderer, assets, &state.camera, &overlay_frame)?;
    }

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    {
        let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
        state.debug_compare.render_overlay(dev, ctx, rtv, rw, rh)?;
    }

    let dpi_scale = window.dpi_scale();
    if mode == WorkspaceMode::Edit {
        let (dev, ctx, _, _, _) = renderer.present_ui_targets();
        let dev = dev.clone();
        let ctx = ctx.clone();
        state.ui.ensure_icon_atlas(&dev)?;
        state.editor.pump_icon_atlas(assets, &state.ui, &ctx)?;
    }

    let furniture_was_visible = state.options.scene.show_furniture;
    let crate::ui::ShellUiActions {
        ui: ui_actions,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        comparison,
    } = render_ui_pass(state, renderer, window, dpi_scale, timing)?;
    for &(before, after) in &ui_actions.render_edits {
        record_user_render_edit(state, renderer, assets, before.options, after.options, true);
        if (before.raw_hfov_deg - after.raw_hfov_deg).abs() > 1e-4 || before.hfov != after.hfov {
            state.cli_render.release_fov();
            state.settings.camera.hfov_deg = after.hfov;
        }
        if before.move_speed != after.move_speed {
            state.settings.camera.move_speed = after.move_speed;
        }
    }
    state
        .editor
        .viewport
        .arbitrator
        .set_wheel_mode(state.editor.ui_state.prefs.wheel_mode);

    if let Some(text) = ui_actions.platform.copy_text {
        let _ = clipboard::copy_text(window.hwnd, &text);
    }
    let (cw, ch) = window.client_size();
    let effective_ppp = state.ui.effective_pixels_per_point(cw, ch, dpi_scale);
    state.editor.viewport.last_ui_ppp = effective_ppp;
    window.sync_ime(ui_actions.platform.ime, effective_ppp);
    window.apply_cursor_icon(viewport_cursor_icon(state, ui_actions.platform.cursor_icon));

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    handle_debug_compare_request(state, renderer, window, comparison);

    if !window.messages.closing.get()
        && let Some(cmd) = ui_actions.window_cmd
    {
        super::apply_user_window_command(state, window, cmd);
    }
    window
        .messages
        .wants_keyboard
        .set(state.ui.wants_keyboard());

    if !ui_actions.editor_commands.is_empty() || state.editor.has_pending_preset() {
        dispatch_editor_commands(state, window, renderer, assets, ui_actions.editor_commands);
    }
    if state.options.scene.show_furniture != furniture_was_visible {
        state.editor.viewport.hovered_owner = None;
        state.editor.viewport.hovered_gizmo_handle = None;
        state.editor.mark_ghost_hover_dirty();
    }

    if !window.messages.closing.get()
        && let Some(cmd) = state.pending_window_cmd.take()
    {
        window.apply_command(cmd);
        state.settings_save_now = true;
    }

    Ok(())
}

pub(super) fn dispatch_editor_commands(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    commands: Vec<crate::ui::editor::EditorUiCommand>,
) {
    state.editor.dispatch_ui_commands(
        commands,
        super::editor_bridge::CommandDispatchEnv {
            hwnd: window.hwnd,
            drag: &window.messages.drag,
            renderer,
            assets,
            camera: &mut state.camera,
            options: &mut state.options,
            cli_render: &mut state.cli_render,
            limit_inactive_fps: &mut state.limit_inactive_fps,
            limit_idle_fps: &mut state.limit_idle_fps,
            settings: &mut state.settings,
            settings_save_now: &mut state.settings_save_now,
            pending_window_cmd: &mut state.pending_window_cmd,
            ui: &mut state.ui,
            quit: &mut state.quit,
        },
    );
}

fn render_ui_pass(
    state: &mut WindowState,
    renderer: &Renderer,
    window: &NativeWindow,
    dpi_scale: f32,
    timing: OverlayFrameTiming,
) -> Result<crate::ui::ShellUiActions> {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let draw_calls = renderer.last_draw_calls();
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let stats = renderer.stats;
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let _ = (timing.display_fps, timing.display_ms);
    let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
    state.editor.viewport.last_viewport_size = [rw, rh];
    let toast_data = state
        .editor
        .active_toast()
        .map(|(msg, is_warning)| (msg.to_owned(), is_warning));
    let active_ghost = state.editor.active_ghost();
    let mode = state.editor.viewport.arbitrator.mode();
    let tool = state.editor.viewport.arbitrator.tool();
    let coord_space = state.editor.view_flags.coord_space;
    let snap = state.editor.session.snap;
    let show_light_helpers = state.editor.view_flags.show_light_helpers;
    let show_snap_grid = state.editor.view_flags.show_snap_grid;
    let show_validation_highlights = state.editor.view_flags.show_validation_highlights;
    let auto_attach_wall_mounted = state.editor.view_flags.auto_attach_wall_mounted;
    let frame_index = state.editor.frame_index;
    let catalog_ref = state.editor.assets.catalog.clone();
    let gizmo_overlay = state
        .editor
        .build_gizmo_overlay_state(&state.camera, state.options.scene.show_furniture);

    let ui_frame = UiRenderContext {
        device: dev,
        ctx,
        rtv,
        width: rw,
        height: rh,
        dpi_scale,
        dt_sec: timing.dt,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        fps: timing.display_fps,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        frame_ms: timing.display_ms,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        stats: &stats,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        draw_calls,
        weather_catalog: renderer.weather_catalog(),
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        sprint_active: state.sprint.active,
        is_borderless: window.is_borderless(),
    };
    let mut editor_ctx = EditorUiContext {
        session: &state.editor.session,
        repo: &state.editor.library.repo,
        designs: &state.editor.library.designs,
        placement_hint: state.editor.viewport.placement_target.as_ref().map(
            |target| match target {
                crate::editor::designs::PlacementTarget::Furniture {
                    scope, catalog_id, ..
                } => crate::ui::editor::PlacementHint::Furniture {
                    scope: *scope,
                    catalog_id: *catalog_id,
                },
                crate::editor::designs::PlacementTarget::Design(d) => {
                    crate::ui::editor::PlacementHint::Design {
                        id: d.id.as_str(),
                        name: &d.name,
                        count: d.items.len(),
                    }
                }
            },
        ),
        catalog: catalog_ref.as_deref(),
        catalog_state: state.editor.assets.catalog_loader.poll(),
        icon_atlas: &mut state.editor.assets.icon_atlas,
        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
        frame_index,
        mode,
        tool,
        coord_space,
        snap,
        active_ghost,
        show_light_helpers,
        show_snap_grid,
        validation: Some(&state.editor.cached_validation),
        show_validation_highlights,
        auto_attach_wall_mounted,
        dpi_scale,
        status_toast: toast_data.as_ref().map(|(message, is_warning)| {
            crate::ui::editor::StatusToast {
                message: message.as_str(),
                is_warning: *is_warning,
            }
        }),
        gizmo_overlay,
    };

    state.ui.render(UiRenderInputs {
        frame: &ui_frame,
        camera: &mut state.camera,
        options: &mut state.options,
        limit_inactive_fps: &mut state.limit_inactive_fps,
        limit_idle_fps: &mut state.limit_idle_fps,
        editor_state: &mut state.editor.ui_state,
        editor_ctx: &mut editor_ctx,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: &mut state.debug_compare,
    })
}

pub(super) fn record_user_render_edit(
    state: &mut WindowState,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    before: crate::renderer::RenderOptions,
    after: crate::renderer::RenderOptions,
    merge: bool,
) {
    let mut accepted = after;
    if !state
        .editor
        .edit_atmosphere(renderer, assets, before, after, merge)
    {
        if before.atmosphere.light_level != after.atmosphere.light_level {
            state.options.atmosphere.light_level = before.atmosphere.light_level;
            accepted.atmosphere.light_level = before.atmosphere.light_level;
        }
        if before.atmosphere.eorzea_hour != after.atmosphere.eorzea_hour {
            state.options.atmosphere.eorzea_hour = before.atmosphere.eorzea_hour;
            accepted.atmosphere.eorzea_hour = before.atmosphere.eorzea_hour;
        }
        if before.atmosphere.weather_id != after.atmosphere.weather_id {
            state.options.atmosphere.weather_id = before.atmosphere.weather_id;
            accepted.atmosphere.weather_id = before.atmosphere.weather_id;
        }
    }
    if before.postfx.enable_housing_ssao != accepted.postfx.enable_housing_ssao {
        state
            .editor
            .preview
            .set_graphics_housing_ssao(accepted.postfx.enable_housing_ssao);
        state.options.postfx.enable_housing_ssao =
            state.editor.session.document.atmosphere.enable_ssao
                && accepted.postfx.enable_housing_ssao;
    }
    state.cli_render.release_edited_options(before, accepted);
    crate::launch::record_graphics_edit(&mut state.settings, before, accepted);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
fn handle_debug_compare_request(
    state: &mut WindowState,
    renderer: &Renderer,
    window: &mut NativeWindow,
    request: Option<crate::debug_compare::CompareRequest>,
) {
    if window.messages.closing.get() {
        return;
    }
    let Some(request) = request else {
        return;
    };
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

pub(super) struct FramePacer {
    timer: usize,
}

pub(crate) fn is_idle_fps_active(
    limit_idle_fps: bool,
    last_activity: Instant,
    now: Instant,
) -> bool {
    limit_idle_fps && now.saturating_duration_since(last_activity) >= super::IDLE_FPS_TIMEOUT
}

/// Whether the short ambient cap applies: the idle limit is enabled, the user has been quiet for
/// [`super::AMBIENT_FPS_COOLDOWN`], and the last frame was drawn only for ambient animation
/// (water, VFX, scene animation, convergence) rather than input or editor work.
pub(crate) fn is_ambient_fps_active(
    limit_idle_fps: bool,
    last_activity: Instant,
    now: Instant,
    ambient_only: bool,
) -> bool {
    limit_idle_fps
        && ambient_only
        && now.saturating_duration_since(last_activity) >= super::AMBIENT_FPS_COOLDOWN
}

/// Frame cap and whether pacing wakes on input. `idle` is the long no-input cap (15 fps),
/// `ambient` the short ambient-only cap (30 fps); both wake on input.
pub(crate) fn effective_target_fps(
    max_fps: u32,
    window_active: bool,
    limit_inactive_fps: bool,
    idle: (bool, bool),
) -> (Option<u32>, bool) {
    let (idle_fps_active, ambient_fps_active) = idle;
    let low_power = (!window_active && limit_inactive_fps) || idle_fps_active;
    let capped = |limit: u32| {
        if max_fps > 0 {
            max_fps.min(limit)
        } else {
            limit
        }
    };
    if low_power {
        (Some(capped(15)), true)
    } else if ambient_fps_active {
        (Some(capped(30)), true)
    } else if max_fps > 0 {
        (Some(max_fps), false)
    } else {
        (None, false)
    }
}

impl FramePacer {
    pub(super) fn new() -> Self {
        use windows::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, CreateWaitableTimerW,
            TIMER_ALL_ACCESS,
        };
        // SAFETY: Null security/name parameters allocate an unnamed private waitable timer owned by this struct.
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| CreateWaitableTimerW(None, false, None))
        };
        let timer = handle
            .ok()
            .filter(|h| !h.is_invalid() && !h.0.is_null())
            .map_or(0, |h| h.0 as usize);
        Self { timer }
    }

    pub(super) fn pace(&self, state: &WindowState, frame_start: Instant) {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObjectEx};
        use windows::Win32::UI::WindowsAndMessaging::{
            MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
        };

        let (target_fps, wake_on_input) = effective_target_fps(
            state.options.scene.max_fps,
            state.window_active,
            state.limit_inactive_fps,
            (state.idle_fps_active, state.ambient_fps_active),
        );
        let Some(fps) = target_fps else {
            return;
        };
        let target = Duration::from_secs_f64(1.0 / f64::from(fps));
        let elapsed = frame_start.elapsed();
        let Some(rem) = target.checked_sub(elapsed) else {
            return;
        };
        if rem < Duration::from_micros(250) {
            return;
        }
        if self.timer != 0 {
            let ticks_100ns = -((rem.as_nanos() / 100).max(1) as i64);
            let timeout_ms = (rem.as_millis() as u32).saturating_add(2);
            let handle = HANDLE(self.timer as *mut _);
            // SAFETY: `self.timer` is a live waitable timer handle owned until Drop and `ticks_100ns` is stack local.
            let waited = unsafe {
                SetWaitableTimer(handle, &ticks_100ns, 0, None, None, false).is_ok() && {
                    if wake_on_input {
                        MsgWaitForMultipleObjectsEx(
                            Some(&[handle]),
                            timeout_ms,
                            QS_ALLINPUT,
                            MWMO_INPUTAVAILABLE,
                        );
                    } else {
                        let _ = WaitForSingleObjectEx(handle, timeout_ms, false);
                    }
                    true
                }
            };
            if waited {
                return;
            }
        }
        if rem > Duration::from_millis(2) {
            std::thread::sleep(rem - Duration::from_millis(1));
        }
    }
}

impl Drop for FramePacer {
    fn drop(&mut self) {
        if self.timer != 0 {
            // SAFETY: `self.timer` was returned by CreateWaitableTimer{Ex}W and is closed once here.
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(
                    windows::Win32::Foundation::HANDLE(self.timer as *mut _),
                );
            }
            self.timer = 0;
        }
    }
}

pub(super) fn wait_idle_or_input(wait_ms: u32) -> bool {
    use windows::Win32::Foundation::WAIT_TIMEOUT;
    use windows::Win32::UI::WindowsAndMessaging::{
        MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
    };
    // SAFETY: Empty handle slice waits only on the UI thread's Win32 message queue or `wait_ms` timeout.
    let res = unsafe {
        MsgWaitForMultipleObjectsEx(None, wait_ms.max(1), QS_ALLINPUT, MWMO_INPUTAVAILABLE)
    };
    res == WAIT_TIMEOUT
}
