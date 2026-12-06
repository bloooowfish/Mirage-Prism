use crate::i18n::UiLanguage;

#[test]
fn format_save_toast_flags_over_limit_across_languages() {
    use crate::editor::BudgetStatus;
    use crate::window::format_save_toast;

    let ok_budget = BudgetStatus {
        used: 300,
        limit: 300,
        near_limit: true,
        over_limit: false,
    };
    let over_int = BudgetStatus {
        used: 305,
        limit: 300,
        near_limit: true,
        over_limit: true,
    };
    let over_ext = BudgetStatus {
        used: 45,
        limit: 40,
        near_limit: true,
        over_limit: true,
    };

    let (msg_ok, warn_ok) = format_save_toast(UiLanguage::Ko, false, "내 집", ok_budget, ok_budget);
    assert!(!warn_ok);
    assert!(msg_ok.contains("저장 완료: 내 집"));

    for (lang, expect_lbl) in [
        (UiLanguage::Ko, "가구 수 제한 초과"),
        (UiLanguage::En, "Slot limit exceeded"),
        (UiLanguage::Ja, "設置上限超過"),
    ] {
        let (msg, warn) = format_save_toast(lang, true, "Test", over_int, ok_budget);
        assert!(warn);
        assert!(msg.contains(expect_lbl));
        assert!(msg.contains("305 / 300"));
    }

    let (msg_both, warn_both) =
        format_save_toast(UiLanguage::Ko, false, "Both", over_int, over_ext);
    assert!(warn_both);
    assert!(msg_both.contains("실내 305 / 300"));
    assert!(msg_both.contains("실외 45 / 40"));
}

#[test]
fn format_title_clean_release_omits_telemetry_and_preserves_dirty_and_hud_tags() {
    use crate::window::arbitration::WorkspaceMode;
    use crate::window::format_clean_title;

    assert_eq!(
        format_clean_title("My House", false, WorkspaceMode::Edit, UiLanguage::En),
        "Mirage Prism — My House"
    );
    assert_eq!(
        format_clean_title("My House", true, WorkspaceMode::Edit, UiLanguage::En),
        "Mirage Prism — My House*"
    );
    assert_eq!(
        format_clean_title("My House", false, WorkspaceMode::View, UiLanguage::En),
        "Mirage Prism — My House [HUD hidden]"
    );

    let dirty_view = format_clean_title("My House", true, WorkspaceMode::View, UiLanguage::En);
    assert_eq!(dirty_view, "Mirage Prism — My House* [HUD hidden]");
    assert_eq!(
        format_clean_title("My House", false, WorkspaceMode::View, UiLanguage::Ko),
        "Mirage Prism — My House [HUD 숨김]"
    );
    for forbidden in [
        "FPS",
        "ms)",
        "items",
        "draws=",
        "UI_L=",
        "ET=",
        "cam=(",
        "[BG 15 FPS]",
        "[UNL]",
        "[SPRINT]",
        "[SYNC]",
        "[WRITE]",
        "[REF]",
    ] {
        assert!(
            !dirty_view.contains(forbidden),
            "clean title should not contain {forbidden}: {dirty_view}"
        );
    }
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn format_title_debug_includes_telemetry_and_compare_tags() {
    use crate::window::arbitration::WorkspaceMode;
    use crate::window::{TitleTelemetry, format_debug_title};

    let full = format_debug_title(
        "Test House",
        true,
        WorkspaceMode::View,
        &TitleTelemetry {
            fps: 144.0,
            ms: 6.94,
            items_used: 12,
            items_limit: 300,
            draws: 87,
            light_level: 2,
            eorzea_hour: 17.5,
            debug_mode: 2,
            camera_pos: [1.5, 2.0, -3.5],
            window_active: true,
            limit_inactive_fps: true,
            idle_fps_active: false,
            max_fps: 144,
            sprint_active: true,
            compare_sync_controlling: true,
            compare_sync_enabled: true,
            compare_write_control: true,
            compare_overlay_active: true,
        },
    );
    assert_eq!(
        full,
        "Mirage Prism — Test House* [HUD hidden] | 144.0 FPS (6.94 ms) | 12/300 items | draws=87 | UI_L=3 | ET=17:30 | 2:Albedo | cam=(1.5,2.0,-3.5) [144 FPS] [SPRINT] [SYNC] [WRITE] [REF]"
    );

    let bg = format_debug_title(
        "Quiet",
        false,
        WorkspaceMode::Edit,
        &TitleTelemetry {
            fps: 15.0,
            ms: 66.67,
            items_used: 0,
            items_limit: 400,
            draws: 10,
            light_level: 0,
            eorzea_hour: 0.0,
            debug_mode: 1,
            camera_pos: [0.0, 1.0, 2.0],
            window_active: false,
            limit_inactive_fps: true,
            idle_fps_active: false,
            max_fps: 0,
            sprint_active: false,
            compare_sync_controlling: false,
            compare_sync_enabled: true,
            compare_write_control: false,
            compare_overlay_active: false,
        },
    );
    assert_eq!(
        bg,
        "Mirage Prism — Quiet | 15.0 FPS (66.67 ms) | 0/400 items | draws=10 | UI_L=5 | ET=00:00 | 1:Lit | cam=(0.0,1.0,2.0) [BG 15 FPS] [SYNC-WAIT]"
    );

    let unl = format_debug_title(
        "Unlimited",
        false,
        WorkspaceMode::Edit,
        &TitleTelemetry {
            fps: 240.0,
            ms: 4.17,
            items_used: 5,
            items_limit: 40,
            draws: 22,
            light_level: 5,
            eorzea_hour: 12.0,
            debug_mode: 0,
            camera_pos: [-1.0, 0.5, 4.0],
            window_active: true,
            limit_inactive_fps: true,
            idle_fps_active: false,
            max_fps: 0,
            sprint_active: false,
            compare_sync_controlling: false,
            compare_sync_enabled: false,
            compare_write_control: false,
            compare_overlay_active: false,
        },
    );
    assert!(unl.ends_with("| UI_L=0 | ET=12:00 | Lit | cam=(-1.0,0.5,4.0) [UNL]"));

    let idle = format_debug_title(
        "Idle",
        false,
        WorkspaceMode::Edit,
        &TitleTelemetry {
            fps: 15.0,
            ms: 66.67,
            items_used: 0,
            items_limit: 400,
            draws: 10,
            light_level: 0,
            eorzea_hour: 0.0,
            debug_mode: 1,
            camera_pos: [0.0, 1.0, 2.0],
            window_active: true,
            limit_inactive_fps: true,
            idle_fps_active: true,
            max_fps: 0,
            sprint_active: false,
            compare_sync_controlling: false,
            compare_sync_enabled: false,
            compare_write_control: false,
            compare_overlay_active: false,
        },
    );
    assert!(idle.ends_with("cam=(0.0,1.0,2.0) [IDLE 15 FPS]"));
}

#[test]
fn quick_no_assets_idle_fps_timeout_and_target_caps() {
    use std::time::{Duration, Instant};

    let base = Instant::now();
    assert!(!crate::window::is_idle_fps_active(
        true,
        base,
        base + Duration::from_secs(59)
    ));
    assert!(crate::window::is_idle_fps_active(
        true,
        base,
        base + Duration::from_secs(60)
    ));
    assert!(!crate::window::is_idle_fps_active(
        false,
        base,
        base + Duration::from_secs(120)
    ));

    assert_eq!(
        crate::window::effective_target_fps(0, true, true, (true, false)),
        (Some(15), true)
    );
    assert_eq!(
        crate::window::effective_target_fps(10, true, true, (true, false)),
        (Some(10), true)
    );
    assert_eq!(
        crate::window::effective_target_fps(144, true, true, (false, false)),
        (Some(144), false)
    );
    assert_eq!(
        crate::window::effective_target_fps(0, true, true, (false, false)),
        (None, false)
    );
    assert_eq!(
        crate::window::effective_target_fps(0, false, true, (false, false)),
        (Some(15), true)
    );
}

#[test]
fn quick_no_assets_ambient_fps_cap_needs_quiet_ambient_only_frames() {
    use std::time::{Duration, Instant};

    let base = Instant::now();
    let quiet = base + Duration::from_secs(2);
    assert!(crate::window::is_ambient_fps_active(
        true, base, quiet, true
    ));
    assert!(!crate::window::is_ambient_fps_active(
        true,
        base,
        base + Duration::from_millis(1999),
        true
    ));
    assert!(!crate::window::is_ambient_fps_active(
        true, base, quiet, false
    ));
    assert!(!crate::window::is_ambient_fps_active(
        false, base, quiet, true
    ));

    assert_eq!(
        crate::window::effective_target_fps(0, true, true, (false, true)),
        (Some(30), true)
    );
    assert_eq!(
        crate::window::effective_target_fps(144, true, true, (false, true)),
        (Some(30), true)
    );
    assert_eq!(
        crate::window::effective_target_fps(24, true, true, (false, true)),
        (Some(24), true)
    );
    // The long idle cap still wins.
    assert_eq!(
        crate::window::effective_target_fps(0, true, true, (true, true)),
        (Some(15), true)
    );
}

// Moved from editor_ui_vm.rs when pure UI tests extracted to `crates/mirage-ui`.
#[test]
fn fly_speed_wheel_steps_logarithmically() {
    use crate::renderer::camera::FLY_SPEED_STOPS;

    assert_eq!(crate::window::step_fly_speed(5.0, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(6.0, 1.0), 7.5);
    assert_eq!(crate::window::step_fly_speed(7.5, -1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(6.0, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 2.0), 7.5);
    assert_eq!(crate::window::step_fly_speed(5.0, -2.0), 3.2);
    assert_eq!(crate::window::step_fly_speed(5.5, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.5, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.3, 1.0), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.3, -1.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 0.25), 6.0);
    assert_eq!(crate::window::step_fly_speed(5.0, -0.25), 4.0);
    assert_eq!(crate::window::step_fly_speed(5.0, 0.0), 5.0);
    assert_eq!(crate::window::step_fly_speed(5.5, 0.0), 5.5);
    assert_eq!(crate::window::step_fly_speed(1.0, -1.0), 1.0);
    assert_eq!(crate::window::step_fly_speed(1.0, 1.0), 1.2);
    assert_eq!(crate::window::step_fly_speed(0.5, -1.0), 1.0);
    assert_eq!(crate::window::step_fly_speed(0.5, 1.0), 1.2);
    assert_eq!(crate::window::step_fly_speed(40.0, 1.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(29.0, 3.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(39.5, 1.0), 40.0);
    assert_eq!(crate::window::step_fly_speed(39.5, -1.0), 34.0);

    // Every consecutive pair in FLY_SPEED_STOPS round-trips cleanly.
    for pair in FLY_SPEED_STOPS.windows(2) {
        assert_eq!(crate::window::step_fly_speed(pair[0], 1.0), pair[1]);
        assert_eq!(crate::window::step_fly_speed(pair[1], -1.0), pair[0]);
    }
}

#[test]
fn keybind_vk_constants_match_win32_headers() {
    use crate::keybinds::vk;
    use windows::Win32::UI::Input::KeyboardAndMouse as win_vk;
    let pairs: &[(&str, u16, u16)] = &[
        ("VK_BACK", vk::VK_BACK, win_vk::VK_BACK.0),
        ("VK_TAB", vk::VK_TAB, win_vk::VK_TAB.0),
        ("VK_RETURN", vk::VK_RETURN, win_vk::VK_RETURN.0),
        ("VK_SHIFT", vk::VK_SHIFT, win_vk::VK_SHIFT.0),
        ("VK_CONTROL", vk::VK_CONTROL, win_vk::VK_CONTROL.0),
        ("VK_MENU", vk::VK_MENU, win_vk::VK_MENU.0),
        ("VK_ESCAPE", vk::VK_ESCAPE, win_vk::VK_ESCAPE.0),
        ("VK_SPACE", vk::VK_SPACE, win_vk::VK_SPACE.0),
        ("VK_PRIOR", vk::VK_PRIOR, win_vk::VK_PRIOR.0),
        ("VK_NEXT", vk::VK_NEXT, win_vk::VK_NEXT.0),
        ("VK_END", vk::VK_END, win_vk::VK_END.0),
        ("VK_HOME", vk::VK_HOME, win_vk::VK_HOME.0),
        ("VK_LEFT", vk::VK_LEFT, win_vk::VK_LEFT.0),
        ("VK_UP", vk::VK_UP, win_vk::VK_UP.0),
        ("VK_RIGHT", vk::VK_RIGHT, win_vk::VK_RIGHT.0),
        ("VK_DOWN", vk::VK_DOWN, win_vk::VK_DOWN.0),
        ("VK_INSERT", vk::VK_INSERT, win_vk::VK_INSERT.0),
        ("VK_DELETE", vk::VK_DELETE, win_vk::VK_DELETE.0),
        ("VK_LWIN", vk::VK_LWIN, win_vk::VK_LWIN.0),
        ("VK_RWIN", vk::VK_RWIN, win_vk::VK_RWIN.0),
        ("VK_NUMPAD0", vk::VK_NUMPAD0, win_vk::VK_NUMPAD0.0),
        ("VK_NUMPAD9", vk::VK_NUMPAD9, win_vk::VK_NUMPAD9.0),
        ("VK_MULTIPLY", vk::VK_MULTIPLY, win_vk::VK_MULTIPLY.0),
        ("VK_ADD", vk::VK_ADD, win_vk::VK_ADD.0),
        ("VK_SUBTRACT", vk::VK_SUBTRACT, win_vk::VK_SUBTRACT.0),
        ("VK_DIVIDE", vk::VK_DIVIDE, win_vk::VK_DIVIDE.0),
        ("VK_F1", vk::VK_F1, win_vk::VK_F1.0),
        ("VK_F4", vk::VK_F4, win_vk::VK_F4.0),
        ("VK_F11", vk::VK_F11, win_vk::VK_F11.0),
        ("VK_F12", vk::VK_F12, win_vk::VK_F12.0),
        ("VK_LSHIFT", vk::VK_LSHIFT, win_vk::VK_LSHIFT.0),
        ("VK_RSHIFT", vk::VK_RSHIFT, win_vk::VK_RSHIFT.0),
        ("VK_LCONTROL", vk::VK_LCONTROL, win_vk::VK_LCONTROL.0),
        ("VK_RCONTROL", vk::VK_RCONTROL, win_vk::VK_RCONTROL.0),
        ("VK_LMENU", vk::VK_LMENU, win_vk::VK_LMENU.0),
        ("VK_RMENU", vk::VK_RMENU, win_vk::VK_RMENU.0),
        ("VK_OEM_1", vk::VK_OEM_1, win_vk::VK_OEM_1.0),
        ("VK_OEM_PLUS", vk::VK_OEM_PLUS, win_vk::VK_OEM_PLUS.0),
        ("VK_OEM_COMMA", vk::VK_OEM_COMMA, win_vk::VK_OEM_COMMA.0),
        ("VK_OEM_MINUS", vk::VK_OEM_MINUS, win_vk::VK_OEM_MINUS.0),
        ("VK_OEM_PERIOD", vk::VK_OEM_PERIOD, win_vk::VK_OEM_PERIOD.0),
        ("VK_OEM_2", vk::VK_OEM_2, win_vk::VK_OEM_2.0),
        ("VK_OEM_3", vk::VK_OEM_3, win_vk::VK_OEM_3.0),
        ("VK_OEM_4", vk::VK_OEM_4, win_vk::VK_OEM_4.0),
        ("VK_OEM_5", vk::VK_OEM_5, win_vk::VK_OEM_5.0),
        ("VK_OEM_6", vk::VK_OEM_6, win_vk::VK_OEM_6.0),
        ("VK_OEM_7", vk::VK_OEM_7, win_vk::VK_OEM_7.0),
    ];
    for &(name, actual, expected) in pairs {
        assert_eq!(actual, expected, "{name} mismatch");
    }
}

#[test]
fn shortcut_command_helpers_build_expected_ui_commands() {
    use crate::editor::selection::SelectionMode;
    use crate::editor::transforms::RotationPivot;
    use crate::housing_scene::ids::ObjectId;
    use crate::ui::editor::{EditorUiCommand, SelectionCmd, TransformCmd};
    use crate::window::{rotate_shortcut_command, select_all_command};

    let id1 = ObjectId::new(1).expect("non-zero test ObjectId");
    let id2 = ObjectId::new(2).expect("non-zero test ObjectId");
    assert_eq!(
        select_all_command(vec![id1, id2]),
        EditorUiCommand::Selection(SelectionCmd::SelectObjects {
            ids: vec![id1, id2],
            mode: SelectionMode::Replace,
            drill_down: true,
        })
    );

    assert_eq!(
        rotate_shortcut_command(None, false),
        EditorUiCommand::Transform(TransformCmd::RotateSelected {
            delta_rad: 15.0_f32.to_radians(),
            pivot: RotationPivot::SelectionCenter,
        })
    );
    assert_eq!(
        rotate_shortcut_command(None, true),
        EditorUiCommand::Transform(TransformCmd::RotateSelected {
            delta_rad: -15.0_f32.to_radians(),
            pivot: RotationPivot::SelectionCenter,
        })
    );
    assert_eq!(
        rotate_shortcut_command(Some(45.0), false),
        EditorUiCommand::Transform(TransformCmd::RotateSelected {
            delta_rad: 45.0_f32.to_radians(),
            pivot: RotationPivot::SelectionCenter,
        })
    );
    assert_eq!(
        rotate_shortcut_command(Some(45.0), true),
        EditorUiCommand::Transform(TransformCmd::RotateSelected {
            delta_rad: -45.0_f32.to_radians(),
            pivot: RotationPivot::SelectionCenter,
        })
    );
}

#[test]
fn tab_and_space_reach_dialogs_but_stay_viewport_keys_otherwise() {
    use crate::editor::arbitration::{InputArbitrator, KeyMods, WorkspaceMode};
    use crate::window::{dialog_owns_key, ui_nav_key_blocked};
    const TAB: u16 = 0x09;
    const SPACE: u16 = 0x20;
    const DELETE: u16 = 0x2E;
    const KEY_A: u16 = 0x41;

    // No dialog, no text field: Tab toggles the HUD, Space flies up.
    assert!(ui_nav_key_blocked(TAB, false, false));
    assert!(ui_nav_key_blocked(SPACE, false, false));
    assert!(!dialog_owns_key(TAB, false));
    assert!(!dialog_owns_key(DELETE, false));

    // Dialog open: Tab/Space reach the UI, and all scene/editor hotkeys are owned by the dialog.
    for key in [TAB, SPACE, DELETE, KEY_A] {
        assert!(dialog_owns_key(key, true));
    }
    for key in [TAB, SPACE] {
        assert!(!ui_nav_key_blocked(key, false, true));
    }
    // A focused text field always gets them; other keys are unaffected when no dialog is open.
    assert!(!ui_nav_key_blocked(TAB, true, false));
    assert!(!ui_nav_key_blocked(KEY_A, false, false));
    assert!(!dialog_owns_key(KEY_A, false));

    // When a dialog is open (passed as ui_wants_keyboard || dialog_open), WASD/Space flight stays blocked.
    let arb = InputArbitrator::new(WorkspaceMode::Edit);
    assert!(!arb.allows_camera_wasd(true, KeyMods::default()));
}

#[test]
fn coalesce_input_events_merges_rotate_and_move_without_crossing_barriers() {
    use crate::window::{InputEvent, coalesce_input_events};
    use egui::PointerButton;

    let input = vec![
        InputEvent::Rotate(3, -2),
        InputEvent::Rotate(4, 5),
        InputEvent::Rotate(i32::MAX, 1),
        InputEvent::Move(10.0, 20.0),
        InputEvent::Move(30.0, 40.0),
        InputEvent::Button {
            x: 30.0,
            y: 40.0,
            button: PointerButton::Primary,
            down: true,
            modifiers: [false; 3],
        },
        InputEvent::Move(35.0, 45.0),
        InputEvent::Rotate(-1, 2),
        InputEvent::Rotate(2, -3),
        InputEvent::FocusLost,
        InputEvent::Rotate(5, 6),
    ];
    let out = coalesce_input_events(input);
    assert_eq!(
        out,
        vec![
            InputEvent::Rotate(i32::MAX, 4),
            InputEvent::Move(30.0, 40.0),
            InputEvent::Button {
                x: 30.0,
                y: 40.0,
                button: PointerButton::Primary,
                down: true,
                modifiers: [false; 3],
            },
            InputEvent::Move(35.0, 45.0),
            InputEvent::Rotate(1, -1),
            InputEvent::FocusLost,
            InputEvent::Rotate(5, 6),
        ]
    );
}
