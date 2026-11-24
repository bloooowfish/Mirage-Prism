use super::WindowState;
use super::arbitration::WorkspaceMode;
use crate::renderer::Renderer;

pub(super) fn format_title(state: &WindowState, renderer: &Renderer, fps: f64, ms: f64) -> String {
    let preset_name = &state.editor.session.document.meta.name;
    let dirty_mark = if state.editor.session.is_dirty() {
        "*"
    } else {
        ""
    };
    let workspace_tag = match state.editor.arbitrator.mode() {
        WorkspaceMode::Edit => "EDIT",
        WorkspaceMode::View => "VIEW",
    };
    let mode_name = debug_mode_name(state.options.debug_mode);
    let et_total_min = (state.options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
    let et_h = (et_total_min / 60) % 24;
    let et_m = et_total_min % 60;
    let ui_light = 5u8.saturating_sub(state.options.light_level.min(5));
    let cap_tag = if !state.window_active && state.limit_inactive_fps {
        " [BG 15 FPS]".to_string()
    } else if state.options.max_fps > 0 {
        format!(" [{} FPS]", state.options.max_fps)
    } else {
        " [UNL]".to_string()
    };
    let sprint_tag = if state.sprint.active { " [SPRINT]" } else { "" };
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let compare_tag = format!(
        "{}{}{}",
        if state.debug_compare.is_sync_controlling_camera() {
            " [SYNC]"
        } else if state.debug_compare.is_sync_enabled() {
            " [SYNC-WAIT]"
        } else {
            ""
        },
        if state.debug_compare.is_write_control_enabled() {
            " [WRITE]"
        } else {
            ""
        },
        if state.debug_compare.is_overlay_active() {
            " [REF]"
        } else {
            ""
        }
    );
    #[cfg(not(any(debug_assertions, feature = "debug-compare")))]
    let compare_tag = "";
    let budget = state
        .editor
        .session
        .budget_status(state.editor.session.active_scope());

    format!(
        "Mirage Prism — {preset_name}{dirty_mark} [{workspace_tag}] | {fps:.1} FPS ({ms:.2} ms) | {}/{} items | draws={} | UI_L={ui_light} | ET={et_h:02}:{et_m:02} | {mode_name} | cam=({:.1},{:.1},{:.1}){cap_tag}{sprint_tag}{compare_tag}",
        budget.used,
        budget.limit,
        renderer.last_draw_calls(),
        state.camera.pos.x,
        state.camera.pos.y,
        state.camera.pos.z,
    )
}

fn debug_mode_name(mode: u32) -> &'static str {
    match mode {
        1 => "1:Lit",
        2 => "2:Albedo",
        3 => "3:Normal",
        4 => "4:Spec/Rough",
        5 => "5:LightDiff",
        6 => "6:Depth",
        7 => "7:Wire",
        8 => "8:GTAO",
        9 => "9:Shadow",
        _ => "Lit",
    }
}
