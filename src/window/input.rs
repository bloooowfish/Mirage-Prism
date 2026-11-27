use glam::Vec3;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetForegroundWindow};

use crate::keybinds::CameraKeySet;
use crate::renderer::camera::Camera;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SprintState {
    pub active: bool,
    was_moving: bool,
}

impl SprintState {
    #[cfg(test)]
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

pub(super) fn key_down(vk: u16) -> bool {
    // SAFETY: GetAsyncKeyState accepts a virtual-key code by value and borrows no caller storage.
    unsafe { (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0 }
}

pub(super) fn update_camera_input(
    hwnd: HWND,
    camera: &mut Camera,
    sprint: &mut SprintState,
    dt: f32,
    hold_shift_sprint: bool,
    is_exterior: bool,
    keys: CameraKeySet,
) -> bool {
    // SAFETY: GetForegroundWindow returns a borrowed handle used only for identity comparison.
    let focused = unsafe { GetForegroundWindow() == hwnd };
    if !focused {
        sprint.reset();
        return false;
    }

    let fwd = camera.forward();
    let right = camera.right();
    let mut move_vec = Vec3::ZERO;
    if keys.forward.is_some_and(key_down) {
        move_vec += fwd;
    }
    if keys.backward.is_some_and(key_down) {
        move_vec -= fwd;
    }
    if keys.right.is_some_and(key_down) {
        move_vec += right;
    }
    if keys.left.is_some_and(key_down) {
        move_vec -= right;
    }
    if keys.up.is_some_and(key_down) || (keys.allow_space_up && key_down(VK_SPACE.0)) {
        move_vec += Vec3::Y;
    }
    if keys.down.is_some_and(key_down) || (keys.allow_c_down && key_down(b'C' as u16)) {
        move_vec -= Vec3::Y;
    }
    let is_moving = move_vec.length_squared() > 1e-6;
    let mult = if hold_shift_sprint {
        let boost = key_down(VK_SHIFT.0);
        sprint.active = is_moving && boost;
        if boost { 3.0 } else { 1.0 }
    } else {
        sprint.step(is_moving)
    };
    if is_moving {
        let eff_speed =
            crate::renderer::camera::effective_camera_move_speed(camera.move_speed, is_exterior);
        camera.pos += move_vec.normalize() * eff_speed * mult * dt;
        true
    } else {
        false
    }
}

pub(super) fn client_screen_rect_and_center(hwnd: HWND) -> Option<(RECT, (i32, i32))> {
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

pub(super) fn lparam_mouse_pos(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}
