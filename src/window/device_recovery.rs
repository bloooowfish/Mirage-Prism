use super::{NativeWindow, WindowState, editor_bridge::SceneRecovery, wndproc::InputEvent};
use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::scene::Scene;
use crate::ui::UiOverlay;
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNOCANCEL, MessageBoxW};
use windows::core::HSTRING;

pub(super) fn check_frame_result(
    state: &mut WindowState,
    renderer: &Renderer,
    result: Result<()>,
) -> Result<bool> {
    let Err(error) = result else {
        return Ok(true);
    };
    use windows::Win32::Graphics::Dxgi::{
        DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    };
    if error
        .downcast_ref::<windows::core::Error>()
        .is_some_and(|e| {
            matches!(
                e.code(),
                DXGI_ERROR_DEVICE_HUNG | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET
            )
        })
    {
        state.editor.device_lost(error);
        return Ok(false);
    }
    let device = renderer.present_ui_targets().0;
    // SAFETY: The renderer retains the D3D11 device throughout this read-only status query.
    if let Err(reason) = unsafe { device.GetDeviceRemovedReason() } {
        state.editor.device_lost(error.context(reason));
        Ok(false)
    } else {
        Err(error)
    }
}

pub(super) fn retry(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    now: Instant,
) {
    if state.editor.scene_ready() {
        return;
    }
    window
        .messages
        .drag
        .end(window.hwnd, super::drag::End::LostFocus);
    state.ui.cancel_input(false);
    state.editor.retry_scene_if_due(renderer, assets, now);
    let Some(SceneRecovery::ReplaceDevice(due)) = state.editor.recovery else {
        return;
    };
    if now < due {
        return;
    }
    match replace_device(state, window, renderer, assets) {
        Ok(()) => {
            state.editor.recovery = None;
            let lang = state.editor.ui_state.ui_lang;
            state.editor.show_toast(lang.pick(
                "그래픽 장치와 마지막 확정 씬을 복구했습니다.",
                "Restored the graphics device and confirmed scene.",
                "グラフィックスデバイスと確定済みシーンを復元しました。",
            ));
        }
        Err(error) => {
            eprintln!("[mirage-prism] graphics device recovery failed: {error:#}");
            state.editor.recovery =
                Some(SceneRecovery::ReplaceDevice(now + Duration::from_secs(2)));
            let lang = state.editor.ui_state.ui_lang;
            state.editor.show_warning_toast(lang.pick(
                "그래픽 장치 복구에 실패했습니다.",
                "Graphics device recovery failed.",
                "グラフィックスデバイスの復元に失敗しました。",
            ));
        }
    }
}

fn replace_device(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
) -> Result<()> {
    let (w, h) = window.client_size();
    let input = state
        .editor
        .preview
        .scene_input(&state.editor.session.document, true);
    let scene = Scene::build_from_input(assets, &input)?;
    let next = Renderer::new_interactive(Some(window.hwnd), w, h, assets, &scene)?;
    let device = next.present_ui_targets().0;
    let mut ui = UiOverlay::new(device)?;
    ui.visible = state.ui.visible;
    ui.set_ui_scale_override(state.editor.ui_state.ui_scale_override);
    ui.set_pixels_per_point(w, h, window.dpi_scale());
    ui.ensure_icon_atlas(device)?;
    // SAFETY: GetFocus borrows this UI thread's focused window for a handle comparison.
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == window.hwnd {
        ui.gain_focus(super::wndproc::current_modifiers());
    } else {
        ui.cancel_input(true);
    }
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    state.debug_compare.restore_graphics(device)?;
    state.ui = ui;
    state.editor.icon_atlas = Default::default();
    state.editor.last_viewport_size = [w, h];
    *renderer = next;
    Ok(())
}

/// Keep close/save available even when the device used for egui cannot render a dialog.
pub(super) fn input(state: &mut WindowState, window: &NativeWindow, event: InputEvent) {
    match event {
        InputEvent::CloseRequested if state.editor.session.is_dirty() => {
            let lang = state.editor.ui_state.ui_lang;
            let text = lang.pick(
                "종료하기 전에 마지막 편집 내용을 저장할까요?",
                "Save the last confirmed edits before closing?",
                "終了する前に確定済みの編集を保存しますか？",
            );
            // SAFETY: The HWND belongs to the UI thread and the UTF-16 strings live through the synchronous dialog.
            let choice = unsafe {
                MessageBoxW(
                    Some(window.hwnd),
                    &HSTRING::from(text),
                    &HSTRING::from("Mirage Prism"),
                    MB_YESNOCANCEL | MB_ICONWARNING,
                )
            };
            if choice == IDYES {
                state.editor.save_active_preset();
                state.quit = !state.editor.session.is_dirty();
            } else if choice == windows::Win32::UI::WindowsAndMessaging::IDNO {
                state.quit = true;
            }
        }
        InputEvent::CloseRequested => state.quit = true,
        InputEvent::FocusGained(modifiers) => state.ui.gain_focus(modifiers),
        InputEvent::FocusLost => {
            state.ui.cancel_input(true);
            state.sprint.reset();
        }
        InputEvent::Key {
            vk,
            down: true,
            modifiers: [_, true, false],
            ..
        } if vk == u16::from(b'S') => state.editor.save_active_preset(),
        _ => {}
    }
}
