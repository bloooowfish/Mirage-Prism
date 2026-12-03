use egui::{Rect, Vec2};

use crate::catalog::search::fold_text;
use crate::catalog::types::MaterialChoiceEntry;
use mirage_housing::editor::document::PlacedObject;

use super::super::icons::IconKind;
use super::super::picker_flyout::{
    FlyoutAnchor, FlyoutSpec, PickerListRow, draw_flyout_search_box, draw_picker_list_row,
    show_picker_flyout,
};
use super::super::theme::{self, Thumb, dropdown_box_button_with_lead, sp};
use super::super::{
    AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, paint_icon_tile,
    paint_none_tile,
};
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
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));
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
    let mut just_opened = false;
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        just_opened = !was_open;
    }

    let mut next_key = None;
    let flyout_spec = FlyoutSpec {
        popup_id,
        title,
        anchor: FlyoutAnchor::InspectorLeft,
        inner_width: 252.0,
        font_size_px: state.prefs.font_size_px,
        lang,
        just_opened,
    };
    show_picker_flyout(ui, &resp, &flyout_spec, |ui, scroll_max_h| {
        draw_flyout_search_box(
            ui,
            &mut state.inspector.material_search,
            lang.t("inspector.material_search_hint"),
            lang.t("dye.clear_search"),
        );
        if theme::icon_text_full_width_button(
            ui,
            obj.material_item_key == 0,
            IconKind::NoDye,
            empty_lbl,
            theme::GLASS_MUTED,
            empty_lbl,
        )
        .clicked()
        {
            next_key = Some(0);
        }
        theme::hairline(ui);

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

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
            theme::VScroll::new("mp_insp_material_scroll")
                .max_height(scroll_max_h)
                .auto_shrink([false, true])
                .show_rows(ui, row_h, filtered.len(), |ui, range| {
                    ui.set_min_width(ui.available_width());
                    for entry in &filtered[range] {
                        let key = entry.vase_flower_row_id;
                        if draw_picker_list_row(
                            ui,
                            data,
                            PickerListRow {
                                row_h,
                                icon_side,
                                icon: Some(entry.icon_id),
                                label: &entry.name,
                                tooltip: &entry.name,
                                selected: obj.material_item_key == key,
                            },
                        ) {
                            next_key = Some(key);
                        }
                    }
                });
        });
    });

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
