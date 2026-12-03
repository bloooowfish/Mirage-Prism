use egui::{PopupCloseBehavior, Rect, Vec2};

use crate::catalog::search::fold_text;
use crate::catalog::types::MaterialChoiceEntry;
use mirage_housing::editor::document::PlacedObject;

use super::super::theme::{self, Thumb, dropdown_box_button_with_lead, sp};
use super::super::{
    AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, draw_icon_tile,
    paint_icon_tile, paint_none_tile,
};
use super::stepper::draw_recessed_text_edit;
use super::vm::matches_item_id_query;

pub(super) fn draw_material_slot_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    vase_kind: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let title = match vase_kind {
        1 => lang.t("inspector.material_flower_vase"),
        2 => lang.t("inspector.material_frame_painting"),
        3 => lang.t("inspector.material_partition_wallpaper"),
        4..=7 => lang.t("inspector.material_anglers_print"),
        _ => lang.t("inspector.material_display_slot"),
    };
    theme::section_header(ui, None, title, |_| {});
    ui.add_space(sp::XS + 1.0);

    let catalog = data.catalog;
    let choices: &[MaterialChoiceEntry] = catalog
        .map(|c| c.material_choices_for_vase(vase_kind))
        .unwrap_or(&[]);

    let empty_lbl = lang.t("inspector.material_empty");
    let current_choice = (obj.material_item_key != 0)
        .then(|| {
            choices
                .iter()
                .find(|m| m.vase_flower_row_id == obj.material_item_key)
        })
        .flatten();
    let current_name: &str = if obj.material_item_key == 0 {
        empty_lbl
    } else {
        current_choice
            .map(|m| m.name.as_str())
            .unwrap_or_else(|| lang.t("inspector.material_unknown"))
    };

    let btn_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);

    let popup_id = ui.make_persistent_id("mp_insp_material_popup");
    let (resp, lead) = dropdown_box_button_with_lead(
        ui,
        current_name,
        Vec2::new(ui.available_width(), btn_h),
        title,
        icon_side,
    );
    if let Some(lead) = lead {
        paint_choice_lead(
            ui.painter(),
            data,
            lead,
            current_choice.map(|m| m.icon_id),
            obj.material_item_key == 0,
        );
    }
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut next_key = None;
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(240.0);
            draw_recessed_text_edit(
                ui,
                &mut state.inspector.material_search,
                230.0,
                lang.t("inspector.material_search_hint"),
            );
            ui.add_space(sp::S);
            let q = fold_text(&state.inspector.material_search);
            let filtered: Vec<&MaterialChoiceEntry> = choices
                .iter()
                .filter(|m| {
                    matches_item_id_query(
                        &m.name_folded,
                        &m.alias_folded,
                        &m.chosung,
                        u32::from(m.vase_flower_row_id),
                        &q,
                    )
                })
                .collect();

            // Row 0 is the "Empty" choice, laid out exactly like the item rows (inside the list,
            // with a none tile) so it reads as a selectable option, not a header.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
                theme::VScroll::new("mp_insp_material_scroll")
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len() + 1, |ui, range| {
                        for idx in range {
                            let (key, label, icon) = if idx == 0 {
                                (0, empty_lbl, None)
                            } else {
                                let c = filtered[idx - 1];
                                (c.vase_flower_row_id, c.name.as_str(), Some(c.icon_id))
                            };
                            let selected = obj.material_item_key == key;
                            if draw_choice_row(ui, data, row_h, icon_side, icon, label, selected) {
                                next_key = Some(key);
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    });
            });
        },
    );

    if let Some(key) = next_key
        && key != obj.material_item_key
    {
        commands.push(
            AppearanceCmd::SetObjectCustomData {
                id: obj.id,
                material_item_key: key,
                sgb_state: obj.sgb_state,
                object_data: Box::new(obj.object_data.clone()),
            }
            .into(),
        );
    }
}

/// Paints the leading icon of a picker field: the chosen item's icon, or the none tile.
pub(super) fn paint_choice_lead(
    painter: &egui::Painter,
    data: &mut EditorUiContext<'_>,
    rect: Rect,
    icon_id: Option<u32>,
    is_empty: bool,
) {
    if is_empty {
        paint_none_tile(painter, rect);
    } else {
        paint_icon_tile(
            painter,
            data.icon_atlas,
            data.icon_atlas_texture_id,
            data.frame_index,
            icon_id.unwrap_or(0),
            rect,
        );
    }
}

/// One picker list row: icon (or none tile when `icon` is `None`) + selectable label.
/// Returns `true` when clicked.
pub(super) fn draw_choice_row(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    row_h: f32,
    icon_side: f32,
    icon: Option<u32>,
    label: &str,
    selected: bool,
) -> bool {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = theme::control_h(ui);
            match icon {
                Some(icon_id) => {
                    draw_icon_tile(
                        ui,
                        data.icon_atlas,
                        data.icon_atlas_texture_id,
                        data.frame_index,
                        icon_id,
                        Vec2::splat(icon_side),
                    );
                }
                None => {
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(icon_side), egui::Sense::hover());
                    paint_none_tile(ui.painter(), rect);
                }
            }
            ui.selectable_label(selected, label).clicked()
        },
    )
    .inner
}
