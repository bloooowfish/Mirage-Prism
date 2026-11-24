use super::drag::End;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use super::layout::fit_centered_aspect_rect;
use super::layout::{ScreenRect, WindowDisplayMode, fit_windowed_client_rect};
use super::wndproc::{Messages, wnd_proc};
use anyhow::{Context, Result, anyhow};
use egui::CursorIcon;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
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

struct WindowClass(HINSTANCE);

impl WindowClass {
    fn register() -> Result<Self> {
        // SAFETY: The process has a live executable module and the class name and callback are static.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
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

impl NativeWindow {
    pub(super) fn create(width: u32, height: u32) -> Result<Self> {
        let class = WindowClass::register()?;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        // SAFETY: All string pointers are static, rect is writable, and CreateWindowExW initially
        // dispatches with zero GWLP_USERDATA. The class guard outlives this window.
        let hwnd = unsafe {
            AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
            CreateWindowExW(
                Default::default(),
                CLASS,
                w!("Mirage Prism"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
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
            display_mode: WindowDisplayMode::Windowed,
            saved_windowed_rect: None,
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
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != ptr {
                return Err(anyhow!("Could not attach window message state"));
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

    pub(super) fn dpi_scale(&self) -> f32 {
        self.messages.dpi_scale.get()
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
        // SAFETY: hwnd belongs to the calling thread and MONITORINFO::cbSize is initialized before GetMonitorInfoW.
        unsafe {
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if monitor.is_invalid() {
                return None;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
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
        let mut chrome = RECT::default();
        // SAFETY: chrome is writable local storage passed to AdjustWindowRect to measure WS_OVERLAPPEDWINDOW borders.
        if unsafe { AdjustWindowRect(&mut chrome, WS_OVERLAPPEDWINDOW, false) }.is_err() {
            return;
        }
        let frame_w = (chrome.right - chrome.left).max(0);
        let frame_h = (chrome.bottom - chrome.top).max(0);
        let work_w = work_area.width().max(64);
        let work_h = work_area.height().max(64);
        let req_w = width.clamp(320, 16_384) as i32;
        let req_h = height.clamp(240, 16_384) as i32;
        let outer_w = (req_w + frame_w).clamp(320.min(work_w), work_w);
        let outer_h = (req_h + frame_h).clamp(240.min(work_h), work_h);
        let left = work_area.left + (work_w - outer_w) / 2;
        let top = work_area.top + (work_h - outer_h) / 2;
        self.apply_windowed_rect(ScreenRect {
            left,
            top,
            right: left + outer_w,
            bottom: top + outer_h,
        });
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
