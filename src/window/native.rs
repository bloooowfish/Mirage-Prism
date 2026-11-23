use super::drag::End;
use super::wndproc::{Messages, wnd_proc};
use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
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

pub(super) struct NativeWindow {
    pub(super) hwnd: HWND,
    pub(super) messages: Box<Messages>,
    raw_input: bool,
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
        window.messages.active.set(true);
        Ok(window)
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
