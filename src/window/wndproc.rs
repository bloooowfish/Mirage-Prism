use super::drag::{Button, DragState, End};
use super::input::{key_down, lparam_mouse_pos};
use egui::PointerButton;
use std::cell::{Cell, RefCell};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::VK_F10;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTHEADER, RID_INPUT,
    RIM_TYPEMOUSE,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) enum InputEvent {
    Move(f32, f32),
    Rotate(i32, i32),
    Button(f32, f32, PointerButton, bool),
    Wheel(f32),
    Char(char),
    Key {
        vk: u16,
        down: bool,
        repeat: bool,
        modifiers: [bool; 3],
    },
    ResetSprint,
    ToggleFullscreen,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    DropFile(PathBuf),
}

#[derive(Default)]
pub(super) struct Messages {
    events: RefCell<Vec<InputEvent>>,
    pub(super) drag: DragState,
    pub(super) closing: Cell<bool>,
    pub(super) destroyed: Cell<bool>,
    pub(super) active: Cell<bool>,
    pub(super) resize: Cell<Option<(u32, u32)>>,
    pub(super) wants_pointer: Cell<bool>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub(super) wants_keyboard: Cell<bool>,
}
impl Messages {
    fn push(&self, e: InputEvent) {
        self.events.borrow_mut().push(e);
    }
    pub(super) fn take(&self) -> Vec<InputEvent> {
        self.events.take()
    }
    fn pointer_button(&self, hwnd: HWND, msg: u32, pos: LPARAM) {
        let (pointer, button, down) = match msg {
            WM_LBUTTONDOWN => (PointerButton::Primary, Some(Button::Left), true),
            WM_LBUTTONUP => (PointerButton::Primary, Some(Button::Left), false),
            WM_RBUTTONDOWN => (PointerButton::Secondary, Some(Button::Right), true),
            WM_RBUTTONUP => (PointerButton::Secondary, Some(Button::Right), false),
            WM_MBUTTONDOWN => (PointerButton::Middle, None, true),
            _ => (PointerButton::Middle, None, false),
        };
        let (x, y) = lparam_mouse_pos(pos);
        self.push(InputEvent::Button(x, y, pointer, down));
        if let Some(button) = button {
            if !down {
                self.drag.end(hwnd, End::Up(button));
            } else if !self.wants_pointer.get() {
                self.drag.begin(hwnd, button);
            }
        }
    }
    fn key(&self, vk: WPARAM, flags: LPARAM, down: bool) {
        self.push(InputEvent::Key {
            vk: vk.0 as u16,
            down,
            repeat: flags.0 & (1 << 30) != 0,
            modifiers: [
                key_down(VK_SHIFT.0),
                key_down(VK_CONTROL.0),
                key_down(VK_MENU.0),
            ],
        });
    }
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
    if let Some(m) = messages {
        match msg {
            WM_NCDESTROY => {
                m.destroyed.set(true);
                m.closing.set(true);
                // SAFETY: Clear the non-owning callback pointer while the native window still exists.
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            WM_CLOSE | WM_DESTROY => {
                m.closing.set(true);
                m.drag.end(hwnd, End::Closed);
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                let active = (wp.0 & 0xffff) as u32 != WA_INACTIVE;
                m.active.set(active);
                if !active {
                    m.drag.end(hwnd, End::LostFocus);
                    m.push(InputEvent::ResetSprint);
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                m.drag.end(hwnd, End::LostFocus);
                m.push(InputEvent::ResetSprint);
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                m.drag.end(hwnd, End::LostCapture);
                return LRESULT(0);
            }
            WM_SIZE => {
                let (w, h) = ((lp.0 & 0xffff) as u32, ((lp.0 >> 16) & 0xffff) as u32);
                if w > 0 && h > 0 {
                    m.resize.set(Some((w, h)));
                }
                return LRESULT(0);
            }
            WM_INPUT => {
                if m.drag.active()
                    && let Some((x, y)) = mouse_delta(lp)
                {
                    m.push(InputEvent::Rotate(x, y));
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONUP => {
                m.pointer_button(hwnd, msg, lp);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                if m.drag.active() {
                    m.drag.recenter(hwnd);
                } else {
                    let (x, y) = lparam_mouse_pos(lp);
                    m.push(InputEvent::Move(x, y));
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                m.push(InputEvent::Wheel(
                    ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0,
                ));
                return LRESULT(0);
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wp.0 as u32) {
                    m.push(InputEvent::Char(ch));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN | WM_KEYUP => {
                m.key(wp, lp, msg == WM_KEYDOWN);
                return LRESULT(0);
            }
            WM_SYSKEYDOWN if wp.0 as u16 == VK_RETURN.0 && (lp.0 & (1 << 29)) != 0 => {
                if (lp.0 & (1 << 30)) == 0 {
                    m.push(InputEvent::ToggleFullscreen);
                }
                return LRESULT(0);
            }
            WM_SYSCHAR if wp.0 as u16 == VK_RETURN.0 && (lp.0 & (1 << 29)) != 0 => {
                return LRESULT(0);
            }
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            WM_SYSKEYDOWN if wp.0 as u16 == VK_F10.0 && !m.wants_keyboard.get() => {
                m.key(wp, lp, true);
                return LRESULT(0);
            }
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            WM_DROPFILES => {
                if let Some(p) = take_dropped_path(wp) {
                    m.push(InputEvent::DropFile(p));
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    // SAFETY: Forward the original message without retaining any native payload or mutable borrow.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
