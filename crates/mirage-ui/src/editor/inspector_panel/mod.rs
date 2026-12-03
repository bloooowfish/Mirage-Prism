mod aquarium;
mod material_slot;
mod multi;
mod npc_permit;
mod sgb_switch;
mod single;
mod stepper;
mod vm;

#[cfg(test)]
pub(crate) use self::vm::{
    GroupActionButtons, binary_switch_button_state, build_npc_permit_custom_data_cmd,
    group_action_buttons, next_binary_switch_state,
};

use super::icons::IconKind;
use super::theme::{self, ButtonTone, GLASS_MUTED, sp};
use super::{EditorUiCommand, EditorUiContext, EditorUiState, TransformCmd};

pub fn draw_inspector_panel(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let max_content_h = ui.available_height();
    draw_inspector_panel_bounded(ui, state, data, max_content_h, commands);
}

pub fn draw_inspector_panel_bounded(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    max_content_h: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let start_y = ui.cursor().top();
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.strong(lang.t("inspector.title"));
        },
        |ui| {
            let (col_icon, col_tone, col_tip) = if state.dock.inspector_collapsed {
                (
                    IconKind::ChevronDown,
                    ButtonTone::Primary,
                    lang.t("inspector.expand_tip"),
                )
            } else {
                (
                    IconKind::ChevronUp,
                    ButtonTone::Ghost,
                    lang.t("inspector.collapse_tip"),
                )
            };
            if theme::icon_btn(ui, col_icon, col_tone, true, col_tip).clicked() {
                state.dock.inspector_collapsed = !state.dock.inspector_collapsed;
            }
            let (pin_icon, pin_tone, pin_tip) = if state.dock.inspector_pinned {
                (
                    IconKind::PinActive,
                    ButtonTone::Primary,
                    lang.t("inspector.pinned_tip"),
                )
            } else {
                (
                    IconKind::Pin,
                    ButtonTone::Ghost,
                    lang.t("inspector.pin_tip"),
                )
            };
            if theme::icon_btn(ui, pin_icon, pin_tone, true, pin_tip).clicked() {
                state.dock.inspector_pinned = !state.dock.inspector_pinned;
            }
        },
    );
    if state.dock.inspector_collapsed {
        state.inspector.active_single_drag = None;
        state.inspector.active_multi_drag = None;
        return;
    }
    theme::hairline(ui);

    let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_pressed
        && (state.inspector.active_single_drag.take().is_some()
            || state.inspector.active_multi_drag.take().is_some())
    {
        commands.push(TransformCmd::CancelTransformGesture.into());
    }

    let session = data.session;
    let sel_len = session.selection.len();
    if sel_len == 0 {
        state.inspector.active_single_drag = None;
        state.inspector.active_multi_drag = None;
        ui.add_space(sp::M);
        ui.colored_label(GLASS_MUTED, lang.t("inspector.empty_title"));
        ui.small(lang.t("inspector.empty_hint"));
        return;
    }

    let used_h = (ui.cursor().top() - start_y).max(0.0);
    let scroll_max_h = (max_content_h - used_h).max(80.0);
    theme::VScroll::new("mp_inspector_scroll")
        .max_height(scroll_max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if sel_len == 1 {
                state.inspector.active_multi_drag = None;
                let id = session.selection.ordered_ids()[0];
                let scope = session.active_scope();
                if let Some(obj) = session
                    .document
                    .scope_objects(scope)
                    .iter()
                    .find(|o| o.id == id)
                {
                    single::draw_single_inspector(ui, obj, scope, state, data, commands);
                }
            } else {
                state.inspector.active_single_drag = None;
                multi::draw_multi_inspector(ui, state, data, commands);
            }
        });
}
