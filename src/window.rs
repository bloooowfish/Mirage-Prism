use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use egui::PointerButton;
use glam::Vec3;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_F12,
    VK_LSHIFT, VK_MENU, VK_RSHIFT, VK_SHIFT, VK_SPACE, VK_TAB,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F9, VK_F10};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTDEVICE_FLAGS, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, ClipCursor, CreateWindowExW,
    DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetWindowLongPtrW, IDC_ARROW, LoadCursorW, MSG, PM_REMOVE, PeekMessageW,
    PostQuitMessage, RegisterClassExW, SW_SHOW, SetCursorPos, SetWindowLongPtrW, SetWindowTextW,
    ShowCursor, ShowWindow, TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::WindowsAndMessaging::{WM_DROPFILES, WM_SYSKEYDOWN};
use windows::core::{HSTRING, PCWSTR, w};

use crate::assets::GameAssets;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use crate::debug_compare::{DebugCompareInit, DebugCompareState};
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::Scene;
use crate::ui::UiOverlay;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SprintState {
    pub active: bool,
    was_moving: bool,
}

impl SprintState {
    pub fn toggle(&mut self) {
        self.active = !self.active;
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.was_moving = false;
    }

    /// Maintains 3× sprint boost until movement stops (`is_moving` transitions `true -> false`).
    pub fn step(&mut self, is_moving: bool) -> f32 {
        if !is_moving && self.was_moving {
            self.active = false;
        }
        self.was_moving = is_moving;
        if is_moving && self.active { 3.0 } else { 1.0 }
    }
}

struct WindowState {
    quit: bool,
    window_active: bool,
    limit_inactive_fps: bool,
    pending_resize: Option<(u32, u32)>,
    dragging: bool,
    cursor_hidden: bool,
    drag_anchor_screen: POINT,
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

#[cfg_attr(any(debug_assertions, feature = "debug-compare"), expect(clippy::too_many_arguments, clippy::cognitive_complexity, reason = "remediation: the comparison build adds camera polling and its initialization argument"))]
#[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: separate message dispatch and HWND ownership in the planned window lifecycle change")]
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
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let class_name = w!("MiragePrismWindow");
    let hinstance = unsafe { GetModuleHandleW(None)? };

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        lpszClassName: class_name,
        ..Default::default()
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        return Err(anyhow!("RegisterClassExW failed"));
    }

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    unsafe {
        AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
    }

    let title = w!("Mirage Prism");
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            title,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?
    };

    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x02,
        dwFlags: RAWINPUTDEVICE_FLAGS(0),
        hwndTarget: hwnd,
    };
    unsafe {
        RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32)
            .context("RegisterRawInputDevices failed")?;
    }

    let mut renderer = Renderer::new(Some(hwnd), width, height, assets, scene)
        .context("Failed creating windowed D3D11 Renderer")?;
    let ui_device = renderer.present_ui_targets().0.clone();
    let ui = UiOverlay::new(&ui_device)?;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_compare = DebugCompareState::new(&ui_device, debug_init)?;

    let mut state = Box::new(WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: true,
        pending_resize: None,
        dragging: false,
        cursor_hidden: false,
        drag_anchor_screen: POINT { x: 0, y: 0 },
        camera: initial_camera,
        sprint: SprintState::default(),
        options: initial_options,
        screenshot_requested: false,
        ui,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
    });

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *state as *mut WindowState) as isize);
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        DragAcceptFiles(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    let mut msg = MSG::default();
    let mut last_frame = Instant::now();
    let mut title_timer = Instant::now();
    let mut accum_frames = 0u32;
    let mut accum_secs = 0.0f64;
    let mut display_fps = 60.0f32;
    let mut display_ms = 16.67f32;

    loop {
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if state.quit {
            break;
        }

        if let Some((rw, rh)) = state.pending_resize.take() {
            renderer.resize(rw, rh)?;
        }

        let frame_start = Instant::now();
        let dt = (frame_start - last_frame).as_secs_f32().clamp(0.0001, 0.1);
        last_frame = frame_start;

        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        if let Some(dropped) = state.pending_dropped_ref.take() {
            let dev = renderer.present_ui_targets().0;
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
            update_camera_input(hwnd, &mut state.camera, &mut state.sprint, dt);
        } else {
            state.sprint.reset();
        }

        renderer.render(&state.camera, state.options)?;
        if state.screenshot_requested {
            state.screenshot_requested = false;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            let out_file = screenshot_dir.join(
                crate::debug_compare::format_debug_capture_filename(
                    &state.camera,
                    &state.options,
                    ts,
                ),
            );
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

        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        {
            let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
            state.debug_compare.render_overlay(dev, ctx, rtv, rw, rh)?;
        }

        let ui_actions = {
            let draw_calls = renderer.last_draw_calls();
            let stats = renderer.stats;
            let (dev, ctx, rtv, rw, rh) = renderer.present_ui_targets();
            state.ui.render(
                dev,
                ctx,
                rtv,
                rw,
                rh,
                dt,
                display_fps,
                display_ms,
                &stats,
                draw_calls,
                &mut state.camera,
                &mut state.options,
                &mut state.limit_inactive_fps,
                state.sprint.active,
                #[cfg(any(debug_assertions, feature = "debug-compare"))]
                hwnd,
                #[cfg(any(debug_assertions, feature = "debug-compare"))]
                &mut state.debug_compare,
            )?
        };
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

        // Disable DXGI SyncInterval=1 so arbitrary FPS caps (including >60 or non-divisors)
        // and 0=unlimited run accurately under sleep+spin frame pacing without VSync quantization.
        renderer.present(false)?;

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

        accum_frames += 1;
        accum_secs += f64::from(dt);
        if title_timer.elapsed().as_secs_f32() >= 0.25 && accum_frames > 0 {
            let fps = f64::from(accum_frames) / accum_secs.max(1e-5);
            let ms = 1000.0 / fps.max(0.01);
            display_fps = fps as f32;
            display_ms = ms as f32;
            let mode_name = debug_mode_name(state.options.debug_mode);
            let et_total_min = (state.options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
            let et_h = (et_total_min / 60) % 24;
            let et_m = et_total_min % 60;
            let ui_light = 5u8.saturating_sub(state.options.light_level.min(5));
            let cap_tag = if !state.window_active && state.limit_inactive_fps {
                " [BG 15 FPS]".to_string()
            } else if state.options.max_fps > 0 {
                format!(" [{} FPS]", state.options.max_fps)
            } else {
                " [UNL]".to_string()
            };
            let sprint_tag = if state.sprint.active { " [SPRINT]" } else { "" };
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            let compare_tag = format!(
                "{}{}",
                if state.debug_compare.is_sync_controlling_camera() {
                    " [SYNC]"
                } else if state.debug_compare.is_sync_enabled() {
                    " [SYNC-WAIT]"
                } else {
                    ""
                },
                if state.debug_compare.is_overlay_active() {
                    " [REF]"
                } else {
                    ""
                }
            );
            #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
            let compare_tag = "";
            let text = format!(
                "Mirage Prism | {fps:.1} FPS ({ms:.2} ms) | draws={} | UI_L={ui_light} (pkt {}) | ET={et_h:02}:{et_m:02} | {mode_name} | F={} P={} OSH={} VFX={} LS={} AO={} SH={} BL={} TAA={} FX={} | cam=({:.1},{:.1},{:.1}){cap_tag}{sprint_tag}{compare_tag}",
                renderer.last_draw_calls(),
                state.options.light_level,
                if state.options.show_furniture { "on" } else { "off" },
                if state.options.enable_point_lights { "on" } else { "off" },
                if state.options.enable_omni_shadows { "on" } else { "off" },
                if state.options.enable_vfx { "on" } else { "off" },
                if state.options.enable_lightshafts { "on" } else { "off" },
                if state.options.enable_gtao { "on" } else { "off" },
                if state.options.enable_shadows { "on" } else { "off" },
                if state.options.enable_bloom { "on" } else { "off" },
                if state.options.enable_taa { "on" } else { "off" },
                if state.options.enable_fxaa { "on" } else { "off" },
                state.camera.pos.x,
                state.camera.pos.y,
                state.camera.pos.z,
            );
            let wide = HSTRING::from(text);
            unsafe {
                let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
            }
            accum_frames = 0;
            accum_secs = 0.0;
            title_timer = Instant::now();
        }
    }

    end_drag(&mut state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    Ok(())
}

fn debug_mode_name(mode: u32) -> &'static str {
    match mode {
        1 => "1:Lit",
        2 => "2:Albedo",
        3 => "3:Normal",
        4 => "4:Spec/Rough",
        5 => "5:LightDiff",
        6 => "6:Depth",
        7 => "7:Wire",
        8 => "8:GTAO",
        9 => "9:Shadow",
        _ => "Lit",
    }
}

fn key_down(vk: u16) -> bool {
    // SAFETY: GetAsyncKeyState accepts a virtual-key code by value and borrows no caller storage.
    unsafe { (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0 }
}

fn update_camera_input(hwnd: HWND, camera: &mut Camera, sprint: &mut SprintState, dt: f32) {
    // SAFETY: GetForegroundWindow returns a borrowed handle used only for identity comparison.
    let focused = unsafe { GetForegroundWindow() == hwnd };
    if !focused {
        sprint.reset();
        return;
    }

    let fwd = camera.forward();
    let right = camera.right();
    let mut move_vec = Vec3::ZERO;
    if key_down(b'W' as u16) {
        move_vec += fwd;
    }
    if key_down(b'S' as u16) {
        move_vec -= fwd;
    }
    if key_down(b'D' as u16) {
        move_vec += right;
    }
    if key_down(b'A' as u16) {
        move_vec -= right;
    }
    if key_down(b'E' as u16) || key_down(VK_SPACE.0) {
        move_vec += Vec3::Y;
    }
    if key_down(b'Q' as u16) || key_down(b'C' as u16) {
        move_vec -= Vec3::Y;
    }
    let is_moving = move_vec.length_squared() > 1e-6;
    let mult = sprint.step(is_moving);
    if is_moving {
        camera.pos += move_vec.normalize() * camera.move_speed * mult * dt;
    }
}

fn client_screen_rect_and_center(hwnd: HWND) -> Option<(RECT, (i32, i32))> {
    let mut rc = RECT::default();
    // SAFETY: The caller's window handle is queried into initialized RECT/POINT storage valid for each call.
    unsafe {
        if GetClientRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let mut tl = POINT {
            x: rc.left,
            y: rc.top,
        };
        let mut br = POINT {
            x: rc.right,
            y: rc.bottom,
        };
        if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() {
            return None;
        }
        if br.x <= tl.x || br.y <= tl.y {
            return None;
        }
        let screen_rect = RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        };
        let cx = (tl.x + br.x) / 2;
        let cy = (tl.y + br.y) / 2;
        Some((screen_rect, (cx, cy)))
    }
}

#[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: move capture and cursor side effects outside the mutable drag-state borrow")]
fn begin_drag(hwnd: HWND, state: &mut WindowState) {
    if state.dragging {
        return;
    }
    unsafe {
        let _ = GetCursorPos(&mut state.drag_anchor_screen);
        if let Some((screen_rect, (cx, cy))) = client_screen_rect_and_center(hwnd) {
            let _ = ClipCursor(Some(&screen_rect));
            SetCapture(hwnd);
            if !state.cursor_hidden {
                while ShowCursor(false) >= 0 {}
                state.cursor_hidden = true;
            }
            let _ = SetCursorPos(cx, cy);
        } else {
            SetCapture(hwnd);
        }
    }
    state.dragging = true;
}

#[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: ReleaseCapture can reenter the window procedure while drag state is borrowed")]
fn end_drag(state: &mut WindowState) {
    if !state.dragging && !state.cursor_hidden {
        return;
    }
    let was_dragging = state.dragging;
    state.dragging = false;
    unsafe {
        let _ = ReleaseCapture();
        let _ = ClipCursor(None);
        if was_dragging {
            let _ = SetCursorPos(state.drag_anchor_screen.x, state.drag_anchor_screen.y);
        }
        if state.cursor_hidden {
            while ShowCursor(true) < 0 {}
            state.cursor_hidden = false;
        }
    }
}

fn lparam_mouse_pos(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

#[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: split message decoding from state access to handle reentrant Win32 callbacks")]
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_CLOSE => {
            end_drag(state);
            state.quit = true;
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => {
            end_drag(state);
            state.quit = true;
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            state.window_active = active_state != WA_INACTIVE;
            if !state.window_active {
                end_drag(state);
                state.sprint.reset();
            }
            LRESULT(0)
        }
        WM_KILLFOCUS | WM_CAPTURECHANGED => {
            end_drag(state);
            state.sprint.reset();
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if w > 0 && h > 0 {
                state.pending_resize = Some((w, h));
            }
            LRESULT(0)
        }
        WM_INPUT => {
            if state.dragging {
                let mut raw = RAWINPUT::default();
                let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                let copied = unsafe {
                    GetRawInputData(
                        HRAWINPUT(lparam.0 as _),
                        RID_INPUT,
                        Some((&mut raw as *mut RAWINPUT).cast()),
                        &mut size,
                        std::mem::size_of::<RAWINPUTHEADER>() as u32,
                    )
                };
                if copied != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
                    let flags = unsafe { raw.data.mouse.usFlags.0 };
                    if (flags & MOUSE_MOVE_ABSOLUTE.0) == 0 {
                        let dx = unsafe { raw.data.mouse.lLastX };
                        let dy = unsafe { raw.data.mouse.lLastY };
                        if dx != 0 || dy != 0 {
                            #[cfg(any(debug_assertions, feature = "debug-compare"))]
                            let allow_rotate = !state.debug_compare.is_sync_controlling_camera();
                            #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
                            let allow_rotate = true;
                            if allow_rotate {
                                state.camera.rotate(dx as f32, dy as f32);
                            }
                        }
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Primary, true);
            if !state.ui.wants_pointer() {
                begin_drag(hwnd, state);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Primary, false);
            end_drag(state);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Secondary, true);
            if !state.ui.wants_pointer() {
                begin_drag(hwnd, state);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Secondary, false);
            end_drag(state);
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Middle, true);
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let (x, y) = lparam_mouse_pos(lparam);
            state.ui.on_mouse_button(x, y, PointerButton::Middle, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                let mut cur = POINT::default();
                if unsafe { GetCursorPos(&mut cur).is_ok() }
                    && let Some((_, (cx, cy))) = client_screen_rect_and_center(hwnd)
                    && (cur.x != cx || cur.y != cy)
                {
                    unsafe {
                        let _ = SetCursorPos(cx, cy);
                    }
                }
            } else {
                let (x, y) = lparam_mouse_pos(lparam);
                state.ui.on_mouse_move(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            if state.ui.wants_pointer() {
                state.ui.on_mouse_wheel(delta);
            } else {
                state.camera.move_speed =
                    (state.camera.move_speed * (1.15f32.powf(delta))).clamp(0.5, 40.0);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                state.ui.on_char(ch);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            state.ui.on_modifiers(
                key_down(VK_SHIFT.0),
                key_down(VK_CONTROL.0),
                key_down(VK_MENU.0),
            );
            state.ui.on_key(wparam.0 as u16, false);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            state.ui.on_modifiers(
                key_down(VK_SHIFT.0),
                key_down(VK_CONTROL.0),
                key_down(VK_MENU.0),
            );
            state.ui.on_key(wparam.0 as u16, true);

            let repeat = (lparam.0 & (1 << 30)) != 0;
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            if !repeat && vk == VK_TAB {
                state.ui.visible = !state.ui.visible;
                return LRESULT(0);
            }
            if state.ui.wants_keyboard() {
                return LRESULT(0);
            }
            match vk.0 {
                0xDB => {
                    state.options.eorzea_hour = (state.options.eorzea_hour - 1.0).rem_euclid(24.0);
                    return LRESULT(0);
                }
                0xDD => {
                    state.options.eorzea_hour = (state.options.eorzea_hour + 1.0).rem_euclid(24.0);
                    return LRESULT(0);
                }
                _ => {}
            }
            if !repeat {
                match vk {
                    VK_ESCAPE => {
                        end_drag(state);
                        state.quit = true;
                        unsafe { PostQuitMessage(0) };
                    }
                    VK_F12 => {
                        state.screenshot_requested = true;
                    }
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    VK_F9 => {
                        state.debug_compare.toggle_overlay();
                    }
                    #[cfg(any(debug_assertions, feature = "debug-compare"))]
                    VK_F10 => {
                        state.debug_compare.toggle_sync();
                    }
                    VK_SHIFT | VK_LSHIFT | VK_RSHIFT => {
                        state.sprint.toggle();
                    }
                    _ => match wparam.0 as u8 {
                        b'1'..=b'9' => {
                            state.options.debug_mode = u32::from(wparam.0 as u8 - b'0');
                        }
                        b'L' => {
                            state.options.light_level = (state.options.light_level + 1) % 6;
                        }
                        b'F' => {
                            state.options.show_furniture = !state.options.show_furniture;
                        }
                        b'P' => {
                            state.options.enable_point_lights = !state.options.enable_point_lights;
                        }
                        b'G' => {
                            state.options.enable_gtao = !state.options.enable_gtao;
                        }
                        b'H' => {
                            state.options.enable_shadows = !state.options.enable_shadows;
                        }
                        b'J' => {
                            state.options.enable_vfx = !state.options.enable_vfx;
                        }
                        b'K' => {
                            state.options.enable_lightshafts = !state.options.enable_lightshafts;
                        }
                        b'U' => {
                            state.options.enable_auto_exposure = !state.options.enable_auto_exposure;
                        }
                        b'B' => {
                            state.options.enable_bloom = !state.options.enable_bloom;
                        }
                        b'X' => {
                            state.options.enable_fxaa = !state.options.enable_fxaa;
                        }
                        b'V' => {
                            state.options.enable_taa = !state.options.enable_taa;
                        }
                        b'O' => {
                            state.options.enable_omni_shadows = !state.options.enable_omni_shadows;
                        }
                        b'T' => {
                            const PRESETS: [f32; 4] = [12.0, 17.5, 0.0, 7.0];
                            let idx = PRESETS
                                .iter()
                                .position(|&h| (h - state.options.eorzea_hour).abs() < 0.6)
                                .map(|i| (i + 1) % PRESETS.len())
                                .unwrap_or(0);
                            state.options.eorzea_hour = PRESETS[idx];
                        }
                        _ => {}
                    },
                }
            }
            LRESULT(0)
        }
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        WM_SYSKEYDOWN => {
            let repeat = (lparam.0 & (1 << 30)) != 0;
            if !repeat
                && VIRTUAL_KEY(wparam.0 as u16) == VK_F10
                && !state.ui.wants_keyboard()
            {
                state.debug_compare.toggle_sync();
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut std::ffi::c_void);
            let len = unsafe { DragQueryFileW(hdrop, 0, None) };
            if len > 0 {
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) };
                if copied > 0 {
                    let path = PathBuf::from(String::from_utf16_lossy(&buf[..copied as usize]));
                    state.pending_dropped_ref = Some(path);
                }
            }
            unsafe { DragFinish(hdrop) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
