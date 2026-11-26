use super::arbitration::CaptureMode;
use super::input::client_screen_rect_and_center;
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{ClipCursor, GetCursorPos, SetCursorPos, ShowCursor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    Up(Button),
    Cancelled,
    LostFocus,
    LostCapture,
    Closed,
}

#[derive(Clone, Copy)]
struct Gesture {
    button: Button,
    mode: CaptureMode,
    anchor: Option<POINT>,
    clipped: bool,
    hidden_steps: usize,
}

#[derive(Default)]
pub(super) struct DragState {
    current: Cell<Option<Gesture>>,
    buttons: Cell<u8>,
    owns_capture: Cell<bool>,
}

impl DragState {
    pub(super) fn active(&self) -> bool {
        self.current.get().is_some()
    }

    pub(super) fn mode(&self) -> CaptureMode {
        self.current.get().map_or(CaptureMode::None, |g| g.mode)
    }

    pub(super) fn is_locked(&self) -> bool {
        self.mode() == CaptureMode::LockedLook
    }

    fn start_with_mode(&self, button: Button, mode: CaptureMode, anchor: Option<POINT>) -> bool {
        if mode == CaptureMode::None || self.active() {
            return false;
        }
        self.current.set(Some(Gesture {
            button,
            mode,
            anchor,
            clipped: false,
            hidden_steps: 0,
        }));
        true
    }

    #[cfg(test)]
    fn start(&self, button: Button, anchor: Option<POINT>) -> bool {
        self.start_with_mode(button, CaptureMode::LockedLook, anchor)
    }

    fn finish(&self, reason: End) -> Option<Gesture> {
        let gesture = self.current.get()?;
        if let End::Up(button) = reason
            && button != gesture.button
        {
            return None;
        }
        self.current.take()
    }

    /// Client buttons share one OS capture, including presses destined for egui.
    pub(super) fn pointer_button(
        &self,
        hwnd: HWND,
        button: egui::PointerButton,
        down: bool,
    ) -> bool {
        let bit = 1 << button as u8;
        if !down {
            self.buttons.set(self.buttons.get() & !bit);
            return true;
        }
        self.buttons.set(self.buttons.get() | bit);
        if !self.owns_capture.replace(true) {
            // SAFETY: This UI thread owns hwnd. SetCapture can synchronously reenter window procedures.
            unsafe {
                SetCapture(hwnd);
            }
        }
        // SAFETY: GetCapture returns the calling thread's window for an identity check.
        let acquired = unsafe { GetCapture() } == hwnd;
        if !acquired {
            self.owns_capture.set(false);
            self.buttons.set(0);
        }
        acquired
    }

    pub(super) fn finish_pointer_dispatch(&self, hwnd: HWND) {
        if self.buttons.get() == 0 {
            self.release_owned(hwnd);
        }
    }

    fn release_owned(&self, hwnd: HWND) {
        if self.owns_capture.replace(false) {
            // SAFETY: Clear ownership before synchronous WM_CAPTURECHANGED, and never release a foreign capture.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    pub(super) fn interrupt(&self, hwnd: HWND, reason: End) -> bool {
        let interrupted = self.buttons.get() != 0;
        self.end(hwnd, reason);
        interrupted
    }

    pub(super) fn capture_changed(&self, hwnd: HWND) -> bool {
        if !self.owns_capture.replace(false) {
            return false;
        }
        let pressed = self.buttons.replace(0) != 0;
        self.end(hwnd, End::LostCapture);
        pressed
    }

    pub(super) fn begin_with_mode(&self, hwnd: HWND, button: Button, mode: CaptureMode) {
        if mode == CaptureMode::None || !self.owns_capture.get() {
            return;
        }
        let anchor = if mode == CaptureMode::LockedLook {
            let mut pt = POINT::default();
            // SAFETY: pt is writable and read only after GetCursorPos succeeds.
            unsafe { GetCursorPos(&mut pt).ok().map(|()| pt) }
        } else {
            None
        };
        if !self.start_with_mode(button, mode, anchor) {
            return;
        }
        if mode == CaptureMode::ClientVisible {
            return;
        }
        let Some((rect, (cx, cy))) = client_screen_rect_and_center(hwnd) else {
            return;
        };
        let Some(mut gesture) = self.current.get() else {
            return;
        };
        // SAFETY: rect is a valid screen rectangle and lives throughout ClipCursor.
        gesture.clipped = unsafe { ClipCursor(Some(&rect)).is_ok() };
        loop {
            gesture.hidden_steps += 1;
            // SAFETY: ShowCursor adjusts the calling thread's counter, tracked for exact reversal.
            if unsafe { ShowCursor(false) } < 0 {
                break;
            }
        }
        self.current.set(Some(gesture));
        // SAFETY: Both coordinates are signed screen coordinates within this live window.
        unsafe {
            let _ = SetCursorPos(cx, cy);
        }
    }

    pub(super) fn end(&self, hwnd: HWND, reason: End) {
        if matches!(reason, End::LostFocus | End::Closed) {
            self.buttons.set(0);
            self.release_owned(hwnd);
        }
        let Some(gesture) = self.finish(reason) else {
            return;
        };
        // SAFETY: All restoration data was taken before any possibly reentrant call. A capture
        // transferred to another window is never released; only this gesture's hides are undone.
        unsafe {
            if gesture.clipped {
                let _ = ClipCursor(None);
            }
            for _ in 0..gesture.hidden_steps {
                ShowCursor(true);
            }
            if gesture.mode == CaptureMode::LockedLook
                && matches!(reason, End::Up(_) | End::Cancelled)
                && let Some(pt) = gesture.anchor
            {
                let _ = SetCursorPos(pt.x, pt.y);
            }
        }
    }

    pub(super) fn recenter(&self, hwnd: HWND) {
        if !self.is_locked() {
            return;
        }
        let mut pos = POINT::default();
        if let Some((_, (cx, cy))) = client_screen_rect_and_center(hwnd) {
            // SAFETY: pos is a live writable POINT and the destination uses screen coordinates.
            unsafe {
                if GetCursorPos(&mut pos).is_ok() && (pos.x, pos.y) != (cx, cy) {
                    let _ = SetCursorPos(cx, cy);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl crate::tests::logic::regressions::WindowDrag {
        pub(crate) fn button_up_then_capture_callback_restores_once() {
            let state = DragState::default();
            assert!(state.start(Button::Left, None));
            assert!(state.finish(End::Up(Button::Right)).is_none());
            assert!(state.finish(End::Up(Button::Left)).is_some());
            assert!(state.finish(End::LostCapture).is_none());
        }

        pub(crate) fn focus_and_external_capture_loss_are_idempotent_in_either_order() {
            for (first, second) in [
                (End::LostFocus, End::LostCapture),
                (End::LostCapture, End::LostFocus),
            ] {
                let state = DragState::default();
                assert!(state.start(Button::Right, None));
                assert!(state.finish(first).is_some());
                assert!(state.finish(second).is_none());
                assert!(state.finish(End::Up(Button::Right)).is_none());
                assert!(state.start(Button::Left, None));
            }
        }
    }

    #[test]
    fn drag_state_capture_modes_distinguish_client_visible_and_locked_look() {
        let state = DragState::default();
        assert_eq!(state.mode(), CaptureMode::None);
        assert!(!state.is_locked());
        assert!(!state.start_with_mode(Button::Left, CaptureMode::None, None));
        assert!(!state.active());

        assert!(state.start_with_mode(Button::Middle, CaptureMode::ClientVisible, None));
        assert!(state.active());
        assert_eq!(state.mode(), CaptureMode::ClientVisible);
        assert!(!state.is_locked());
        assert!(state.finish(End::Up(Button::Left)).is_none());
        assert!(state.finish(End::Up(Button::Middle)).is_some());
        assert_eq!(state.mode(), CaptureMode::None);

        assert!(state.start_with_mode(Button::Right, CaptureMode::LockedLook, None));
        assert!(state.is_locked());
        assert_eq!(state.mode(), CaptureMode::LockedLook);
        assert!(state.finish(End::LostFocus).is_some());
        assert_eq!(state.mode(), CaptureMode::None);
    }
}
