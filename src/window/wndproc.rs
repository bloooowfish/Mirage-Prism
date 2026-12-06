use super::drag::{DragState, End};
use super::input::lparam_mouse_pos;
use super::native::apply_win32_cursor;
use egui::{CursorIcon, PointerButton};
use std::cell::{Cell, RefCell};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::Ime::{
    GCS_COMPSTR, GCS_RESULTSTR, HIMC, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW,
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::VK_F10;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, VK_CONTROL, VK_F4, VK_MENU, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTHEADER, RID_INPUT,
    RIM_TYPEMOUSE,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, PartialEq)]
pub(crate) enum ImeInput {
    Enabled,
    Preedit(String),
    Commit(String),
    Disabled,
}

#[derive(Debug, PartialEq)]
pub(crate) enum InputEvent {
    Move(f32, f32),
    Rotate(i32, i32),
    Button {
        x: f32,
        y: f32,
        button: PointerButton,
        down: bool,
        modifiers: [bool; 3],
    },
    Wheel {
        px: [f32; 2],
        delta: f32,
        modifiers: [bool; 3],
    },
    Char(char),
    Ime(ImeInput),
    Key {
        vk: u16,
        down: bool,
        repeat: bool,
        modifiers: [bool; 3],
    },
    FocusGained([bool; 3]),
    FocusLost,
    CaptureLost,
    CloseRequested,
    ToggleFullscreen,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    DropFile(PathBuf),
}

pub(crate) fn coalesce_input_events(events: Vec<InputEvent>) -> Vec<InputEvent> {
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        match (out.last_mut(), ev) {
            (Some(InputEvent::Rotate(px, py)), InputEvent::Rotate(dx, dy)) => {
                *px = px.saturating_add(dx);
                *py = py.saturating_add(dy);
            }
            (Some(InputEvent::Move(px, py)), InputEvent::Move(x, y)) => {
                *px = x;
                *py = y;
            }
            (_, ev) => out.push(ev),
        }
    }
    out
}

pub(super) fn current_modifiers() -> [bool; 3] {
    // SAFETY: GetKeyState samples keyboard state for the message being dispatched on this UI thread.
    [VK_SHIFT, VK_CONTROL, VK_MENU].map(|key| unsafe { GetKeyState(i32::from(key.0)) < 0 })
}

fn mouse_modifiers(keys: WPARAM) -> [bool; 3] {
    // MK_SHIFT and MK_CONTROL are captured by Windows with each mouse message.
    let [_, _, alt] = current_modifiers();
    [keys.0 & 0x0004 != 0, keys.0 & 0x0008 != 0, alt]
}

struct ImmContext {
    hwnd: HWND,
    himc: HIMC,
}

impl ImmContext {
    fn acquire(hwnd: HWND) -> Option<Self> {
        // SAFETY: hwnd is a live window owned by this thread; the returned HIMC is released on Drop.
        let himc = unsafe { ImmGetContext(hwnd) };
        (!himc.is_invalid()).then_some(Self { hwnd, himc })
    }

    fn composition_string(&self, index: IME_COMPOSITION_STRING) -> Option<String> {
        // SAFETY: self.himc is a live input context; passing None/0 queries required byte length.
        let bytes = unsafe { ImmGetCompositionStringW(self.himc, index, None, 0) };
        if bytes < 0 {
            return None;
        }
        if bytes == 0 {
            return Some(String::new());
        }
        let unit_count = (bytes as usize) / size_of::<u16>();
        let mut buf = vec![0u16; unit_count];
        // SAFETY: buf provides at least `bytes` writable bytes for UTF-16 composition units.
        let copied = unsafe {
            ImmGetCompositionStringW(
                self.himc,
                index,
                Some(buf.as_mut_ptr().cast()),
                (unit_count * size_of::<u16>()) as u32,
            )
        };
        if copied < 0 {
            return None;
        }
        let copied_units = ((copied as usize) / size_of::<u16>()).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..copied_units]))
    }
}

impl Drop for ImmContext {
    fn drop(&mut self) {
        // SAFETY: Balances the successful ImmGetContext call for this window on the UI thread.
        unsafe {
            let _ = ImmReleaseContext(self.hwnd, self.himc);
        }
    }
}

pub(super) struct Messages {
    events: RefCell<Vec<InputEvent>>,
    pub(super) drag: DragState,
    pub(super) closing: Cell<bool>,
    pub(super) destroyed: Cell<bool>,
    pub(super) active: Cell<bool>,
    pub(super) resize: Cell<Option<(u32, u32)>>,
    pub(super) bounds_dirty: Cell<bool>,
    pub(super) wants_keyboard: Cell<bool>,
    pub(super) dpi_scale: Cell<f32>,
    pub(super) cursor_icon: Cell<CursorIcon>,
    pending_high_surrogate: Cell<Option<u16>>,
    focused: Cell<bool>,
}

impl Default for Messages {
    fn default() -> Self {
        Self {
            events: RefCell::new(Vec::new()),
            drag: DragState::default(),
            closing: Cell::new(false),
            destroyed: Cell::new(false),
            active: Cell::new(false),
            resize: Cell::new(None),
            bounds_dirty: Cell::new(true),
            wants_keyboard: Cell::new(false),
            dpi_scale: Cell::new(1.0),
            cursor_icon: Cell::new(CursorIcon::Default),
            pending_high_surrogate: Cell::new(None),
            focused: Cell::new(true),
        }
    }
}

impl Messages {
    fn push(&self, e: InputEvent) {
        self.events.borrow_mut().push(e);
    }

    pub(super) fn take(&self) -> Vec<InputEvent> {
        self.events.take()
    }

    pub(super) fn finish_pointer_dispatch(&self, hwnd: HWND) {
        self.drag.finish_pointer_dispatch(hwnd);
    }

    fn lose_focus(&self, hwnd: HWND) {
        self.pending_high_surrogate.set(None);
        self.drag.end(hwnd, End::LostFocus);
        if self.focused.replace(false) {
            self.push(InputEvent::FocusLost);
        }
    }

    fn pointer_button(&self, hwnd: HWND, msg: u32, keys: WPARAM, pos: LPARAM) {
        let (button, down) = match msg {
            WM_LBUTTONDOWN => (PointerButton::Primary, true),
            WM_LBUTTONUP => (PointerButton::Primary, false),
            WM_RBUTTONDOWN => (PointerButton::Secondary, true),
            WM_RBUTTONUP => (PointerButton::Secondary, false),
            WM_MBUTTONDOWN => (PointerButton::Middle, true),
            _ => (PointerButton::Middle, false),
        };
        let acquired = self.drag.pointer_button(hwnd, button, down);
        let (x, y) = lparam_mouse_pos(pos);
        self.push(InputEvent::Button {
            x,
            y,
            button,
            down,
            modifiers: mouse_modifiers(keys),
        });
        if down && !acquired {
            self.push(InputEvent::CaptureLost);
        }
    }

    fn key(&self, vk: WPARAM, flags: LPARAM, down: bool) {
        self.push(InputEvent::Key {
            vk: vk.0 as u16,
            down,
            repeat: flags.0 & (1 << 30) != 0,
            modifiers: current_modifiers(),
        });
    }

    fn handle_char(&self, unit: u16) {
        if (0xD800..=0xDBFF).contains(&unit) {
            self.pending_high_surrogate.set(Some(unit));
            return;
        }
        if (0xDC00..=0xDFFF).contains(&unit) {
            if let Some(high) = self.pending_high_surrogate.take() {
                let cp =
                    0x10000 + (((u32::from(high) - 0xD800) << 10) | (u32::from(unit) - 0xDC00));
                if let Some(ch) = char::from_u32(cp) {
                    self.push(InputEvent::Char(ch));
                }
            }
            return;
        }
        self.pending_high_surrogate.set(None);
        if let Some(ch) = char::from_u32(u32::from(unit)) {
            self.push(InputEvent::Char(ch));
        }
    }

    fn handle_ime_message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_IME_SETCONTEXT => {
                let masked = LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as usize as isize));
                // SAFETY: Forward masked WM_IME_SETCONTEXT so OS hides its detached composition box while keeping candidate UI.
                Some(unsafe { DefWindowProcW(hwnd, msg, wp, masked) })
            }
            WM_IME_STARTCOMPOSITION => {
                self.pending_high_surrogate.set(None);
                self.push(InputEvent::Ime(ImeInput::Enabled));
                Some(LRESULT(0))
            }
            WM_IME_COMPOSITION => {
                let flags = lp.0 as u32;
                if flags == 0 {
                    self.push(InputEvent::Ime(ImeInput::Preedit(String::new())));
                } else if let Some(imm) = ImmContext::acquire(hwnd) {
                    if (flags & GCS_RESULTSTR.0) != 0
                        && let Some(text) = imm.composition_string(GCS_RESULTSTR)
                        && !text.is_empty()
                    {
                        self.push(InputEvent::Ime(ImeInput::Commit(text)));
                    }
                    if (flags & GCS_COMPSTR.0) != 0
                        && let Some(text) = imm.composition_string(GCS_COMPSTR)
                    {
                        self.push(InputEvent::Ime(ImeInput::Preedit(text)));
                    }
                }
                Some(LRESULT(0))
            }
            WM_IME_ENDCOMPOSITION => {
                self.push(InputEvent::Ime(ImeInput::Preedit(String::new())));
                self.push(InputEvent::Ime(ImeInput::Disabled));
                Some(LRESULT(0))
            }
            WM_IME_CHAR => Some(LRESULT(0)),
            _ => None,
        }
    }

    fn handle_dpi_changed(&self, hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let new_dpi = (wp.0 & 0xFFFF) as u32;
        if new_dpi > 0 {
            self.dpi_scale.set((new_dpi as f32 / 96.0).clamp(0.5, 4.0));
        }
        let rect_ptr = lp.0 as *const RECT;
        if !rect_ptr.is_null() {
            // SAFETY: WM_DPICHANGED supplies a valid pointer to the suggested window RECT for this callback.
            let rect = unsafe { *rect_ptr };
            // SAFETY: hwnd belongs to this thread; apply Windows' suggested per-monitor DPI bounds.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        LRESULT(0)
    }

    fn dispatch(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(res) = self.handle_ime_message(hwnd, msg, wp, lp) {
            return Some(res);
        }
        match msg {
            WM_NCDESTROY => {
                self.destroyed.set(true);
                self.closing.set(true);
                // SAFETY: Clear the non-owning callback pointer while the native window still exists.
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                None
            }
            WM_CLOSE => {
                if self.drag.interrupt(hwnd, End::Closed) {
                    self.push(InputEvent::CaptureLost);
                }
                self.push(InputEvent::CloseRequested);
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                self.closing.set(true);
                self.drag.end(hwnd, End::Closed);
                Some(LRESULT(0))
            }
            WM_ACTIVATE => {
                let active = (wp.0 & 0xffff) as u32 != WA_INACTIVE;
                self.active.set(active);
                if !active {
                    self.lose_focus(hwnd);
                }
                // DefWindowProc assigns keyboard focus on activation.
                None
            }
            WM_SETFOCUS => {
                self.focused.set(true);
                self.push(InputEvent::FocusGained(current_modifiers()));
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                self.lose_focus(hwnd);
                Some(LRESULT(0))
            }
            WM_CANCELMODE => {
                if self.drag.interrupt(hwnd, End::LostFocus) {
                    self.push(InputEvent::CaptureLost);
                }
                // DefWindowProc also releases capture for menus and scrollbars. Do not
                // let a late notification release another HWND's newly acquired capture.
                // SAFETY: GetCapture borrows the capture owner on the current UI thread.
                let owner = unsafe { GetCapture() };
                (!owner.is_invalid() && owner != hwnd).then_some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                if self.drag.capture_changed(hwnd) {
                    self.push(InputEvent::CaptureLost);
                }
                Some(LRESULT(0))
            }
            WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize && lp.0 == 0 => {
                Some(LRESULT(0))
            }
            WM_DPICHANGED => Some(self.handle_dpi_changed(hwnd, wp, lp)),
            WM_SIZE => {
                let (w, h) = ((lp.0 & 0xffff) as u32, ((lp.0 >> 16) & 0xffff) as u32);
                if w > 0 && h > 0 {
                    self.resize.set(Some((w, h)));
                }
                self.bounds_dirty.set(true);
                Some(LRESULT(0))
            }
            WM_MOVE | WM_EXITSIZEMOVE | WM_DISPLAYCHANGE => {
                self.bounds_dirty.set(true);
                None
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT && !self.drag.is_locked() => {
                apply_win32_cursor(self.cursor_icon.get());
                Some(LRESULT(1))
            }
            WM_INPUT => {
                if self.drag.is_locked()
                    && let Some((x, y)) = mouse_delta(lp)
                {
                    self.push(InputEvent::Rotate(x, y));
                }
                None
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONUP => {
                self.pointer_button(hwnd, msg, wp, lp);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if self.drag.is_locked() {
                    self.drag.recenter(hwnd);
                } else {
                    let (x, y) = lparam_mouse_pos(lp);
                    self.push(InputEvent::Move(x, y));
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let (x, y) = lparam_mouse_pos(lp);
                let mut point = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                // SAFETY: WM_MOUSEWHEEL carries screen coordinates; convert them into this HWND's client pixels.
                if !unsafe { ScreenToClient(hwnd, &mut point) }.as_bool() {
                    return None;
                }
                self.push(InputEvent::Wheel {
                    px: [point.x as f32, point.y as f32],
                    delta: ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0,
                    modifiers: mouse_modifiers(wp),
                });
                Some(LRESULT(0))
            }
            WM_CHAR => {
                self.handle_char(wp.0 as u16);
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_KEYUP => {
                self.key(wp, lp, msg == WM_KEYDOWN);
                Some(LRESULT(0))
            }
            WM_SYSKEYDOWN if wp.0 as u16 == VK_RETURN.0 && (lp.0 & (1 << 29)) != 0 => {
                if (lp.0 & (1 << 30)) == 0 {
                    self.push(InputEvent::ToggleFullscreen);
                }
                Some(LRESULT(0))
            }
            WM_SYSKEYUP | WM_SYSKEYDOWN if wp.0 as u16 == VK_MENU.0 => {
                self.key(wp, lp, msg == WM_SYSKEYDOWN);
                None
            }
            WM_SYSCHAR if wp.0 as u16 == VK_RETURN.0 && (lp.0 & (1 << 29)) != 0 => Some(LRESULT(0)),
            WM_SYSKEYDOWN if is_alt_chord_hotkey(wp, lp) => {
                self.key(wp, lp, true);
                Some(LRESULT(0))
            }
            WM_SYSCHAR if is_alt_chord_hotkey(wp, lp) => Some(LRESULT(0)),
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            WM_SYSKEYDOWN if wp.0 as u16 == VK_F10.0 && !self.wants_keyboard.get() => {
                self.key(wp, lp, true);
                Some(LRESULT(0))
            }
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            WM_DROPFILES => {
                if let Some(p) = take_dropped_path(wp) {
                    self.push(InputEvent::DropFile(p));
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn is_alt_chord_hotkey(wp: WPARAM, lp: LPARAM) -> bool {
    if (lp.0 & (1 << 29)) == 0 {
        return false;
    }
    let vk = wp.0 as u16;
    !matches!(
        vk,
        x if x == VK_RETURN.0
            || x == VK_MENU.0
            || x == VK_F4.0
            || x == VK_SPACE.0
            || x == VK_TAB.0
    )
}

fn mouse_delta(lp: LPARAM) -> Option<(i32, i32)> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: The WM_INPUT handle is consumed synchronously into an aligned, bounded RAWINPUT.
    let copied = unsafe {
        GetRawInputData(
            HRAWINPUT(lp.0 as _),
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if copied == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE.0 {
        return None;
    }
    // SAFETY: The type tag selects the initialized mouse branch of the RAWINPUT union.
    let mouse = unsafe { raw.data.mouse };
    (mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0 && (mouse.lLastX != 0 || mouse.lLastY != 0))
        .then_some((mouse.lLastX, mouse.lLastY))
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
fn take_dropped_path(wp: WPARAM) -> Option<PathBuf> {
    let drop_handle = HDROP(wp.0 as *mut _);
    // SAFETY: WM_DROPFILES transfers this HDROP to the window. The buffer is sized in UTF-16 units
    // including its terminator, and DragFinish releases the native allocation exactly once.
    unsafe {
        let len = DragQueryFileW(drop_handle, 0, None);
        let mut buf = vec![0u16; len as usize + 1];
        let copied = DragQueryFileW(drop_handle, 0, Some(&mut buf)) as usize;
        DragFinish(drop_handle);
        (copied > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..copied])))
    }
}

pub(super) unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    // SAFETY: NativeWindow installs only its boxed Messages and removes the pointer before drop.
    // All callbacks and destruction run on the creator thread. Reentry shares only &Messages.
    let messages = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Messages).as_ref() };
    if let Some(m) = messages
        && let Some(result) = m.dispatch(hwnd, msg, wp, lp)
    {
        return result;
    }
    // SAFETY: Forward the original message without retaining any native payload or mutable borrow.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
