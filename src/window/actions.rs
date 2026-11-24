use super::{
    WindowState, clipboard,
    wndproc::{ImeInput, InputEvent},
};
use crate::ui::WindowCommand;
use egui::ImeEvent;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_ESCAPE, VK_F11, VK_F12, VK_LSHIFT, VK_RSHIFT, VK_SHIFT, VK_TAB,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F9, VK_F10};

pub(super) fn apply(state: &mut WindowState, hwnd: HWND, input: InputEvent) {
    match input {
        InputEvent::Key {
            vk,
            down,
            repeat,
            modifiers: [shift, ctrl, alt],
        } => {
            state.ui.on_modifiers(shift, ctrl, alt);
            if down && ctrl && !alt && state.ui.wants_keyboard() {
                synthesize_text_clipboard(state, hwnd, vk);
            }
            state.ui.on_key(vk, down, repeat);
            if down {
                hotkey(state, VIRTUAL_KEY(vk), repeat, ctrl, alt);
            }
        }
        InputEvent::Ime(ime) => {
            let ev = match ime {
                ImeInput::Enabled => ImeEvent::Enabled,
                ImeInput::Preedit(s) => ImeEvent::Preedit(s),
                ImeInput::Commit(s) => ImeEvent::Commit(s),
                ImeInput::Disabled => ImeEvent::Disabled,
            };
            state.ui.on_ime(ev);
        }
        InputEvent::ResetSprint => state.sprint.reset(),
        InputEvent::ToggleFullscreen => {
            state.pending_window_cmd = Some(WindowCommand::ToggleBorderlessFullscreen);
        }
        InputEvent::Move(x, y) => state.ui.on_mouse_move(x, y),
        InputEvent::Button(x, y, b, down) => state.ui.on_mouse_button(x, y, b, down),
        InputEvent::Wheel(delta) => {
            if state.ui.wants_pointer() {
                state.ui.on_mouse_wheel(delta);
            } else {
                state.camera.move_speed =
                    (state.camera.move_speed * 1.15_f32.powf(delta)).clamp(0.5, 40.0);
            }
        }
        InputEvent::Rotate(x, y) => {
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            if state.debug_compare.is_sync_controlling_camera() {
                return;
            }
            state.camera.rotate(x as f32, y as f32);
        }
        InputEvent::Char(ch) => state.ui.on_char(ch),
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        InputEvent::DropFile(path) => state.pending_dropped_ref = Some(path),
    }
}

fn synthesize_text_clipboard(state: &mut WindowState, hwnd: HWND, vk: u16) {
    match vk as u8 {
        b'C' => state.ui.on_copy(),
        b'X' => state.ui.on_cut(),
        b'V' => {
            if let Ok(Some(text)) = clipboard::read_text(hwnd)
                && !text.is_empty()
            {
                state.ui.on_paste(text);
            }
        }
        _ => {}
    }
}

fn hotkey(state: &mut WindowState, vk: VIRTUAL_KEY, repeat: bool, ctrl: bool, alt: bool) {
    if state.ui.wants_keyboard() {
        return;
    }
    if !repeat && vk == VK_TAB && !ctrl && !alt {
        state.ui.visible = !state.ui.visible;
        return;
    }
    if !ctrl && !alt {
        match vk.0 {
            0xDB => {
                state.options.eorzea_hour = (state.options.eorzea_hour - 1.0).rem_euclid(24.0);
                return;
            }
            0xDD => {
                state.options.eorzea_hour = (state.options.eorzea_hour + 1.0).rem_euclid(24.0);
                return;
            }
            _ => {}
        }
    }
    if repeat {
        return;
    }
    match vk {
        VK_ESCAPE => {
            state.quit = true;
        }
        VK_F11 => {
            state.pending_window_cmd = Some(WindowCommand::ToggleBorderlessFullscreen);
        }
        VK_F12 => {
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            if ctrl || state.debug_compare.f12_captures_pair() {
                state.pair_capture_requested = true;
            } else {
                state.screenshot_requested = true;
            }
            #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
            {
                let _ = ctrl;
                state.screenshot_requested = true;
            }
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
        _ if !ctrl && !alt => apply_view_letter_hotkey(state, vk.0 as u8),
        _ => {}
    }
}

fn apply_view_letter_hotkey(state: &mut WindowState, key: u8) {
    match key {
        b'1'..=b'9' => {
            state.options.debug_mode = u32::from(key - b'0');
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
    }
}
