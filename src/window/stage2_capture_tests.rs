use super::wndproc::{ImeInput, InputEvent, Messages, wnd_proc};
use anyhow::{Result, ensure};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS,
    DESKTOP_WRITEOBJECTS, GetThreadDesktop, HDESK, SetThreadDesktop,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

struct PrivateDesktop {
    previous: HDESK,
    owned: HDESK,
}

impl PrivateDesktop {
    fn enter() -> Result<Self> {
        let name = HSTRING::from(format!("MiragePrismCaptureTest-{}", std::process::id()));
        // SAFETY: This fresh worker owns no windows or hooks. Its private desktop is never made the input desktop.
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId())?;
            let owned = CreateDesktopW(
                &name,
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0,
                None,
            )?;
            if let Err(err) = SetThreadDesktop(owned) {
                let _ = CloseDesktop(owned);
                return Err(err.into());
            }
            Ok(Self { previous, owned })
        }
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        // SAFETY: Both test HWNDs and their class have been destroyed on this thread first.
        unsafe {
            let _ = SetThreadDesktop(self.previous);
            let _ = CloseDesktop(self.owned);
        }
    }
}

struct TestWindows {
    hwnd: HWND,
    other: HWND,
    module: HINSTANCE,
    messages: Box<Messages>,
}

impl TestWindows {
    fn new() -> Result<Self> {
        let class = w!("MiragePrismStage2CaptureTest");
        // SAFETY: The class name and window procedure live through unregistration. The boxed Messages is stable until Drop.
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: module,
                lpszClassName: class,
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&wc) != 0,
                "private capture window class registration failed"
            );
            let mut windows = Self {
                hwnd: HWND::default(),
                other: HWND::default(),
                module,
                messages: Box::default(),
            };
            windows.hwnd = CreateWindowExW(
                Default::default(),
                class,
                w!("capture-owner"),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                Some(module),
                None,
            )?;
            let address = std::ptr::from_ref(windows.messages.as_ref()) as isize;
            SetWindowLongPtrW(windows.hwnd, GWLP_USERDATA, address);
            ensure!(GetWindowLongPtrW(windows.hwnd, GWLP_USERDATA) == address);
            windows.other = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("capture-target"),
                WS_POPUP,
                200,
                0,
                100,
                100,
                None,
                None,
                Some(module),
                None,
            )?;
            Ok(windows)
        }
    }

    fn send(&self, msg: u32, x: i16) {
        let point = LPARAM((x as u16 as isize) | (20isize << 16));
        self.message(msg, 0, point);
    }

    fn message(&self, msg: u32, argument: usize, param: LPARAM) {
        // SAFETY: This test sends synchronous value-only messages to its own HWND.
        unsafe {
            SendMessageW(self.hwnd, msg, Some(WPARAM(argument)), Some(param));
        }
    }

    fn captured(&self) -> HWND {
        // SAFETY: GetCapture borrows only this test thread's current window handle.
        unsafe { GetCapture() }
    }
}

impl Drop for TestWindows {
    fn drop(&mut self) {
        // SAFETY: These invisible HWNDs belong to the current test thread, and the boxed Messages remains alive throughout teardown.
        unsafe {
            if GetCapture() == self.hwnd || GetCapture() == self.other {
                let _ = ReleaseCapture();
            }
            if !self.other.is_invalid() {
                let _ = DestroyWindow(self.other);
            }
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = UnregisterClassW(w!("MiragePrismStage2CaptureTest"), Some(self.module));
        }
    }
}

fn capture_check() -> Result<()> {
    let _desktop = PrivateDesktop::enter()?;
    let windows = TestWindows::new()?;
    windows.send(WM_LBUTTONDOWN, 20);
    assert_eq!(
        windows.captured(),
        windows.hwnd,
        "capture must exist before the application drains Down"
    );
    windows.send(WM_RBUTTONDOWN, 20);
    windows.send(WM_LBUTTONUP, -12);
    let first = windows.messages.take();
    assert!(
        matches!(first.last(),Some(InputEvent::Button{button:egui::PointerButton::Primary,down:false,x,..}) if *x == -12.)
    );
    windows.messages.finish_pointer_dispatch(windows.hwnd);
    assert_eq!(
        windows.captured(),
        windows.hwnd,
        "right button still owns the capture"
    );
    windows.send(WM_RBUTTONUP, 150);
    let last = windows.messages.take();
    assert!(
        matches!(last.last(),Some(InputEvent::Button{button:egui::PointerButton::Secondary,down:false,x,..}) if *x == 150.)
    );
    windows.messages.finish_pointer_dispatch(windows.hwnd);
    assert_ne!(windows.captured(), windows.hwnd);
    assert!(
        !windows
            .messages
            .take()
            .iter()
            .any(|e| matches!(e, InputEvent::CaptureLost))
    );

    windows.send(WM_LBUTTONDOWN, 12);
    // SAFETY: The second test HWND is on the same isolated desktop and OS thread.
    unsafe {
        SetCapture(windows.other);
    }
    assert_eq!(windows.captured(), windows.other);
    let events = windows.messages.take();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, InputEvent::CaptureLost))
            .count(),
        1
    );
    windows.messages.finish_pointer_dispatch(windows.hwnd);
    assert_eq!(
        windows.captured(),
        windows.other,
        "never release another window's capture"
    );
    windows.message(WM_CANCELMODE, 0, LPARAM(0));
    assert_eq!(windows.captured(), windows.other);
    assert!(windows.messages.take().is_empty());
    focus_and_ime_check(&windows)?;
    Ok(())
}

fn focus_and_ime_check(windows: &TestWindows) -> Result<()> {
    // SAFETY: Both HWNDs are owned by this test thread on its private desktop.
    unsafe {
        let _ = ReleaseCapture();
        let _ = SetFocus(Some(windows.hwnd));
        ensure!(
            GetFocus() == windows.hwnd,
            "failed to assign private keyboard focus"
        );
    }
    windows.messages.take();
    windows.message(WM_LBUTTONDOWN, 0x0004 | 0x0008, LPARAM(20));
    windows.send(WM_IME_STARTCOMPOSITION, 0);
    windows.message(WM_CHAR, 0xD83D, LPARAM(0));
    // SAFETY: This synchronous focus transfer uses two live HWNDs on the same private desktop.
    unsafe {
        let _ = SetFocus(Some(windows.other));
        ensure!(GetFocus() == windows.other);
    }
    windows.message(WM_ACTIVATE, WA_INACTIVE as usize, LPARAM(0));
    windows.message(WM_CHAR, 0xDC00, LPARAM(0));
    let events = windows.messages.take();
    assert!(events.iter().any(|e| matches!(
        e,
        InputEvent::Button {
            down: true,
            modifiers: [true, true, _],
            ..
        }
    )));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, InputEvent::Ime(ImeInput::Enabled)))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, InputEvent::FocusLost))
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, InputEvent::Char(_) | InputEvent::CaptureLost))
    );
    assert_ne!(windows.captured(), windows.hwnd);
    // SAFETY: Restoring private test focus does not switch the user's input desktop.
    unsafe {
        let _ = SetFocus(Some(windows.hwnd));
    }
    assert!(
        windows
            .messages
            .take()
            .iter()
            .any(|e| matches!(e, InputEvent::FocusGained(_)))
    );
    windows.send(WM_LBUTTONDOWN, 15);
    windows.message(WM_CANCELMODE, 0, LPARAM(0));
    assert_ne!(windows.captured(), windows.hwnd);
    assert_eq!(
        windows
            .messages
            .take()
            .iter()
            .filter(|e| matches!(e, InputEvent::CaptureLost))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn stage2_win32_sync_capture_owner_multibutton_external_up_and_transfer() {
    std::thread::spawn(|| capture_check().unwrap())
        .join()
        .unwrap();
}
