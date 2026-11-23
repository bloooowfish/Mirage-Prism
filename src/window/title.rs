use super::WindowState;
use crate::renderer::Renderer;
pub(super) fn format_title(state: &WindowState, renderer: &Renderer, fps: f64, ms: f64) -> String {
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
    format!(
        "Mirage Prism | {fps:.1} FPS ({ms:.2} ms) | draws={} | UI_L={ui_light} (pkt {}) | ET={et_h:02}:{et_m:02} | W={} | {mode_name} | F={} P={} OSH={} VFX={} LS={} AO={} SH={} BL={} TAA={} FX={} | cam=({:.1},{:.1},{:.1}){cap_tag}{sprint_tag}{compare_tag}",
        renderer.last_draw_calls(),
        state.options.light_level,
        state.options.weather_id,
        if state.options.show_furniture {
            "on"
        } else {
            "off"
        },
        if state.options.enable_point_lights {
            "on"
        } else {
            "off"
        },
        if state.options.enable_omni_shadows {
            "on"
        } else {
            "off"
        },
        if state.options.enable_vfx {
            "on"
        } else {
            "off"
        },
        if state.options.enable_lightshafts {
            "on"
        } else {
            "off"
        },
        if state.options.enable_gtao {
            "on"
        } else {
            "off"
        },
        if state.options.enable_shadows {
            "on"
        } else {
            "off"
        },
        if state.options.enable_bloom {
            "on"
        } else {
            "off"
        },
        if state.options.enable_taa {
            "on"
        } else {
            "off"
        },
        if state.options.enable_fxaa {
            "on"
        } else {
            "off"
        },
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
