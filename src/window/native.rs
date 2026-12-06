use super::drag::End;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use super::layout::fit_centered_aspect_rect;
use super::layout::{ScreenRect, WindowDisplayMode, fit_windowed_client_rect};
use super::wndproc::{Messages, wnd_proc};
use anyhow::{Context, Result};
use egui::CursorIcon;
use windows::Win32::Foundation::{
    ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, POINT, RECT, SetLastError, WIN32_ERROR,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, HIMC, IACE_DEFAULT,
    ImmAssociateContextEx, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow,
    ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::{
    RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RIDEV_REMOVE, RegisterRawInputDevices,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = w!("MiragePrismWindow");

pub(super) fn ensure_per_monitor_dpi_aware() {
    // SAFETY: Setting the process DPI awareness context takes a static sentinel handle and is idempotent.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn monitor_info_rects(monitor: HMONITOR) -> Option<(ScreenRect, ScreenRect)> {
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: monitor is a valid HMONITOR and MONITORINFO::cbSize is initialized before GetMonitorInfoW.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let m = info.rcMonitor;
    let w = info.rcWork;
    Some((
        ScreenRect {
            left: m.left,
            top: m.top,
            right: m.right,
            bottom: m.bottom,
        },
        ScreenRect {
            left: w.left,
            top: w.top,
            right: w.right,
            bottom: w.bottom,
        },
    ))
}

fn primary_monitor_rects() -> Option<(ScreenRect, ScreenRect)> {
    ensure_per_monitor_dpi_aware();
    // SAFETY: MonitorFromPoint takes a value-typed POINT and static flag with no borrowed pointers.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_info_rects(monitor)
}

pub(super) fn primary_monitor_rect() -> Option<ScreenRect> {
    primary_monitor_rects().map(|(monitor, _)| monitor)
}

fn windowed_chrome_size() -> Option<(i32, i32)> {
    let mut chrome = RECT::default();
    // SAFETY: chrome is writable local storage passed to AdjustWindowRect to measure WS_OVERLAPPEDWINDOW borders.
    if unsafe { AdjustWindowRect(&mut chrome, WS_OVERLAPPEDWINDOW, false) }.is_err() {
        return None;
    }
    Some((
        (chrome.right - chrome.left).max(0),
        (chrome.bottom - chrome.top).max(0),
    ))
}

fn centered_windowed_outer_rect(
    work_area: ScreenRect,
    width: u32,
    height: u32,
) -> Option<ScreenRect> {
    let (frame_w, frame_h) = windowed_chrome_size()?;
    let work_w = work_area.width().max(64);
    let work_h = work_area.height().max(64);
    let req_w = width.clamp(320, 16_384) as i32;
    let req_h = height.clamp(240, 16_384) as i32;
    let outer_w = (req_w + frame_w).clamp(320.min(work_w), work_w);
    let outer_h = (req_h + frame_h).clamp(240.min(work_h), work_h);
    let left = work_area.left + (work_w - outer_w) / 2;
    let top = work_area.top + (work_h - outer_h) / 2;
    Some(ScreenRect {
        left,
        top,
        right: left + outer_w,
        bottom: top + outer_h,
    })
}

struct WindowClass(HINSTANCE);

impl WindowClass {
    fn register() -> Result<Self> {
        ensure_per_monitor_dpi_aware();
        // SAFETY: The process has a live executable module and the class name and callback are static.
        unsafe {
            let module = GetModuleHandleW(None)?.into();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: module,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            Ok(Self(module))
        }
    }
}

impl Drop for WindowClass {
    fn drop(&mut self) {
        // SAFETY: The owning NativeWindow is destroyed before its class guard is dropped.
        unsafe {
            let _ = UnregisterClassW(CLASS, Some(self.0));
        }
    }
}

pub(super) fn apply_win32_cursor(icon: CursorIcon) {
    if icon == CursorIcon::None {
        // SAFETY: Clearing the current thread's cursor takes no borrowed pointers.
        unsafe {
            let _ = SetCursor(None);
        }
        return;
    }
    let idc = match icon {
        CursorIcon::Default
        | CursorIcon::ContextMenu
        | CursorIcon::Cell
        | CursorIcon::Alias
        | CursorIcon::Copy
        | CursorIcon::ZoomIn
        | CursorIcon::ZoomOut => IDC_ARROW,
        CursorIcon::Help => IDC_HELP,
        CursorIcon::PointingHand | CursorIcon::Grab | CursorIcon::Grabbing => IDC_HAND,
        CursorIcon::Progress => IDC_APPSTARTING,
        CursorIcon::Wait => IDC_WAIT,
        CursorIcon::Crosshair => IDC_CROSS,
        CursorIcon::Text | CursorIcon::VerticalText => IDC_IBEAM,
        CursorIcon::Move | CursorIcon::AllScroll => IDC_SIZEALL,
        CursorIcon::NoDrop | CursorIcon::NotAllowed => IDC_NO,
        CursorIcon::ResizeHorizontal
        | CursorIcon::ResizeEast
        | CursorIcon::ResizeWest
        | CursorIcon::ResizeColumn => IDC_SIZEWE,
        CursorIcon::ResizeVertical
        | CursorIcon::ResizeNorth
        | CursorIcon::ResizeSouth
        | CursorIcon::ResizeRow => IDC_SIZENS,
        CursorIcon::ResizeNeSw | CursorIcon::ResizeNorthEast | CursorIcon::ResizeSouthWest => {
            IDC_SIZENESW
        }
        CursorIcon::ResizeNwSe | CursorIcon::ResizeNorthWest | CursorIcon::ResizeSouthEast => {
            IDC_SIZENWSE
        }
        CursorIcon::None => return,
    };
    // SAFETY: Standard system cursor IDs are static OS resources loaded without heap allocation.
    unsafe {
        if let Ok(handle) = LoadCursorW(None, idc) {
            let _ = SetCursor(Some(handle));
        }
    }
}

pub(super) struct NativeWindow {
    pub(super) hwnd: HWND,
    pub(super) messages: Box<Messages>,
    raw_input: bool,
    display_mode: WindowDisplayMode,
    saved_windowed_rect: Option<RECT>,
    saved_was_maximized: bool,
    ime_enabled: Option<bool>,
    _class: WindowClass,
}

struct InitialWindowPlacement {
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    outer_w: i32,
    outer_h: i32,
    display_mode: WindowDisplayMode,
    saved_windowed_rect: Option<RECT>,
}

fn resolve_initial_placement(
    width: u32,
    height: u32,
    start_borderless: bool,
    windowed_size: (u32, u32),
) -> Result<InitialWindowPlacement> {
    if start_borderless {
        let fallback = ScreenRect {
            left: 0,
            top: 0,
            right: width.max(64) as i32,
            bottom: height.max(64) as i32,
        };
        let (monitor, work_area) = primary_monitor_rects().unwrap_or((fallback, fallback));
        let saved_windowed_rect =
            centered_windowed_outer_rect(work_area, windowed_size.0, windowed_size.1).map(|r| {
                RECT {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                }
            });
        return Ok(InitialWindowPlacement {
            style: WS_POPUP,
            x: monitor.left,
            y: monitor.top,
            outer_w: monitor.width().max(64),
            outer_h: monitor.height().max(64),
            display_mode: WindowDisplayMode::BorderlessFullscreen,
            saved_windowed_rect,
        });
    }
    if let Some((_, work_area)) = primary_monitor_rects()
        && let Some(outer) = centered_windowed_outer_rect(work_area, width, height)
    {
        return Ok(InitialWindowPlacement {
            style: WS_OVERLAPPEDWINDOW,
            x: outer.left,
            y: outer.top,
            outer_w: outer.width(),
            outer_h: outer.height(),
            display_mode: WindowDisplayMode::Windowed,
            saved_windowed_rect: None,
        });
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    // SAFETY: rect is writable stack storage passed to AdjustWindowRect.
    unsafe {
        AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
    }
    Ok(InitialWindowPlacement {
        style: WS_OVERLAPPEDWINDOW,
        x: CW_USEDEFAULT,
        y: CW_USEDEFAULT,
        outer_w: rect.right - rect.left,
        outer_h: rect.bottom - rect.top,
        display_mode: WindowDisplayMode::Windowed,
        saved_windowed_rect: None,
    })
}

fn window_state_error(code: WIN32_ERROR) -> anyhow::Error {
    let fault = crate::logging::ClassifiedError::new(
        "window_state_attach_failed",
        "Could not attach window message state",
    );
    if code == ERROR_SUCCESS {
        return fault.into();
    }
    fault
        .with_hresult_raw(windows::core::HRESULT::from_win32(code.0).0)
        .into()
}

impl NativeWindow {
    pub(super) fn create_with_mode(
        width: u32,
        height: u32,
        start_borderless: bool,
        windowed_size: (u32, u32),
    ) -> Result<Self> {
        let class = WindowClass::register()?;
        let placement = resolve_initial_placement(width, height, start_borderless, windowed_size)?;
        // SAFETY: All string pointers are static, and CreateWindowExW initially dispatches with
        // zero GWLP_USERDATA. The class guard outlives this window.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                CLASS,
                w!("Mirage Prism"),
                placement.style,
                placement.x,
                placement.y,
                placement.outer_w,
                placement.outer_h,
                None,
                None,
                Some(class.0),
                None,
            )?
        };
        let mut window = Self {
            hwnd,
            messages: Box::default(),
            raw_input: false,
            display_mode: placement.display_mode,
            saved_windowed_rect: placement.saved_windowed_rect,
            saved_was_maximized: false,
            ime_enabled: None,
            _class: class,
        };
        let ptr = std::ptr::from_ref(window.messages.as_ref()) as isize;
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RAWINPUTDEVICE_FLAGS(0),
            hwndTarget: hwnd,
        };
        // SAFETY: The boxed Messages stays at a fixed address across moves of its owner. Drop or
        // WM_NCDESTROY clears the slot before the Box goes away, including later error returns.
        unsafe {
            // A zero previous value is normal. Only a fresh last-error can distinguish failure.
            SetLastError(ERROR_SUCCESS);
            if SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr) == 0 {
                let code = GetLastError();
                if code != ERROR_SUCCESS {
                    return Err(window_state_error(code));
                }
            }
            SetLastError(ERROR_SUCCESS);
            let attached = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if attached != ptr {
                let code = if attached == 0 {
                    GetLastError()
                } else {
                    ERROR_SUCCESS
                };
                return Err(window_state_error(code));
            }
            RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32)
                .context("RegisterRawInputDevices")?;
            window.raw_input = true;
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            DragAcceptFiles(hwnd, true);
        }
        // SAFETY: hwnd is a valid window owned by the calling thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi > 0 {
            (dpi as f32 / 96.0).clamp(0.5, 4.0)
        } else {
            1.0
        };
        window.messages.dpi_scale.set(scale);
        window.messages.active.set(true);
        Ok(window)
    }

    pub(super) fn client_size(&self) -> (u32, u32) {
        let mut rect = RECT::default();
        // SAFETY: hwnd is a valid window owned by the calling thread and rect is writable stack storage.
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_ok() {
            let w = (rect.right - rect.left).max(1) as u32;
            let h = (rect.bottom - rect.top).max(1) as u32;
            return (w, h);
        }
        (1280, 720)
    }

    pub(super) fn windowed_client_size(&self) -> Option<(u32, u32)> {
        if self.is_borderless() {
            let r = self.saved_windowed_rect?;
            let (frame_w, frame_h) = windowed_chrome_size().unwrap_or((0, 0));
            let w = r.right - r.left - frame_w;
            let h = r.bottom - r.top - frame_h;
            return (w >= 64 && h >= 64).then_some((w as u32, h as u32));
        }
        // SAFETY: hwnd is a valid window owned by the calling thread; rect is writable stack storage.
        unsafe {
            if IsIconic(self.hwnd).as_bool() || IsZoomed(self.hwnd).as_bool() {
                return None;
            }
            let mut rect = RECT::default();
            if GetClientRect(self.hwnd, &mut rect).is_err() {
                return None;
            }
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            (w >= 64 && h >= 64).then_some((w as u32, h as u32))
        }
    }

    pub(super) fn dpi_scale(&self) -> f32 {
        self.messages.dpi_scale.get()
    }

    pub(super) fn dpi(&self) -> u32 {
        (self.dpi_scale() * 96.0).round().max(1.0) as u32
    }

    pub(super) fn sync_ime(&mut self, ime: Option<egui::output::IMEOutput>, ppp: f32) {
        let want_enabled = ime.is_some();
        if self.ime_enabled != Some(want_enabled) {
            let flags = if want_enabled { IACE_DEFAULT } else { 0 };
            // SAFETY: hwnd is owned by this thread; HIMC::default() associates default/disabled IME context per flags.
            unsafe {
                let _ = ImmAssociateContextEx(self.hwnd, HIMC::default(), flags);
            }
            self.ime_enabled = Some(want_enabled);
        }
        let Some(ime_out) = ime else {
            return;
        };
        // SAFETY: hwnd is valid on this thread; released immediately below when valid.
        let himc = unsafe { ImmGetContext(self.hwnd) };
        if himc.is_invalid() {
            return;
        }
        let scale = ppp.max(0.5);
        let cursor_x = (ime_out.cursor_rect.min.x * scale).round() as i32;
        let cursor_y = (ime_out.cursor_rect.max.y * scale).round() as i32;
        let comp = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT {
                x: cursor_x,
                y: cursor_y,
            },
            rcArea: RECT::default(),
        };
        let exclude = RECT {
            left: (ime_out.cursor_rect.min.x * scale).floor() as i32,
            top: (ime_out.cursor_rect.min.y * scale).floor() as i32,
            right: (ime_out.cursor_rect.max.x * scale).ceil() as i32,
            bottom: (ime_out.cursor_rect.max.y * scale).ceil() as i32,
        };
        let cand = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT {
                x: cursor_x,
                y: cursor_y,
            },
            rcArea: exclude,
        };
        // SAFETY: himc is valid and comp/cand stay pinned on the stack for both synchronous IMM calls, then himc is released.
        unsafe {
            let _ = ImmSetCompositionWindow(himc, &comp);
            let _ = ImmSetCandidateWindow(himc, &cand);
            let _ = ImmReleaseContext(self.hwnd, himc);
        }
    }

    pub(super) fn apply_cursor_icon(&self, icon: CursorIcon) {
        if self.messages.cursor_icon.get() == icon {
            return;
        }
        self.messages.cursor_icon.set(icon);
        if !self.messages.drag.is_locked() {
            apply_win32_cursor(icon);
        }
    }

    pub(super) fn is_minimized(&self) -> bool {
        // SAFETY: hwnd is a valid window owned by the calling thread.
        unsafe { IsIconic(self.hwnd).as_bool() }
    }

    pub(super) fn show(&self) {
        // SAFETY: The live owner supplies its HWND without borrowing mutable callback state.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
        }
    }

    pub(super) fn pump(&self) {
        let mut msg = MSG::default();
        // SAFETY: The message storage lives through each dispatch and no queue borrow spans reentry.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    self.messages.closing.set(true);
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub(super) fn title(&self, text: String) {
        let wide = HSTRING::from(text);
        // SAFETY: The title is NUL terminated and remains alive until the synchronous call returns.
        unsafe {
            let _ = SetWindowTextW(self.hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    pub(super) fn is_borderless(&self) -> bool {
        !matches!(self.display_mode, WindowDisplayMode::Windowed)
    }

    fn current_monitor_rects(&self) -> Option<(ScreenRect, ScreenRect)> {
        // SAFETY: hwnd belongs to the calling thread.
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        monitor_info_rects(monitor)
    }

    fn save_windowed_placement_if_needed(&mut self) {
        if self.is_borderless() {
            return;
        }
        // SAFETY: hwnd is a valid window owned by the calling thread; rect is writable local storage.
        unsafe {
            self.saved_was_maximized = IsZoomed(self.hwnd).as_bool();
            if !self.saved_was_maximized {
                let mut rect = RECT::default();
                if GetWindowRect(self.hwnd, &mut rect).is_ok() {
                    self.saved_windowed_rect = Some(rect);
                }
            }
        }
    }

    fn enter_borderless_rect(&mut self, rect: ScreenRect, mode: WindowDisplayMode) {
        self.save_windowed_placement_if_needed();
        // SAFETY: hwnd is owned by this thread; restoring before style switch avoids a maximized WS_POPUP frame glitch.
        unsafe {
            if !self.is_borderless() && self.saved_was_maximized {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let style = GetWindowLongW(self.hwnd, GWL_STYLE);
            let popup_style =
                (style & !(WS_OVERLAPPEDWINDOW.0 as i32)) | ((WS_POPUP | WS_VISIBLE).0 as i32);
            SetWindowLongW(self.hwnd, GWL_STYLE, popup_style);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
            );
        }
        self.display_mode = mode;
    }

    fn restore_windowed_from_saved(&mut self) {
        let saved_rect = self.saved_windowed_rect.take();
        let was_maximized = self.saved_was_maximized;
        self.saved_was_maximized = false;
        // SAFETY: hwnd is valid on this thread; restoring WS_OVERLAPPEDWINDOW and applying saved bounds or maximize state.
        unsafe {
            let style = GetWindowLongW(self.hwnd, GWL_STYLE);
            let win_style =
                (style & !(WS_POPUP.0 as i32)) | ((WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as i32);
            SetWindowLongW(self.hwnd, GWL_STYLE, win_style);
            if let Some(r) = saved_rect {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOP),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
            } else {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
            if was_maximized {
                let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
            }
        }
        self.display_mode = WindowDisplayMode::Windowed;
    }

    pub(super) fn toggle_borderless_fullscreen(&mut self) {
        self.set_borderless_fullscreen(!self.is_borderless());
    }

    pub(super) fn set_borderless_fullscreen(&mut self, enable: bool) {
        if !enable {
            if self.is_borderless() {
                self.restore_windowed_from_saved();
            }
            return;
        }
        if let Some((monitor_rect, _)) = self.current_monitor_rects() {
            self.enter_borderless_rect(monitor_rect, WindowDisplayMode::BorderlessFullscreen);
        }
    }

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub(super) fn apply_borderless_aspect_fit(&mut self, target_aspect: f32) {
        if let Some((monitor_rect, _)) = self.current_monitor_rects() {
            let fitted = fit_centered_aspect_rect(monitor_rect, target_aspect);
            self.enter_borderless_rect(
                fitted,
                WindowDisplayMode::BorderlessAspectFit(target_aspect),
            );
        }
    }

    fn apply_windowed_rect(&mut self, rect: ScreenRect) {
        self.saved_windowed_rect = None;
        self.saved_was_maximized = false;
        // SAFETY: hwnd is valid on this thread; switch to decorated WS_OVERLAPPEDWINDOW and position inside current monitor work area.
        unsafe {
            if self.is_borderless() {
                let style = GetWindowLongW(self.hwnd, GWL_STYLE);
                let win_style =
                    (style & !(WS_POPUP.0 as i32)) | ((WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as i32);
                SetWindowLongW(self.hwnd, GWL_STYLE, win_style);
            } else if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
            );
        }
        self.display_mode = WindowDisplayMode::Windowed;
    }

    pub(super) fn set_windowed_resolution(&mut self, width: u32, height: u32) {
        let Some((_, work_area)) = self.current_monitor_rects() else {
            return;
        };
        let Some(outer) = centered_windowed_outer_rect(work_area, width, height) else {
            return;
        };
        self.apply_windowed_rect(outer);
    }

    pub(super) fn fit_windowed_aspect(&mut self, target_aspect: f32) {
        let Some((_, work_area)) = self.current_monitor_rects() else {
            return;
        };
        let mut chrome = RECT::default();
        // SAFETY: chrome is writable local storage passed to AdjustWindowRect to measure WS_OVERLAPPEDWINDOW borders.
        if unsafe { AdjustWindowRect(&mut chrome, WS_OVERLAPPEDWINDOW, false) }.is_err() {
            return;
        }
        let frame_w = chrome.right - chrome.left;
        let frame_h = chrome.bottom - chrome.top;
        let rect = fit_windowed_client_rect(work_area, frame_w, frame_h, target_aspect);
        self.apply_windowed_rect(rect);
    }

    pub(super) fn apply_command(&mut self, cmd: crate::ui::WindowCommand) {
        match cmd {
            crate::ui::WindowCommand::ToggleBorderlessFullscreen => {
                self.toggle_borderless_fullscreen();
            }
            crate::ui::WindowCommand::SetBorderlessFullscreen(enable) => {
                self.set_borderless_fullscreen(enable);
            }
            crate::ui::WindowCommand::SetWindowedResolution(width, height) => {
                self.set_windowed_resolution(width, height);
            }
            crate::ui::WindowCommand::FitWindowedAspect(aspect) => {
                self.fit_windowed_aspect(aspect);
            }
        }
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        self.messages.closing.set(true);
        self.messages.drag.end(self.hwnd, End::Closed);
        // SAFETY: Native cleanup runs on the creator thread; the message box remains live until
        // Drop finishes. A window already destroyed externally has cleared its own association.
        unsafe {
            if self.raw_input {
                let device = RAWINPUTDEVICE {
                    usUsagePage: 1,
                    usUsage: 2,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: HWND::default(),
                };
                let _ = RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32);
            }
            if !self.messages.destroyed.get() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Queries the current Windows user's default UI language identifier (LANGID).
pub(crate) fn detect_win32_ui_lang_id() -> u16 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }

    // SAFETY: `GetUserDefaultUILanguage` takes no arguments and returns a value-typed Win32 LANGID.
    unsafe { GetUserDefaultUILanguage() }
}
