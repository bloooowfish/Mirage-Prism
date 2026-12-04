use egui::{ImeEvent, PointerButton};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_BACK, VK_ESCAPE, VK_SPACE, VK_TAB,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F9, VK_F10, VK_F12};

use super::arbitration::{
    ArbitrationEvent, EditTool, InteractionState, KeyMods, MouseBtn, WorkspaceMode,
};
use super::editor_bridge::ViewportEnv;
use super::native::NativeWindow;
use super::wndproc::{ImeInput, InputEvent};
use super::{WindowState, clipboard};
use crate::assets::GameAssets;
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{CoordSpace, RotationPivot};
use crate::housing_scene::ids::ObjectId;
use crate::keybinds::{KeyCombo, ShortcutAction, is_modifier_vk};
use crate::renderer::Renderer;
use crate::ui::WindowCommand;
use crate::ui::editor::{
    EditorUiCommand, LeftDrawerTab, OptionsTab, PendingUnsavedAction, SelectionCmd, SettingsCmd,
    TransformCmd, WorkspaceCmd,
};

/// Tab and Space normally belong to the viewport (HUD toggle, camera up), so
/// they are kept from the UI unless a text field has focus. Inside a dialog
/// they move focus and press buttons instead.
pub(crate) fn ui_nav_key_blocked(vk: u16, ui_wants_keyboard: bool, dialog_open: bool) -> bool {
    !ui_wants_keyboard && !dialog_open && matches!(VIRTUAL_KEY(vk), VK_SPACE | VK_TAB)
}

/// Whether a key press may run an editor/scene shortcut. While any modal
/// dialog is open, scene/editor shortcuts stay blocked behind the modal.
pub(crate) fn dialog_owns_key(_vk: u16, dialog_open: bool) -> bool {
    dialog_open
}

pub(crate) fn select_all_command(ids: Vec<ObjectId>) -> EditorUiCommand {
    EditorUiCommand::Selection(SelectionCmd::SelectObjects {
        ids,
        mode: SelectionMode::Replace,
        drill_down: true,
    })
}

fn rotate_shortcut_delta_rad(angle_step_deg: Option<f32>, shift: bool) -> f32 {
    let step = angle_step_deg.unwrap_or(15.0).to_radians();
    if shift { -step } else { step }
}

pub(crate) fn rotate_shortcut_command(angle_step_deg: Option<f32>, shift: bool) -> EditorUiCommand {
    EditorUiCommand::Transform(TransformCmd::RotateSelected {
        delta_rad: rotate_shortcut_delta_rad(angle_step_deg, shift),
        pivot: RotationPivot::SelectionCenter,
    })
}

pub(super) fn apply(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    input: InputEvent,
) {
    match input {
        InputEvent::Key {
            vk,
            down,
            repeat,
            modifiers,
        } => handle_key_event(
            state,
            window,
            renderer,
            assets,
            (vk, down, repeat, modifiers),
        ),
        InputEvent::Ime(ime) => {
            let ev = match ime {
                ImeInput::Enabled => ImeEvent::Enabled,
                ImeInput::Preedit(s) => ImeEvent::Preedit(s),
                ImeInput::Commit(s) => ImeEvent::Commit(s),
                ImeInput::Disabled => ImeEvent::Disabled,
            };
            state.ui.on_ime(ev);
        }
        InputEvent::FocusGained(modifiers) => state.ui.gain_focus(modifiers),
        InputEvent::FocusLost | InputEvent::CaptureLost => {
            let focus_lost = matches!(input, InputEvent::FocusLost);
            if focus_lost {
                state.sprint.reset();
            }
            let event = if focus_lost {
                ArbitrationEvent::FocusLost
            } else {
                ArbitrationEvent::CaptureLost
            };
            let mut env = make_viewport_env(state, window, renderer, assets);
            if env.ctx.ui.cancel_input(focus_lost) {
                env.editor
                    .cancel_inspector_drag(env.ctx.renderer, env.ctx.assets, env.ctx.options);
            }
            env.editor
                .handle_arbitration_event(event, None, None, &mut env.ctx);
        }
        InputEvent::CloseRequested => {
            state.editor.request_close_or_quit(
                &mut state.ui,
                &mut state.quit,
                window.hwnd,
                &window.messages.drag,
            );
        }
        InputEvent::ToggleFullscreen => {
            if state.editor.ui_state.prefs.capturing_keybind.is_some() {
                return;
            }
            super::request_user_window_command(
                state,
                window,
                WindowCommand::ToggleBorderlessFullscreen,
            );
        }
        InputEvent::Move(x, y) => {
            state.ui.on_mouse_move(x, y);
            let mut env = make_viewport_env(state, window, renderer, assets);
            env.editor.handle_mouse_move([x, y], &mut env.ctx);
        }
        InputEvent::Button {
            x,
            y,
            button,
            down,
            modifiers: [shift, ctrl, alt],
        } => {
            state.ui.on_modifiers(shift, ctrl, alt);
            let mods = KeyMods { shift, ctrl, alt };
            let btn = pointer_to_mouse_btn(button);
            let mut env = make_viewport_env(state, window, renderer, assets);
            env.editor
                .handle_mouse_button([x, y], btn, down, mods, &mut env.ctx);
        }
        InputEvent::Wheel {
            px,
            delta,
            modifiers: [shift, ctrl, alt],
        } => {
            state.ui.on_modifiers(shift, ctrl, alt);
            let mods = KeyMods { shift, ctrl, alt };
            let speed_before = state.camera.move_speed;
            let mut env = make_viewport_env(state, window, renderer, assets);
            env.editor.handle_mouse_wheel(px, delta, mods, &mut env.ctx);
            let speed_after = state.camera.move_speed;
            if (speed_after - speed_before).abs() > 1e-4 {
                state.settings.camera.move_speed = speed_after;
                let lang = state.editor.ui_state.prefs.ui_lang;
                let is_exterior = state.editor.session.active_scope()
                    == crate::housing_scene::ids::ZoneScope::Exterior;
                let speed_str = format!("{speed_after:.1}");
                let msg = if is_exterior {
                    let eff =
                        crate::renderer::camera::effective_camera_move_speed(speed_after, true);
                    let eff_str = format!("{eff:.1}");
                    lang.tf(
                        "actions.move_speed_exterior",
                        &[("speed", &speed_str), ("effective", &eff_str)],
                    )
                } else {
                    lang.tf("actions.move_speed", &[("speed", &speed_str)])
                };
                state.editor.show_toast(msg);
            }
        }
        InputEvent::Rotate(x, y) => {
            let mut env = make_viewport_env(state, window, renderer, assets);
            env.editor
                .handle_raw_mouse_delta(x as f32, y as f32, &mut env.ctx);
        }
        InputEvent::Char(ch) => state.ui.on_char(ch),
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        InputEvent::DropFile(path) => state.pending_dropped_ref = Some(path),
    }
}

struct SplitViewportEnv<'a> {
    editor: &'a mut super::editor_bridge::EditorRuntime,
    ctx: ViewportEnv<'a>,
}

fn make_viewport_env<'a>(
    state: &'a mut WindowState,
    window: &'a NativeWindow,
    renderer: &'a mut Renderer,
    assets: &'a mut GameAssets,
) -> SplitViewportEnv<'a> {
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let camera_locked = state.debug_compare.is_sync_controlling_camera();
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let camera_locked = false;

    SplitViewportEnv {
        editor: &mut state.editor,
        ctx: ViewportEnv {
            hwnd: window.hwnd,
            drag: &window.messages.drag,
            renderer,
            assets,
            camera: &mut state.camera,
            options: &mut state.options,
            ui: &mut state.ui,
            camera_locked,
        },
    }
}

fn pointer_to_mouse_btn(button: PointerButton) -> MouseBtn {
    match button {
        PointerButton::Primary => MouseBtn::Left,
        PointerButton::Secondary => MouseBtn::Right,
        _ => MouseBtn::Middle,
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

fn handle_keybind_capture(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: u16,
    modifiers: [bool; 3],
) {
    let Some(target) = state.editor.ui_state.prefs.capturing_keybind else {
        return;
    };
    if vk == VK_ESCAPE.0 && !modifiers[0] && !modifiers[1] && !modifiers[2] {
        state.editor.ui_state.prefs.capturing_keybind = None;
        return;
    }
    state.editor.ui_state.prefs.capturing_keybind = None;
    let combo = KeyCombo::from_parts(vk, modifiers);
    super::frame::dispatch_editor_commands(
        state,
        window,
        renderer,
        assets,
        vec![EditorUiCommand::Settings(SettingsCmd::SetKeyBinding(
            target, combo,
        ))],
    );
}

fn format_eorzea_time(hour: f32) -> String {
    let total_minutes = ((hour.rem_euclid(24.0) * 60.0).round() as u32) % (24 * 60);
    format!("{:02}:{:02}", total_minutes / 60, total_minutes % 60)
}

fn handle_atmosphere_hotkey(
    state: &mut WindowState,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    repeat: bool,
    mods: KeyMods,
) -> bool {
    if state.editor.ui_state.has_open_modal() {
        return false;
    }
    let mod_arr = [mods.shift, mods.ctrl, mods.alt];
    let kb = &state.settings.keybinds;
    let before = state.options;

    if kb.matches(ShortcutAction::TimeEarlier, vk.0, mod_arr)
        || kb.matches(ShortcutAction::TimeLater, vk.0, mod_arr)
    {
        let step = if kb.matches(ShortcutAction::TimeEarlier, vk.0, mod_arr) {
            -1.0
        } else {
            1.0
        };
        state.options.atmosphere.eorzea_hour =
            (before.atmosphere.eorzea_hour + step).rem_euclid(24.0);
        super::frame::record_user_render_edit(
            state,
            renderer,
            assets,
            before,
            state.options,
            repeat,
        );
        if (state.options.atmosphere.eorzea_hour - before.atmosphere.eorzea_hour).abs() > 1e-4 {
            let lang = state.editor.ui_state.prefs.ui_lang;
            let time_str = format_eorzea_time(state.options.atmosphere.eorzea_hour);
            state.editor.show_toast(lang.tf(
                "actions.eorzea_time_changed",
                &[("time", time_str.as_str())],
            ));
        }
        return true;
    }

    if repeat {
        return false;
    }

    if kb.matches(ShortcutAction::ToggleAtmosphereLights, vk.0, mod_arr) {
        state.options.atmosphere.light_level = (state.options.atmosphere.light_level + 1) % 6;
        super::frame::record_user_render_edit(
            state,
            renderer,
            assets,
            before,
            state.options,
            false,
        );
        if state.options.atmosphere.light_level != before.atmosphere.light_level {
            let lang = state.editor.ui_state.prefs.ui_lang;
            let ui_bright = 5u8.saturating_sub(state.options.atmosphere.light_level.min(5));
            let level_str = ui_bright.to_string();
            state.editor.show_toast(lang.tf(
                "actions.light_level_changed",
                &[("level", level_str.as_str())],
            ));
        }
        return true;
    }

    if kb.matches(ShortcutAction::CycleTimePreset, vk.0, mod_arr) {
        const PRESETS: [f32; 4] = [12.0, 17.5, 0.0, 7.0];
        let idx = PRESETS
            .iter()
            .position(|&h| (h - before.atmosphere.eorzea_hour).abs() < 0.6)
            .map_or(0, |i| (i + 1) % PRESETS.len());
        state.options.atmosphere.eorzea_hour = PRESETS[idx];
        super::frame::record_user_render_edit(
            state,
            renderer,
            assets,
            before,
            state.options,
            false,
        );
        if (state.options.atmosphere.eorzea_hour - before.atmosphere.eorzea_hour).abs() > 1e-4 {
            let lang = state.editor.ui_state.prefs.ui_lang;
            let time_str = format_eorzea_time(state.options.atmosphere.eorzea_hour);
            state.editor.show_toast(lang.tf(
                "actions.eorzea_time_changed",
                &[("time", time_str.as_str())],
            ));
        }
        return true;
    }

    false
}

fn handle_key_event(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    (vk, down, repeat, [shift, ctrl, alt]): (u16, bool, bool, [bool; 3]),
) {
    state.ui.on_modifiers(shift, ctrl, alt);
    if state.editor.ui_state.prefs.capturing_keybind.is_some() {
        if down && !repeat && !is_modifier_vk(vk) {
            handle_keybind_capture(state, window, renderer, assets, vk, [shift, ctrl, alt]);
        }
        return;
    }
    let ui_wants_keyboard = state.ui.wants_keyboard();
    let dialog_open = state.editor.ui_state.has_open_modal();
    if down && !repeat && VIRTUAL_KEY(vk) == VK_ESCAPE && (!ui_wants_keyboard || dialog_open) {
        if state.editor.ui_state.dismiss_context_menus() || state.ui.close_open_popup() {
            return;
        }
        if dialog_open {
            if state.editor.ui_state.dismiss_top_modal() {
                state.ui.clear_focus();
            }
            return;
        }
    }
    if down && ctrl && !alt && ui_wants_keyboard {
        synthesize_text_clipboard(state, window.hwnd, vk);
    }
    if !ui_nav_key_blocked(vk, ui_wants_keyboard, dialog_open) {
        state.ui.on_key(vk, down, repeat);
    }
    if down {
        let mods = KeyMods { shift, ctrl, alt };
        hotkey(
            state,
            window,
            renderer,
            assets,
            VIRTUAL_KEY(vk),
            repeat,
            mods,
        );
    }
}

fn hotkey(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    repeat: bool,
    mods: KeyMods,
) {
    if state.ui.wants_keyboard() {
        return;
    }
    let dialog_open = state.editor.ui_state.has_open_modal();
    if dialog_owns_key(vk.0, dialog_open) {
        if !repeat {
            let mod_arr = [mods.shift, mods.ctrl, mods.alt];
            let kb = &state.settings.keybinds;
            if kb.matches(ShortcutAction::ShowControls, vk.0, mod_arr) {
                let modals = &mut state.editor.ui_state.modals;
                modals.controls_sheet_open = !modals.controls_sheet_open;
            } else if kb.matches(ShortcutAction::OpenSettings, vk.0, mod_arr) {
                let modals = &mut state.editor.ui_state.modals;
                if modals.options_modal_open && !modals.controls_sheet_open {
                    modals.options_modal_open = false;
                    state.editor.ui_state.prefs.capturing_keybind = None;
                }
            } else if kb.matches(ShortcutAction::ToggleFullscreen, vk.0, mod_arr) {
                super::request_user_window_command(
                    state,
                    window,
                    WindowCommand::ToggleBorderlessFullscreen,
                );
            }
        }
        return;
    }
    if handle_atmosphere_hotkey(state, renderer, assets, vk, repeat, mods) {
        return;
    }
    if repeat {
        return;
    }
    let mod_arr = [mods.shift, mods.ctrl, mods.alt];
    if state
        .settings
        .keybinds
        .matches(ShortcutAction::ToggleUiMode, vk.0, mod_arr)
    {
        let next = match state.editor.viewport.arbitrator.mode() {
            WorkspaceMode::Edit => WorkspaceMode::View,
            WorkspaceMode::View => WorkspaceMode::Edit,
        };
        let mut env = make_viewport_env(state, window, renderer, assets);
        env.editor.set_workspace_mode(next, &mut env.ctx);
        return;
    }
    if handle_global_function_key(state, window, vk, mods) {
        return;
    }
    let handled = if state.editor.viewport.arbitrator.mode() == WorkspaceMode::View {
        handle_view_mode_hotkey(state, window, renderer, assets, vk, mods)
    } else {
        handle_edit_mode_hotkey(state, window, renderer, assets, vk, mods)
    };
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if !handled && mods.alt && !mods.ctrl && (u16::from(b'1')..=u16::from(b'9')).contains(&vk.0) {
        state.options.scene.debug_mode = u32::from((vk.0 as u8) - b'0');
    }
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let _ = handled;
}

fn handle_global_function_key(
    state: &mut WindowState,
    window: &NativeWindow,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) -> bool {
    let mod_arr = [mods.shift, mods.ctrl, mods.alt];
    let kb = &state.settings.keybinds;

    if kb.matches(ShortcutAction::ShowControls, vk.0, mod_arr) {
        let modals = &mut state.editor.ui_state.modals;
        modals.controls_sheet_open = !modals.controls_sheet_open;
        return true;
    }
    if kb.matches(ShortcutAction::ToggleFullscreen, vk.0, mod_arr) {
        super::request_user_window_command(
            state,
            window,
            WindowCommand::ToggleBorderlessFullscreen,
        );
        return true;
    }
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    if vk == VK_F12 && mods.ctrl {
        state.pair_capture_requested = true;
        return true;
    }
    if kb.matches(ShortcutAction::CaptureScreenshot, vk.0, mod_arr) {
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        if state.debug_compare.f12_captures_pair() {
            state.pair_capture_requested = true;
        } else {
            state.screenshot_requested = true;
        }
        #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
        {
            state.screenshot_requested = true;
        }
        return true;
    }
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    match vk {
        VK_F9 => {
            state.debug_compare.toggle_overlay();
            true
        }
        VK_F10 => {
            state.debug_compare.toggle_sync();
            true
        }
        _ => false,
    }
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    false
}

fn handle_view_mode_hotkey(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) -> bool {
    if vk == VK_ESCAPE {
        if state.editor.ui_state.dismiss_top_modal() || state.editor.cancel_pending_preset() {
            return true;
        }
        let mut env = make_viewport_env(state, window, renderer, assets);
        env.editor.handle_arbitration_event(
            ArbitrationEvent::Escape {
                ui_wants_keyboard: false,
                has_selection: false,
            },
            None,
            None,
            &mut env.ctx,
        );
        return true;
    }

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    {
        let before = state.options;
        let handled = !mods.ctrl && !mods.alt && apply_dev_view_letter_hotkey(state, vk.0 as u8);
        if handled {
            super::frame::record_user_render_edit(
                state,
                renderer,
                assets,
                before,
                state.options,
                false,
            );
        }
        handled
    }
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    {
        let _ = (renderer, assets, mods);
        false
    }
}

fn handle_edit_mode_hotkey(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) -> bool {
    if vk == VK_ESCAPE {
        if state.editor.ui_state.dismiss_context_menus() {
            return true;
        }
        if state.editor.ui_state.has_open_modal() {
            state.editor.ui_state.dismiss_top_modal();
            return true;
        }
        if state.editor.cancel_pending_preset() {
            return true;
        }
        let active_viewport_op = matches!(
            state.editor.viewport.arbitrator.state(),
            InteractionState::PlacementGhost(_)
                | InteractionState::GizmoDrag { .. }
                | InteractionState::MarqueeSelect { .. }
                | InteractionState::CameraFreeLook { .. }
                | InteractionState::CameraPan { .. }
                | InteractionState::CameraOrbit { .. }
        );
        if !active_viewport_op && state.editor.ui_state.dismiss_floating_overlay() {
            return true;
        }
        let has_sel = !state.editor.session.selection.is_empty();
        let mut env = make_viewport_env(state, window, renderer, assets);
        env.editor.handle_arbitration_event(
            ArbitrationEvent::Escape {
                ui_wants_keyboard: false,
                has_selection: has_sel,
            },
            None,
            None,
            &mut env.ctx,
        );
        return true;
    }

    let mod_arr = [mods.shift, mods.ctrl, mods.alt];
    if handle_edit_global_binding(state, window, renderer, assets, vk.0, mod_arr) {
        return true;
    }

    if handle_edit_tool_binding(state, window, renderer, assets, vk.0, mods) {
        return true;
    }

    // Secondary Redo fallback (`Ctrl+Y` or `Ctrl+Shift+Z`) after explicit user bindings.
    let secondary_redo = state
        .settings
        .keybinds
        .combo(ShortcutAction::Redo)
        .is_some()
        && ((vk.0 == u16::from(b'Y') && mod_arr == [false, true, false])
            || (vk.0 == u16::from(b'Z') && mod_arr == [true, true, false]));
    if secondary_redo {
        super::frame::dispatch_editor_commands(
            state,
            window,
            renderer,
            assets,
            vec![EditorUiCommand::Workspace(WorkspaceCmd::Redo)],
        );
        return true;
    }

    if !state
        .editor
        .viewport
        .arbitrator
        .allows_edit_tool_hotkeys(false, mods)
    {
        return false;
    }

    if vk == VK_BACK && !mods.ctrl && !mods.alt {
        super::frame::dispatch_editor_commands(
            state,
            window,
            renderer,
            assets,
            vec![EditorUiCommand::Selection(SelectionCmd::DeleteSelected)],
        );
        return true;
    }
    if state
        .settings
        .keybinds
        .matches_ignoring_shift(ShortcutAction::RotateCw, vk.0, mod_arr)
    {
        apply_edit_tool_action(
            state,
            window,
            renderer,
            assets,
            ShortcutAction::RotateCw,
            mods.shift,
        );
        return true;
    }
    false
}

fn handle_edit_global_binding(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: u16,
    mods: [bool; 3],
) -> bool {
    const GLOBAL_ACTIONS: [ShortcutAction; 19] = [
        ShortcutAction::TogglePresetsDrawer,
        ShortcutAction::ToggleCatalogDrawer,
        ShortcutAction::ToggleOutlinerDrawer,
        ShortcutAction::ToggleFixturesDrawer,
        ShortcutAction::ToggleRenderDrawer,
        ShortcutAction::NewPreset,
        ShortcutAction::OpenPresets,
        ShortcutAction::SavePreset,
        ShortcutAction::SavePresetAs,
        ShortcutAction::Undo,
        ShortcutAction::Redo,
        ShortcutAction::CopySelection,
        ShortcutAction::PasteSelection,
        ShortcutAction::SelectAll,
        ShortcutAction::OpenSettings,
        ShortcutAction::FocusCatalogSearch,
        ShortcutAction::DuplicateSelection,
        ShortcutAction::GroupSelection,
        ShortcutAction::UngroupSelection,
    ];
    let Some(action) = GLOBAL_ACTIONS
        .into_iter()
        .find(|&action| state.settings.keybinds.matches(action, vk, mods))
    else {
        return false;
    };

    apply_edit_global_action(state, window, renderer, assets, action)
}

fn apply_edit_global_action(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    action: ShortcutAction,
) -> bool {
    let mut dispatch = |state: &mut WindowState, cmd: EditorUiCommand| {
        super::frame::dispatch_editor_commands(state, window, renderer, assets, vec![cmd]);
    };
    match action {
        ShortcutAction::TogglePresetsDrawer => {
            state.editor.ui_state.toggle_tab(LeftDrawerTab::Presets);
        }
        ShortcutAction::OpenPresets => {
            state.editor.ui_state.select_tab(LeftDrawerTab::Presets);
        }
        ShortcutAction::ToggleCatalogDrawer => {
            state.editor.ui_state.toggle_tab(LeftDrawerTab::Catalog);
        }
        ShortcutAction::ToggleOutlinerDrawer => {
            state.editor.ui_state.toggle_tab(LeftDrawerTab::Outliner);
        }
        ShortcutAction::ToggleFixturesDrawer => {
            state.editor.ui_state.toggle_tab(LeftDrawerTab::Fixtures);
        }
        ShortcutAction::ToggleRenderDrawer => {
            state.editor.ui_state.toggle_tab(LeftDrawerTab::RenderCam);
        }
        ShortcutAction::Undo => dispatch(state, EditorUiCommand::Workspace(WorkspaceCmd::Undo)),
        ShortcutAction::Redo => dispatch(state, EditorUiCommand::Workspace(WorkspaceCmd::Redo)),
        ShortcutAction::SavePresetAs => {
            let name = state.editor.session.document.meta.name.clone();
            state.editor.ui_state.open_save_as_modal(&name);
        }
        ShortcutAction::SavePreset => state.editor.save_active_preset(),
        ShortcutAction::NewPreset => {
            if state.editor.session.is_dirty() {
                state
                    .editor
                    .ui_state
                    .prompt_unsaved(PendingUnsavedAction::NewPreset);
            } else {
                let shell = &state.editor.session.document.shell;
                state
                    .editor
                    .ui_state
                    .open_new_preset_modal(shell.size, shell.district);
            }
        }
        ShortcutAction::OpenSettings => {
            if state.editor.ui_state.modals.options_modal_open {
                state.editor.ui_state.modals.options_modal_open = false;
                state.editor.ui_state.prefs.capturing_keybind = None;
            } else {
                state.editor.ui_state.modals.options_tab = OptionsTab::Display;
                state.editor.ui_state.modals.options_modal_open = true;
            }
        }
        ShortcutAction::FocusCatalogSearch => state.editor.ui_state.focus_catalog_search(),
        ShortcutAction::DuplicateSelection => {
            dispatch(
                state,
                EditorUiCommand::Selection(SelectionCmd::DuplicateSelected),
            );
        }
        ShortcutAction::CopySelection => state.editor.copy_selected_to_clipboard(window.hwnd),
        ShortcutAction::PasteSelection => {
            state
                .editor
                .paste_from_clipboard(window.hwnd, renderer, assets, &mut state.options);
        }
        ShortcutAction::GroupSelection => {
            let index_str = state
                .editor
                .session
                .document
                .next_group_id
                .max(1)
                .to_string();
            let name = state
                .editor
                .ui_state
                .prefs
                .ui_lang
                .tf("inspector.default_group_name", &[("index", &index_str)]);
            dispatch(
                state,
                EditorUiCommand::Selection(SelectionCmd::GroupSelected { name }),
            );
        }
        ShortcutAction::UngroupSelection => {
            dispatch(
                state,
                EditorUiCommand::Selection(SelectionCmd::UngroupSelected),
            );
        }
        ShortcutAction::SelectAll => {
            let scope = state.editor.session.active_scope();
            let ids: Vec<_> = state
                .editor
                .session
                .document
                .scope_objects(scope)
                .iter()
                .filter(|o| !o.hidden)
                .map(|o| o.id)
                .collect();
            dispatch(state, select_all_command(ids));
        }
        _ => return false,
    }
    true
}

fn handle_edit_tool_binding(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: u16,
    mods: KeyMods,
) -> bool {
    const TOOL_ACTIONS: [ShortcutAction; 10] = [
        ShortcutAction::DeleteSelection,
        ShortcutAction::ToolToggleGizmo,
        ShortcutAction::ToolMove,
        ShortcutAction::ToolRotate,
        ShortcutAction::ToggleCoordSpace,
        ShortcutAction::ToggleGridSnap,
        ShortcutAction::ToggleAngleSnap,
        ShortcutAction::ToggleFreeFloat,
        ShortcutAction::RotateCw,
        ShortcutAction::FocusSelection,
    ];
    let mod_arr = [mods.shift, mods.ctrl, mods.alt];
    let Some(action) = TOOL_ACTIONS
        .into_iter()
        .find(|&action| state.settings.keybinds.matches(action, vk, mod_arr))
    else {
        return false;
    };

    let allowed = if mods.ctrl || mods.alt {
        !matches!(
            state.editor.viewport.arbitrator.state(),
            InteractionState::CameraFreeLook { .. }
                | InteractionState::CameraPan { .. }
                | InteractionState::CameraOrbit { .. }
        )
    } else {
        state
            .editor
            .viewport
            .arbitrator
            .allows_edit_tool_hotkeys(false, mods)
    };
    if !allowed {
        return false;
    }

    apply_edit_tool_action(state, window, renderer, assets, action, mods.shift);
    true
}

fn apply_edit_tool_action(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    action: ShortcutAction,
    shift: bool,
) {
    match action {
        ShortcutAction::DeleteSelection => {
            super::frame::dispatch_editor_commands(
                state,
                window,
                renderer,
                assets,
                vec![EditorUiCommand::Selection(SelectionCmd::DeleteSelected)],
            );
        }
        ShortcutAction::ToolToggleGizmo => {
            let next = if state.editor.viewport.arbitrator.tool() == EditTool::Select {
                EditTool::Move
            } else {
                EditTool::Select
            };
            let _ = state
                .editor
                .viewport
                .arbitrator
                .handle(ArbitrationEvent::SetTool(next));
        }
        ShortcutAction::ToolMove => {
            let _ = state
                .editor
                .viewport
                .arbitrator
                .handle(ArbitrationEvent::SetTool(EditTool::Move));
        }
        ShortcutAction::ToolRotate => {
            let next = if state.editor.viewport.arbitrator.tool() == EditTool::Rotate {
                EditTool::Move
            } else {
                EditTool::Rotate
            };
            let _ = state
                .editor
                .viewport
                .arbitrator
                .handle(ArbitrationEvent::SetTool(next));
        }
        ShortcutAction::ToggleCoordSpace => {
            state.editor.view_flags.coord_space = match state.editor.view_flags.coord_space {
                CoordSpace::World => CoordSpace::Local,
                CoordSpace::Local => CoordSpace::World,
            };
        }
        ShortcutAction::ToggleGridSnap => {
            state
                .editor
                .view_flags
                .snap_memory
                .toggle_grid(&mut state.editor.session.snap);
        }
        ShortcutAction::ToggleAngleSnap => {
            state
                .editor
                .view_flags
                .snap_memory
                .toggle_angle(&mut state.editor.session.snap);
        }
        ShortcutAction::ToggleFreeFloat => {
            state.editor.session.snap.free_float = !state.editor.session.snap.free_float;
            if matches!(
                state.editor.viewport.arbitrator.state(),
                InteractionState::PlacementGhost(_)
            ) {
                let mut env = make_viewport_env(state, window, renderer, assets);
                env.editor.handle_arbitration_event(
                    ArbitrationEvent::ToggleGhostSnap,
                    None,
                    None,
                    &mut env.ctx,
                );
            } else {
                let lang = state.editor.ui_state.prefs.ui_lang;
                let msg = if state.editor.session.snap.free_float {
                    lang.t("actions.free_float_enabled")
                } else {
                    lang.t("actions.surface_snap_enabled")
                };
                state.editor.show_toast(msg);
            }
        }
        ShortcutAction::RotateCw => {
            if matches!(
                state.editor.viewport.arbitrator.state(),
                InteractionState::PlacementGhost(_)
            ) {
                let delta_rad =
                    rotate_shortcut_delta_rad(state.editor.session.snap.angle_step_deg, shift);
                let mut env = make_viewport_env(state, window, renderer, assets);
                env.editor.handle_arbitration_event(
                    ArbitrationEvent::RotateGhost { delta_rad },
                    None,
                    None,
                    &mut env.ctx,
                );
            } else {
                super::frame::dispatch_editor_commands(
                    state,
                    window,
                    renderer,
                    assets,
                    vec![rotate_shortcut_command(
                        state.editor.session.snap.angle_step_deg,
                        shift,
                    )],
                );
            }
        }
        ShortcutAction::FocusSelection => {
            let ids = state.editor.session.selection.ordered_ids().to_vec();
            state
                .editor
                .frame_objects(&ids, renderer, &mut state.camera);
        }
        _ => {}
    }
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
fn apply_dev_view_letter_hotkey(state: &mut WindowState, key: u8) -> bool {
    match key {
        b'F' => state.options.scene.show_furniture = !state.options.scene.show_furniture,
        b'P' => state.options.scene.enable_point_lights = !state.options.scene.enable_point_lights,
        b'G' => state.options.postfx.enable_gtao = !state.options.postfx.enable_gtao,
        b'H' => state.options.shadow.enabled = !state.options.shadow.enabled,
        b'J' => state.options.scene.enable_vfx = !state.options.scene.enable_vfx,
        b'K' => state.options.scene.enable_lightshafts = !state.options.scene.enable_lightshafts,
        b'U' => {
            state.options.postfx.enable_auto_exposure = !state.options.postfx.enable_auto_exposure
        }
        b'B' => state.options.postfx.enable_bloom = !state.options.postfx.enable_bloom,
        b'X' => state.options.postfx.enable_fxaa = !state.options.postfx.enable_fxaa,
        b'V' => state.options.postfx.enable_taa = !state.options.postfx.enable_taa,
        b'O' => state.options.shadow.omni_enabled = !state.options.shadow.omni_enabled,
        _ => return false,
    }
    true
}
