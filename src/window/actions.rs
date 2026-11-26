use egui::{ImeEvent, PointerButton};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_ESCAPE, VK_F11, VK_F12, VK_SPACE, VK_TAB,
};
#[cfg(any(debug_assertions, feature = "debug-compare"))]
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F9, VK_F10};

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
use crate::renderer::Renderer;
use crate::ui::WindowCommand;
use crate::ui::editor::{LeftDrawerTab, PendingUnsavedAction};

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
            modifiers: [shift, ctrl, alt],
        } => {
            state.ui.on_modifiers(shift, ctrl, alt);
            let ui_wants_keyboard = state.ui.wants_keyboard();
            if down && ctrl && !alt && ui_wants_keyboard {
                synthesize_text_clipboard(state, window.hwnd, vk);
            }
            let block_ui_nav_key =
                !ui_wants_keyboard && matches!(VIRTUAL_KEY(vk), VK_SPACE | VK_TAB);
            if !block_ui_nav_key {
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
                let lang = state.editor.ui_state.ui_lang;
                let is_exterior =
                    state.editor.session.active_scope() == crate::scene::ids::ZoneScope::Exterior;
                let msg = if is_exterior {
                    let eff =
                        crate::renderer::camera::effective_camera_move_speed(speed_after, true);
                    match lang {
                        crate::i18n::UiLanguage::Ko => {
                            format!("이동 속도 {speed_after:.1} (실외 {eff:.1})")
                        }
                        crate::i18n::UiLanguage::En => {
                            format!("Move Speed {speed_after:.1} (Exterior {eff:.1})")
                        }
                        crate::i18n::UiLanguage::Ja => {
                            format!("移動速度 {speed_after:.1} (屋外 {eff:.1})")
                        }
                    }
                } else {
                    let lbl = lang.pick("이동 속도", "Move Speed", "移動速度");
                    format!("{lbl} {speed_after:.1}")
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
    if !repeat && vk == VK_TAB && !mods.ctrl && !mods.alt {
        let next = match state.editor.arbitrator.mode() {
            WorkspaceMode::Edit => WorkspaceMode::View,
            WorkspaceMode::View => WorkspaceMode::Edit,
        };
        let mut env = make_viewport_env(state, window, renderer, assets);
        env.editor.set_workspace_mode(next, &mut env.ctx);
        return;
    }
    if !mods.ctrl && !mods.alt && matches!(vk.0, 0xDB | 0xDD) {
        let before = state.options;
        let step = if vk.0 == 0xDB { -1.0 } else { 1.0 };
        state.options.eorzea_hour = (before.eorzea_hour + step).rem_euclid(24.0);
        super::frame::record_user_render_edit(
            state,
            renderer,
            assets,
            before,
            state.options,
            repeat,
        );
        return;
    }
    if repeat {
        return;
    }
    if handle_global_function_key(state, window, vk, mods) {
        return;
    }
    if mods.alt && !mods.ctrl && (u16::from(b'1')..=u16::from(b'9')).contains(&vk.0) {
        state.options.debug_mode = u32::from((vk.0 as u8) - b'0');
        return;
    }
    if state.editor.arbitrator.mode() == WorkspaceMode::View {
        handle_view_mode_hotkey(state, window, renderer, assets, vk, mods);
    } else {
        handle_edit_mode_hotkey(state, window, renderer, assets, vk, mods);
    }
}

fn handle_global_function_key(
    state: &mut WindowState,
    window: &NativeWindow,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) -> bool {
    match vk {
        VK_F11 => {
            super::request_user_window_command(
                state,
                window,
                WindowCommand::ToggleBorderlessFullscreen,
            );
            true
        }
        VK_F12 => {
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            if mods.ctrl || state.debug_compare.f12_captures_pair() {
                state.pair_capture_requested = true;
            } else {
                state.screenshot_requested = true;
            }
            #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
            {
                let _ = mods;
                state.screenshot_requested = true;
            }
            true
        }
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        VK_F9 => {
            state.debug_compare.toggle_overlay();
            true
        }
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        VK_F10 => {
            state.debug_compare.toggle_sync();
            true
        }
        _ => false,
    }
}

fn handle_view_mode_hotkey(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) {
    match vk {
        VK_ESCAPE => {
            if state.editor.cancel_pending_preset() {
                return;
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
        }
        _ if !mods.ctrl && !mods.alt => {
            let before = state.options;
            apply_view_letter_hotkey(state, vk.0 as u8);
            super::frame::record_user_render_edit(
                state,
                renderer,
                assets,
                before,
                state.options,
                false,
            );
        }
        _ => {}
    }
}

fn handle_edit_mode_hotkey(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    vk: VIRTUAL_KEY,
    mods: KeyMods,
) {
    if vk == VK_ESCAPE {
        if state.editor.ui_state.dismiss_context_menus() {
            return;
        }
        if state.editor.ui_state.has_open_modal() {
            state.editor.ui_state.dismiss_top_modal();
            return;
        }
        if state.editor.cancel_pending_preset() {
            return;
        }
        let active_viewport_op = matches!(
            state.editor.arbitrator.state(),
            InteractionState::PlacementGhost(_)
                | InteractionState::GizmoDrag { .. }
                | InteractionState::MarqueeSelect { .. }
                | InteractionState::CameraFreeLook { .. }
                | InteractionState::CameraPan { .. }
                | InteractionState::CameraOrbit { .. }
        );
        if !active_viewport_op && state.editor.ui_state.dismiss_floating_overlay() {
            return;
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
        return;
    }

    if mods.ctrl && !mods.alt {
        handle_edit_ctrl_shortcut(state, window, renderer, assets, vk.0 as u8, mods.shift);
        return;
    }

    if !state
        .editor
        .arbitrator
        .allows_edit_tool_hotkeys(false, mods)
    {
        return;
    }

    if vk == VK_DELETE || vk == VK_BACK {
        super::frame::dispatch_editor_commands(
            state,
            window,
            renderer,
            assets,
            vec![crate::ui::editor::EditorUiCommand::DeleteSelected],
        );
        return;
    }

    handle_edit_bare_letter(state, window, renderer, assets, vk.0 as u8, mods.shift);
}

fn handle_edit_ctrl_shortcut(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    key: u8,
    shift: bool,
) {
    match key {
        b'1' => state.editor.ui_state.toggle_tab(LeftDrawerTab::Presets),
        b'2' => state.editor.ui_state.toggle_tab(LeftDrawerTab::Catalog),
        b'3' => state.editor.ui_state.toggle_tab(LeftDrawerTab::Outliner),
        b'4' => state.editor.ui_state.toggle_tab(LeftDrawerTab::Fixtures),
        b'5' => state.editor.ui_state.toggle_tab(LeftDrawerTab::RenderCam),
        b'Z' | b'Y' => {
            let cmd = if key == b'Y' || shift {
                crate::ui::editor::EditorUiCommand::Redo
            } else {
                crate::ui::editor::EditorUiCommand::Undo
            };
            super::frame::dispatch_editor_commands(state, window, renderer, assets, vec![cmd]);
        }
        b'S' if shift => {
            let name = state.editor.session.document.meta.name.clone();
            state.editor.ui_state.open_save_as_modal(&name);
        }
        b'S' => state.editor.save_active_preset(),
        b'N' => {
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
        b'F' => state.editor.ui_state.focus_catalog_search(),
        b'D' => super::frame::dispatch_editor_commands(
            state,
            window,
            renderer,
            assets,
            vec![crate::ui::editor::EditorUiCommand::DuplicateSelected],
        ),
        b'C' => state.editor.copy_selected_to_clipboard(window.hwnd),
        b'V' => {
            state
                .editor
                .paste_from_clipboard(window.hwnd, renderer, assets, &mut state.options);
        }
        b'G' => {
            let cmd = if shift {
                crate::ui::editor::EditorUiCommand::UngroupSelected
            } else {
                let n = state.editor.session.document.next_group_id;
                crate::ui::editor::EditorUiCommand::GroupSelected {
                    name: format!("Group {n}"),
                }
            };
            super::frame::dispatch_editor_commands(state, window, renderer, assets, vec![cmd]);
        }
        b'A' => {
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
            state
                .editor
                .session
                .select(&ids, SelectionMode::Replace, true);
        }
        _ => {}
    }
}

fn handle_edit_bare_letter(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    key: u8,
    shift: bool,
) {
    match key {
        b'1' => {
            let next = if state.editor.arbitrator.tool() == EditTool::Select {
                EditTool::Move
            } else {
                EditTool::Select
            };
            let _ = state
                .editor
                .arbitrator
                .handle(ArbitrationEvent::SetTool(next));
        }
        b'2' => {
            let _ = state
                .editor
                .arbitrator
                .handle(ArbitrationEvent::SetTool(EditTool::Move));
        }
        b'3' => {
            let next = if state.editor.arbitrator.tool() == EditTool::Rotate {
                EditTool::Move
            } else {
                EditTool::Rotate
            };
            let _ = state
                .editor
                .arbitrator
                .handle(ArbitrationEvent::SetTool(next));
        }
        b'X' => {
            state.editor.coord_space = match state.editor.coord_space {
                CoordSpace::World => CoordSpace::Local,
                CoordSpace::Local => CoordSpace::World,
            };
        }
        b'G' => {
            state.editor.session.snap.grid_step = if state.editor.session.snap.grid_step.is_some() {
                None
            } else {
                Some(0.25)
            };
        }
        b'V' => {
            state.editor.session.snap.free_float = !state.editor.session.snap.free_float;
            if matches!(
                state.editor.arbitrator.state(),
                InteractionState::PlacementGhost(_)
            ) {
                let mut env = make_viewport_env(state, window, renderer, assets);
                env.editor.handle_arbitration_event(
                    ArbitrationEvent::ToggleGhostSnap,
                    None,
                    None,
                    &mut env.ctx,
                );
            }
        }
        b'R' => {
            let step = state
                .editor
                .session
                .snap
                .angle_step_deg
                .unwrap_or(15.0)
                .to_radians();
            let delta = if shift { -step } else { step };
            if matches!(
                state.editor.arbitrator.state(),
                InteractionState::PlacementGhost(_)
            ) {
                let mut env = make_viewport_env(state, window, renderer, assets);
                env.editor.handle_arbitration_event(
                    ArbitrationEvent::RotateGhost { delta_rad: delta },
                    None,
                    None,
                    &mut env.ctx,
                );
            } else {
                let now_ms = state.editor.now_ms();
                state
                    .editor
                    .edit_scene(renderer, assets, &mut state.options, |session| {
                        session.rotate_selected(delta, RotationPivot::SelectionCenter, now_ms)
                    });
            }
        }
        b'F' => {
            let ids = state.editor.session.selection.ordered_ids().to_vec();
            state
                .editor
                .frame_objects(&ids, renderer, &mut state.camera);
        }
        _ => {}
    }
}

fn apply_view_letter_hotkey(state: &mut WindowState, key: u8) {
    match key {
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
