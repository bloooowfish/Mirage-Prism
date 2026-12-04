use super::WindowState;
use super::arbitration::WorkspaceMode;
use crate::i18n::UiLanguage;
use crate::renderer::Renderer;

pub(crate) fn format_clean_title(
    preset_name: &str,
    is_dirty: bool,
    workspace_mode: WorkspaceMode,
    lang: UiLanguage,
) -> String {
    let dirty_mark = if is_dirty { "*" } else { "" };
    let hud_tag = match workspace_mode {
        WorkspaceMode::Edit => String::new(),
        WorkspaceMode::View => format!(" [{}]", lang.t("title.hud_hidden")),
    };
    format!("Mirage Prism — {preset_name}{dirty_mark}{hud_tag}")
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
pub(crate) struct TitleTelemetry {
    pub fps: f64,
    pub ms: f64,
    pub items_used: usize,
    pub items_limit: usize,
    pub draws: usize,
    pub light_level: u8,
    pub eorzea_hour: f32,
    pub debug_mode: u32,
    pub camera_pos: [f32; 3],
    pub window_active: bool,
    pub limit_inactive_fps: bool,
    pub idle_fps_active: bool,
    pub max_fps: u32,
    pub sprint_active: bool,
    pub compare_sync_controlling: bool,
    pub compare_sync_enabled: bool,
    pub compare_write_control: bool,
    pub compare_overlay_active: bool,
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
pub(crate) fn format_debug_title(
    preset_name: &str,
    is_dirty: bool,
    workspace_mode: WorkspaceMode,
    t: &TitleTelemetry,
) -> String {
    // Developer telemetry title stays in English.
    let clean = format_clean_title(preset_name, is_dirty, workspace_mode, UiLanguage::En);
    let mode_name = debug_mode_name(t.debug_mode);
    let et_total_min = (t.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32;
    let et_h = (et_total_min / 60) % 24;
    let et_m = et_total_min % 60;
    let ui_light = 5u8.saturating_sub(t.light_level.min(5));
    let cap_tag = if !t.window_active && t.limit_inactive_fps {
        " [BG 15 FPS]".to_string()
    } else if t.idle_fps_active {
        " [IDLE 15 FPS]".to_string()
    } else if t.max_fps > 0 {
        format!(" [{} FPS]", t.max_fps)
    } else {
        " [UNL]".to_string()
    };
    let sprint_tag = if t.sprint_active { " [SPRINT]" } else { "" };
    let compare_tag = format!(
        "{}{}{}",
        if t.compare_sync_controlling {
            " [SYNC]"
        } else if t.compare_sync_enabled {
            " [SYNC-WAIT]"
        } else {
            ""
        },
        if t.compare_write_control {
            " [WRITE]"
        } else {
            ""
        },
        if t.compare_overlay_active {
            " [REF]"
        } else {
            ""
        }
    );

    format!(
        "{clean} | {:.1} FPS ({:.2} ms) | {}/{} items | draws={} | UI_L={ui_light} | ET={et_h:02}:{et_m:02} | {mode_name} | cam=({:.1},{:.1},{:.1}){cap_tag}{sprint_tag}{compare_tag}",
        t.fps,
        t.ms,
        t.items_used,
        t.items_limit,
        t.draws,
        t.camera_pos[0],
        t.camera_pos[1],
        t.camera_pos[2],
    )
}

#[cfg(not(any(debug_assertions, feature = "debug-compare")))]
pub(super) fn format_title(
    state: &WindowState,
    _renderer: &Renderer,
    _fps: f64,
    _ms: f64,
) -> String {
    format_clean_title(
        &state.editor.session.document.meta.name,
        state.editor.session.is_dirty(),
        state.editor.viewport.arbitrator.mode(),
        state.editor.ui_state.prefs.ui_lang,
    )
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
pub(super) fn format_title(state: &WindowState, renderer: &Renderer, fps: f64, ms: f64) -> String {
    let budget = state
        .editor
        .session
        .budget_status(state.editor.session.active_scope());
    let telemetry = TitleTelemetry {
        fps,
        ms,
        items_used: budget.used,
        items_limit: budget.limit,
        draws: renderer.last_draw_calls(),
        light_level: state.options.atmosphere.light_level,
        eorzea_hour: state.options.atmosphere.eorzea_hour,
        debug_mode: state.options.scene.debug_mode,
        camera_pos: [state.camera.pos.x, state.camera.pos.y, state.camera.pos.z],
        window_active: state.window_active,
        limit_inactive_fps: state.limit_inactive_fps,
        idle_fps_active: state.idle_fps_active,
        max_fps: state.options.scene.max_fps,
        sprint_active: state.sprint.active,
        compare_sync_controlling: state.debug_compare.is_sync_controlling_camera(),
        compare_sync_enabled: state.debug_compare.is_sync_enabled(),
        compare_write_control: state.debug_compare.is_write_control_enabled(),
        compare_overlay_active: state.debug_compare.is_overlay_active(),
    };
    format_debug_title(
        &state.editor.session.document.meta.name,
        state.editor.session.is_dirty(),
        state.editor.viewport.arbitrator.mode(),
        &telemetry,
    )
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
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
