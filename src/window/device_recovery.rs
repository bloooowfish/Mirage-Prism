use super::editor_bridge::EditorRuntime;
use super::recovery_state::DeviceIncident;
use super::{
    NativeWindow, WindowState,
    recovery_state::{DeviceLoss, SceneRecovery},
    wndproc::InputEvent,
};
use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::ui::UiOverlay;
use anyhow::Result;
use std::time::Instant;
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
    let trigger = crate::logging::hresult(&error);
    let device = renderer.present_ui_targets().0;
    // SAFETY: The renderer retains the original D3D11 device throughout this read-only status query.
    let removed = unsafe { device.GetDeviceRemovedReason() }
        .err()
        .map(|reason| reason.code());
    if !matches!(
        trigger,
        Some(DXGI_ERROR_DEVICE_HUNG | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
    ) && removed.is_none()
    {
        return Err(error);
    }
    state.editor.handle_device_loss(
        error,
        DeviceLoss {
            source: "frame",
            trigger_hresult: trigger.map(|hr| hr.0),
            removed_reason: removed.map(|hr| hr.0),
        },
    );
    Ok(false)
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
    let Some(SceneRecovery::ReplaceDevice(mut incident)) = state.editor.recovery else {
        return;
    };
    if !incident.attempt(now) {
        return;
    }
    let started = Instant::now();
    let result = replace_device(state, window, renderer, assets);
    finish_replacement(&mut state.editor, incident, now + started.elapsed(), result);
}

pub(super) fn finish_replacement(
    editor: &mut EditorRuntime,
    incident: DeviceIncident,
    finished: Instant,
    result: Result<()>,
) {
    let elapsed_ms = finished
        .saturating_duration_since(incident.started)
        .as_millis() as u64;
    match result {
        Ok(()) => {
            editor.recovery = None;
            tracing::info!(target: "mirage_prism::renderer::recovery", incident_id = incident.id,
                trigger_source = incident.source, attempt_count = incident.attempts,
                elapsed_ms, scene_reloaded = true,
                "Graphics device restored");
            let lang = editor.ui_state.prefs.ui_lang;
            editor.show_toast(lang.t("device_recovery.restored"));
        }
        Err(error) => {
            if incident.log_failed_attempt() {
                tracing::error!(target: "mirage_prism::renderer::recovery", incident_id = incident.id,
                    trigger_source = incident.source, attempt_count = incident.attempts,
                    elapsed_ms, error_kind = crate::logging::error_kind(&error),
                    hresult = crate::logging::hresult(&error).map(|code| code.0),
                    "Graphics device recovery failed");
            }
            editor.recovery = Some(SceneRecovery::ReplaceDevice(incident));
            let lang = editor.ui_state.prefs.ui_lang;
            editor.show_warning_toast(lang.t("device_recovery.failed"));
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
    let scene = crate::housing_scene::build_from_input(assets, &input)?;
    let next = Renderer::new_with_config(
        Some(window.hwnd),
        w,
        h,
        assets,
        &scene,
        crate::renderer::RendererConfig {
            enable_dynamic_scene: true,
            window_dpi: Some(window.dpi()),
            diag: Some(&crate::logging::AppDiagSink),
            prepared_device: None,
            scene_prefetch: None,
        },
    )?;
    let device = next.present_ui_targets().0;
    let mut ui = UiOverlay::new(device)?;
    ui.visible = state.ui.visible;
    ui.set_ui_scale_override(state.editor.ui_state.prefs.ui_scale_override);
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
    state.editor.assets.icon_atlas = Default::default();
    state.editor.assets.icon_decoder = None;
    state.editor.reset_graphics_for_new_device(&scene);
    state.editor.viewport.last_viewport_size = [w, h];
    *renderer = next;
    Ok(())
}

/// Keep close/save available even when the device used for egui cannot render a dialog.
pub(super) fn input(state: &mut WindowState, window: &NativeWindow, event: InputEvent) {
    match event {
        InputEvent::CloseRequested if state.editor.session.is_dirty() => {
            let lang = state.editor.ui_state.prefs.ui_lang;
            let text = lang.t("device_recovery.close_save_prompt");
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
                state.editor.save_active_preset_sync();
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
        } if vk == u16::from(b'S') => state.editor.save_active_preset_sync(),
        _ => {}
    }
}
