use egui::{RichText, Sense, Vec2};

use crate::catalog::types::FixtureSlotKind;
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize};
use crate::i18n::UiLanguage;

use super::super::fixtures_shared::cached_filtered_fixture_indices;
use super::super::icons::{IconKind, paint_icon};
use super::super::picker_flyout::{
    FlyoutAnchor, FlyoutSpec, PickerListRow, draw_flyout_search_box, draw_picker_list_row,
    show_picker_flyout,
};
use super::super::theme::{self, Thumb};
use super::super::{EditorUiContext, EditorUiState, GLASS_MUTED, draw_icon_tile};

pub(super) enum UnitedPickerAction {
    Apply([u32; 8]),
    Unequip,
}

fn united_lock_tooltip(lang: UiLanguage) -> &'static str {
    lang.t("exterior.united_lock_tip")
}

pub(super) fn draw_united_lock_badge(ui: &mut egui::Ui, lang: UiLanguage) {
    let tip = united_lock_tooltip(lang);
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            paint_icon(
                ui.painter(),
                icon_rect,
                IconKind::Lock,
                theme::GLASS_TEXT_DIM,
            );
            ui.label(
                RichText::new(lang.t("exterior.united_locked_badge"))
                    .small()
                    .color(theme::GLASS_TEXT_DIM),
            );
            let (info_rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
            paint_icon(ui.painter(), info_rect, IconKind::Info, GLASS_MUTED);
        })
        .response;
    resp.on_hover_text(tip);
}

pub(super) fn draw_united_exterior_picker(
    ui: &mut egui::Ui,
    size: HouseSize,
    active_united: Option<(&str, u32)>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let ctrl_h = theme::control_h(ui);
    let gap = theme::sp::S;
    if let Some((active_name, active_icon)) = active_united {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                active_icon,
                Vec2::splat(ctrl_h),
            );
            let btn_w = ui.available_width().max(48.0);
            draw_united_exterior_picker_sized(
                ui,
                "mp_ext_united_picker",
                size,
                Some((active_name, active_icon)),
                btn_w,
                state,
                data,
            )
        })
        .inner
    } else {
        let btn_w = ui.available_width().max(64.0);
        draw_united_exterior_picker_sized(
            ui,
            "mp_ext_united_picker",
            size,
            None,
            btn_w,
            state,
            data,
        )
    }
}

pub(super) fn draw_united_exterior_picker_sized(
    ui: &mut egui::Ui,
    id_salt: &str,
    size: HouseSize,
    active_united: Option<(&str, u32)>,
    btn_w: f32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let lang = state.prefs.ui_lang;
    let popup_id = ui.make_persistent_id(id_salt);
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));
    let plot_size = ExteriorEntrance::plot_size_index(size);
    let prompt_text = lang.t("exterior.united_picker_prompt");

    let ctrl_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);
    let display = active_united.map_or(prompt_text, |(name, _)| name);
    let resp = theme::dropdown_box_button(ui, display, Vec2::new(btn_w, ctrl_h), prompt_text);
    let mut just_opened = false;
    if resp.clicked() {
        if !was_open {
            state.fixtures.picker_search.clear();
        }
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        just_opened = !was_open;
    }

    let mut action: Option<UnitedPickerAction> = None;
    let flyout_spec = FlyoutSpec {
        popup_id,
        title: lang.t("exterior.united_preset_label"),
        anchor: FlyoutAnchor::BesideBottomOverlay,
        inner_width: 268.0,
        font_size_px: state.prefs.font_size_px,
        lang,
        just_opened,
    };
    show_picker_flyout(ui, &resp, &flyout_spec, |ui, scroll_max_h| {
        let popup_spec = UnitedPopupSpec {
            popup_id,
            plot_size,
            has_active_united: active_united.is_some(),
            row_h,
            icon_side,
            scroll_max_h,
        };
        action = show_united_popup_contents(
            ui,
            popup_spec,
            &mut state.fixtures.picker_search,
            lang,
            data,
        );
    });
    action
}

struct UnitedPopupSpec {
    popup_id: egui::Id,
    plot_size: Option<u8>,
    has_active_united: bool,
    row_h: f32,
    icon_side: f32,
    scroll_max_h: f32,
}

fn show_united_popup_contents(
    ui: &mut egui::Ui,
    spec: UnitedPopupSpec,
    search: &mut String,
    lang: UiLanguage,
    data: &mut EditorUiContext<'_>,
) -> Option<UnitedPickerAction> {
    let UnitedPopupSpec {
        popup_id,
        plot_size,
        has_active_united,
        row_h,
        icon_side,
        scroll_max_h,
    } = spec;
    draw_flyout_search_box(
        ui,
        search,
        lang.t("exterior.united_search_hint"),
        lang.t("dye.clear_search"),
    );
    let none_lbl = lang.t("exterior.united_none_option");
    if theme::icon_text_full_width_button(
        ui,
        !has_active_united,
        IconKind::NoDye,
        none_lbl,
        theme::GLASS_MUTED,
        none_lbl,
    )
    .clicked()
    {
        ui.memory_mut(|m| m.close_popup());
        return has_active_united.then_some(UnitedPickerAction::Unequip);
    }
    theme::hairline(ui);

    let Some(cat) = data.catalog else {
        ui.colored_label(GLASS_MUTED, lang.t("exterior.loading_catalog"));
        return None;
    };
    let filtered = cached_filtered_fixture_indices(
        ui,
        popup_id.with("cache"),
        cat,
        FixtureSlotKind::UnitedExterior,
        plot_size,
        search,
    );

    let mut picked: Option<UnitedPickerAction> = None;
    theme::VScroll::new((popup_id, "scroll"))
        .max_height(scroll_max_h)
        .auto_shrink([false, true])
        .show_rows(ui, row_h, filtered.len(), |ui, range| {
            ui.set_min_width(ui.available_width());
            for &idx in &filtered[range] {
                let entry = &cat.fixtures[idx];
                if draw_picker_list_row(
                    ui,
                    data,
                    PickerListRow {
                        row_h,
                        icon_side,
                        icon: Some(entry.icon_id),
                        label: &entry.name,
                        tooltip: &entry.name,
                        selected: false,
                    },
                ) && let Some(parts) = entry.united_part_ids
                {
                    picked = Some(UnitedPickerAction::Apply(parts));
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        });
    picked
}
